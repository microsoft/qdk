// Copyright (c) Microsoft Corporation.
// Licensed under the MIT License.

// Many tests pair a primary assertion with a `check_rewrite` before/after
// snapshot, so the generated Q# pushes function bodies past the line limit.
#![allow(clippy::too_many_lines)]

use crate::package_assigners::PackageAssigners;

use super::*;
use expect_test::expect;
use indoc::{formatdoc, indoc};
use miette::Diagnostic;

use super::super::build_spec_key;
use super::super::types::CallSite;
use qsc_fir::fir::{ExprId, ItemId, LocalItemId, PackageId};
use rustc_hash::{FxHashMap, FxHashSet};

#[test]
fn foreign_capture_expression_collisions_preserve_613_in_both_declaration_orders() {
    for reversed in [false, true] {
        let (library, source) = foreign_capture_collision_sources(reversed);
        let (store, package_id) = crate::test_utils::compile_to_fir_with_library(&library, &source);
        assert_foreign_wrap_operand_collisions(&store, package_id, reversed);
        assert_eq!(
            crate::test_utils::try_eval_fir_entry(&store, package_id),
            Ok(qsc_eval::val::Value::Int(613))
        );
        crate::test_utils::check_semantic_equivalence_with_library(&library, &source);
    }
}

fn foreign_capture_collision_sources(reversed: bool) -> (String, String) {
    let declarations = [
        "function Add(n : Int) : Int -> Int { x -> x+n }",
        "function Wrap(f : Int -> Int, n : Int) : Int -> Int { x -> f(x)+n }",
        "function Apply<'T,'U>(f : 'T -> 'U, x : 'T) : 'U { f(x) }",
    ];
    let padding = vec!["true"; 128].join(",");
    let caller_padding = vec!["false"; 64].join(",");
    let padding_decl = format!("function Padding() : Bool[] {{ [{padding}] }}");
    let mut ordered = declarations
        .iter()
        .map(|decl| (*decl).to_string())
        .collect::<Vec<_>>();
    ordered.insert(0, padding_decl);
    if reversed {
        ordered.reverse();
    }
    let library = format!(
        "namespace Lib {{ {} export Add, Wrap, Apply; }}",
        ordered.join("\n")
    );
    let main = formatdoc! {r#"
        @EntryPoint() operation Main() : Int {{
            let padding = [{caller_padding}];
            let first = Lib.Wrap(Lib.Add(2), 3);
            let second = Lib.Wrap(Lib.Add(5), 7);
            Lib.Apply(first, 1)*100 + Lib.Apply(second, 1)
        }}
    "#};
    let other = "function Other() : Bool { true }";
    let source = if reversed {
        format!("{main}\n{other}")
    } else {
        format!("{other}\n{main}")
    };
    (library, source)
}

/// Verifies the regression fixture, not the correctness of a compiler collision.
///
/// `ExprId`s are package-local, so equal numeric IDs in different packages are
/// valid and refer to unrelated expressions. This fixture deliberately makes
/// each caller-side `Wrap` scalar operand (`Int`) share an ID with a library-side
/// `Bool` expression. Looking up that operand in the wrong package would then
/// select a visibly different value and type.
///
/// These assertions ensure both calls still exercise that hazard if lowering or
/// ID allocation changes. The enclosing test separately verifies that execution
/// preserves the correct result rather than confusing the two packages.
fn assert_foreign_wrap_operand_collisions(
    store: &fir::PackageStore,
    package_id: PackageId,
    reversed: bool,
) {
    use qsc_fir::{
        fir::{ExprKind, ItemKind, PackageLookup, Res},
        ty::{Prim, Ty},
    };

    let package = store.get(package_id);
    let mut collisions = 0;
    for expr in package.exprs.values() {
        let ExprKind::Call(callee, args) = expr.kind else {
            continue;
        };
        let ExprKind::Var(Res::Item(item), _) = package.get_expr(callee).kind else {
            continue;
        };
        if item.package == package_id {
            continue;
        }
        let foreign = store.get(item.package);
        let ItemKind::Callable(decl) = &foreign.get_item(item.item).kind else {
            continue;
        };
        if decl.name.name.as_ref() != "Wrap" {
            continue;
        }
        let ExprKind::Tuple(args) = &package.get_expr(args).kind else {
            panic!("Wrap tuple input")
        };
        let scalar_id = args[1];
        assert_eq!(package.get_expr(scalar_id).ty, Ty::Prim(Prim::Int));
        let collision = foreign
            .exprs
            .get(scalar_id)
            .expect("source-created foreign ExprId overlap");
        assert_eq!(collision.ty, Ty::Prim(Prim::Bool), "reversed={reversed}");
        collisions += 1;
    }
    assert_eq!(
        collisions, 2,
        "both Wrap operands collide, reversed={reversed}"
    );
}

#[test]
fn captured_foreign_callable_array_preserves_results() {
    let library = r#"
        namespace Lib {
            function Inc(value : Int) : Int { value + 1 }
            function Twice(value : Int) : Int { value * 2 }
            export Inc, Twice;
        }
        "#;
    let source = r#"
        namespace Test {
            function Capture(actions : (Int -> Int)[]) : Unit -> Int { () -> Read(actions) }
            function Read(actions : (Int -> Int)[]) : Int {
                mutable answer = 0;
                for action in actions { set answer = answer * 100 + action(3); }
                answer
            }
            function Apply(action : Unit -> Int) : Int { action() }
            @EntryPoint()
            operation Main() : Int { Apply(Capture([Lib.Inc, Lib.Twice])) }
        }
        "#;
    let (store, package) = crate::test_utils::compile_to_fir_with_library(library, source);
    assert_eq!(
        crate::test_utils::try_eval_fir_entry(&store, package),
        Ok(qsc_eval::val::Value::Int(406))
    );
    crate::test_utils::check_semantic_equivalence_with_library(library, source);
}

/// Regression guard: two call sites that differ only in the package owning the
/// closure body (`call_pkg_id`) must produce distinct `SpecKey`s. The closure
/// dispatch key is package-qualified via `StoreItemId`, so closures sharing the
/// same package-local `LocalItemId` in different packages cannot collide onto a
/// single specialization.
///
/// This is asserted directly against `build_spec_key` rather than relying on a
/// natural id collision, so the guard is deterministic.
#[test]
fn closure_spec_key_distinguishes_packages() {
    // Build a call site whose only varying field is `call_pkg_id`; the closure
    // value (package-local target, no captures, no functors) and the HOF being
    // called are identical across both sites.
    let make_site = |call_pkg_id: PackageId| CallSite {
        call_expr_id: ExprId::from(0u32),
        call_pkg_id,
        hof_item_id: ItemId {
            package: PackageId::from(0usize),
            item: LocalItemId::from(7usize),
        },
        top_level_param: 0,
        field_path: vec![],
        hof_input_is_tuple: false,
        callable_arg: ConcreteCallable::Closure {
            target: LocalItemId::from(0usize),
            captures: vec![],
            functor: FunctorApp::default(),
        },
        arg_expr_id: ExprId::from(0u32),
        dispatch_source: None,
        condition: vec![],
    };

    let key_pkg_1 = build_spec_key(&make_site(PackageId::from(1usize)));
    let key_pkg_2 = build_spec_key(&make_site(PackageId::from(2usize)));

    assert_ne!(
        key_pkg_1, key_pkg_2,
        "closure spec keys must be package-qualified to avoid cross-package collisions"
    );
}

/// Specializing a library higher-order callable whose body contains a nested
/// lambda into a different package relocates the lambda into that package with
/// a fresh id, so the resulting closure references a real item instead of
/// dangling. Exercises the shape used by public std operations like
/// `ApplyIfEqualL`.
#[test]
fn cross_package_hof_body_with_nested_lambda_clones_into_target() {
    // `LibApply`'s body builds a nested lambda whose lifted item lives in the
    // library package. Calling it with a concrete operation specializes the
    // library body into the entry package.
    let lib_source = r#"
        namespace TestLib {
            operation LibApply(op : Int => Unit, x : Int) : Unit {
                let g = y => op(x + y);
                g(1);
            }
            export LibApply;
        }
    "#;
    let user_source = r#"
        import TestLib.*;

        operation Noop(x : Int) : Unit {}
        @EntryPoint()
        operation Main() : Unit {
            LibApply(Noop, 5);
        }
    "#;

    let (mut fir_store, fir_pkg_id) =
        crate::test_utils::compile_to_fir_with_library(lib_source, user_source);
    let mut assigners = PackageAssigners::new(&fir_store, fir_pkg_id);
    crate::monomorphize::monomorphize(&mut fir_store, fir_pkg_id, &mut assigners)
        .expect("monomorphization should succeed");

    // Snapshot entry-package callable ids so the relocated lambda can be
    // identified after specialization.
    let entry_items_before: std::collections::BTreeSet<LocalItemId> = fir_store
        .get(fir_pkg_id)
        .items
        .iter()
        .filter(|(_, item)| matches!(item.kind, ItemKind::Callable(_)))
        .map(|(id, _)| id)
        .collect();

    // Specialization succeeds because the closure target is extracted and
    // relocated rather than left dangling.
    let errors = defunctionalize(&mut fir_store, fir_pkg_id, &mut assigners).diagnostics;
    assert_no_defunctionalization_errors(
        "cross_package_hof_body_with_nested_lambda_clones_into_target",
        &errors,
    );

    // No closure may reference an item id that is absent from its own package.
    for (pkg_id, package) in &fir_store {
        for expr in package.exprs.values() {
            if let fir::ExprKind::Closure(_, target_item) = &expr.kind {
                assert!(
                    package.items.contains_key(*target_item),
                    "closure in package {pkg_id} references item {target_item} \
                     that does not exist in that package (dangling cross-package id)"
                );
            }
        }
    }

    // The specialized clone and its relocated lambda must land in the entry
    // package with fresh ids.
    let new_entry_items: Vec<LocalItemId> = fir_store
        .get(fir_pkg_id)
        .items
        .iter()
        .filter(|(id, item)| {
            matches!(item.kind, ItemKind::Callable(_)) && !entry_items_before.contains(id)
        })
        .map(|(id, _)| id)
        .collect();
    assert!(
        new_entry_items.len() >= 2,
        "expected the specialized HOF clone plus its relocated inner lambda to be \
         added to the entry package with remapped ids; new callables: {new_entry_items:?}"
    );
}

/// When a library callable's nested lambda captures the callable parameter,
/// specializing it into the entry package relocates the lambda with a fresh id
/// and the fixpoint loop resolves the relocated closure, leaving no first-class
/// closure in the reachable entry-package callables.
#[test]
fn cross_package_nested_lambda_relocated_with_remapped_id_and_defunctionalized() {
    // `LibApply`'s body builds a nested lambda that captures the callable
    // parameter `op`. Its lifted item lives in the library package and must be
    // relocated when `LibApply` specializes into the entry package.
    let lib_source = r#"
        namespace TestLib {
            operation LibApply(op : Int => Unit, x : Int) : Unit {
                let g = y => op(x + y);
                g(1);
            }
            export LibApply;
        }
    "#;
    let user_source = r#"
        import TestLib.*;

        operation Noop(x : Int) : Unit {}
        @EntryPoint()
        operation Main() : Unit {
            LibApply(Noop, 5);
        }
    "#;

    let (mut fir_store, fir_pkg_id) =
        crate::test_utils::compile_to_fir_with_library(lib_source, user_source);
    let mut assigners = PackageAssigners::new(&fir_store, fir_pkg_id);
    crate::monomorphize::monomorphize(&mut fir_store, fir_pkg_id, &mut assigners)
        .expect("monomorphization should succeed");

    // The entry package starts with no lifted lambdas; the only one is defined
    // in the library package.
    let lambda_ids_before: std::collections::BTreeSet<LocalItemId> =
        lambda_item_ids(fir_store.get(fir_pkg_id));
    assert!(
        lambda_ids_before.is_empty(),
        "precondition: the entry package starts with no lifted lambda items"
    );

    let errors = defunctionalize(&mut fir_store, fir_pkg_id, &mut assigners).diagnostics;
    assert_no_defunctionalization_errors(
        "cross_package_nested_lambda_relocated_with_remapped_id_and_defunctionalized",
        &errors,
    );

    // The library lambda is cloned into the entry package with a fresh id.
    let lambda_ids_after = lambda_item_ids(fir_store.get(fir_pkg_id));
    let relocated: Vec<LocalItemId> = lambda_ids_after
        .difference(&lambda_ids_before)
        .copied()
        .collect();
    assert!(
        !relocated.is_empty(),
        "the library lambda must be relocated into the entry package with a fresh \
         remapped id; lambda ids after specialization: {lambda_ids_after:?}"
    );

    // The relocated lambda's id is owned by the entry package.
    let entry_package = fir_store.get(fir_pkg_id);
    for &id in &relocated {
        assert!(
            entry_package.items.contains_key(id),
            "relocated lambda id {id} must exist in the entry package"
        );
    }

    // The fixpoint loop defunctionalizes the relocated closure, leaving no
    // first-class closure in any reachable entry-package callable.
    let reachable = crate::reachability::collect_reachable_from_entry(&fir_store, fir_pkg_id);
    for store_id in &reachable {
        if store_id.package != fir_pkg_id {
            continue;
        }
        let package = fir_store.get(store_id.package);
        let ItemKind::Callable(decl) = &package.get_item(store_id.item).kind else {
            continue;
        };
        crate::walk_utils::for_each_expr_in_callable_impl(
            package,
            &decl.implementation,
            &mut |_id, expr| {
                assert!(
                    !matches!(expr.kind, fir::ExprKind::Closure(..)),
                    "reachable entry-package callable `{}` still contains a first-class \
                     closure after defunctionalization; the relocated closure was not \
                     defunctionalized",
                    decl.name.name
                );
            },
        );
    }
}

/// Collects the ids of lifted-lambda callables in `package`.
fn lambda_item_ids(package: &fir::Package) -> std::collections::BTreeSet<LocalItemId> {
    package
        .items
        .iter()
        .filter_map(|(id, item)| match &item.kind {
            ItemKind::Callable(decl) if decl.name.name.as_ref().starts_with(".lambda") => Some(id),
            _ => None,
        })
        .collect()
}

/// Asserts that no closure references an item id absent from its own package.
/// Every positive cross-package test must uphold this.
fn assert_no_dangling_cross_package_closures(store: &fir::PackageStore) {
    for (pkg_id, package) in store {
        for expr in package.exprs.values() {
            if let fir::ExprKind::Closure(_, target_item) = &expr.kind {
                assert!(
                    package.items.contains_key(*target_item),
                    "closure in package {pkg_id} references item {target_item} \
                     that does not exist in that package (dangling cross-package id)"
                );
            }
        }
    }
}

/// Collects the ids of every callable item in `package`.
fn callable_item_ids(package: &fir::Package) -> std::collections::BTreeSet<LocalItemId> {
    package
        .items
        .iter()
        .filter(|(_, item)| matches!(item.kind, ItemKind::Callable(_)))
        .map(|(id, _)| id)
        .collect()
}

/// A library higher-order callable that calls its callable parameter directly,
/// with no nested lambda, specializes into the entry package when invoked with
/// a concrete operation, and the whole pipeline runs to completion. This is the
/// simplest supported cross-package higher-order shape.
#[test]
fn cross_package_foreign_hof_without_nested_lambda_specializes_into_entry() {
    let lib_source = r#"
        namespace TestLib {
            operation LibApplyDirect(op : Int => Unit, x : Int) : Unit {
                op(x);
            }
            export LibApplyDirect;
        }
    "#;
    let user_source = r#"
        import TestLib.*;

        operation Noop(x : Int) : Unit {}
        @EntryPoint()
        operation Main() : Unit {
            LibApplyDirect(Noop, 5);
        }
    "#;

    let (mut fir_store, fir_pkg_id) =
        crate::test_utils::compile_to_fir_with_library(lib_source, user_source);
    let mut assigners = PackageAssigners::new(&fir_store, fir_pkg_id);
    crate::monomorphize::monomorphize(&mut fir_store, fir_pkg_id, &mut assigners)
        .expect("monomorphization should succeed");

    let entry_items_before = callable_item_ids(fir_store.get(fir_pkg_id));

    let errors = defunctionalize(&mut fir_store, fir_pkg_id, &mut assigners).diagnostics;
    assert_no_defunctionalization_errors(
        "cross_package_foreign_hof_without_nested_lambda_specializes_into_entry",
        &errors,
    );

    // The library callable is specialized into the entry package, adding a new
    // callable id.
    let new_entry_items: Vec<LocalItemId> = callable_item_ids(fir_store.get(fir_pkg_id))
        .difference(&entry_items_before)
        .copied()
        .collect();
    assert!(
        !new_entry_items.is_empty(),
        "the foreign HOF must be specialized into the entry package with a fresh id; \
         new callables: {new_entry_items:?}"
    );

    // A direct-call callable has no closures, so specialization must not add
    // any dangling closure ids.
    assert_no_dangling_cross_package_closures(&fir_store);

    // The whole pipeline runs to completion, confirming the specialized
    // callable is valid through codegen prep.
    let _ = crate::test_utils::compile_and_run_pipeline_to_with_library(
        lib_source,
        user_source,
        crate::PipelineStage::Full,
    );
}

/// This mutually recursive pair of higher-order callables leaves an unresolved
/// forwarded callable parameter, so the raw defunctionalization pass emits
/// `DynamicCallable` diagnostics. Ordinary non-recursive forwarding is supported.
///
/// The test asserts that this cross-package fixture produces the same diagnostic
/// count and messages as its same-package counterpart. It does not run the full
/// pipeline, which defers these diagnostics.
#[test]
fn cross_package_recursive_hof_forwarding_callable_rejected_like_same_package() {
    // The mutually-recursive callables live in a library package, seeded with a
    // concrete operation from the entry package.
    let lib_source = r#"
        namespace TestLib {
            operation LibPing(op : Int => Unit, n : Int) : Unit {
                if n > 0 {
                    op(n);
                    LibPong(op, n - 1);
                }
            }
            operation LibPong(op : Int => Unit, n : Int) : Unit {
                if n > 0 {
                    op(n);
                    LibPing(op, n - 1);
                }
            }
            export LibPing, LibPong;
        }
    "#;
    let user_source = r#"
        import TestLib.*;

        operation Noop(x : Int) : Unit {}
        @EntryPoint()
        operation Main() : Unit {
            LibPing(Noop, 3);
        }
    "#;

    let (mut fir_store, fir_pkg_id) =
        crate::test_utils::compile_to_fir_with_library(lib_source, user_source);
    let mut assigners = PackageAssigners::new(&fir_store, fir_pkg_id);
    crate::monomorphize::monomorphize(&mut fir_store, fir_pkg_id, &mut assigners)
        .expect("monomorphization should succeed");
    let cross_package_errors =
        defunctionalize(&mut fir_store, fir_pkg_id, &mut assigners).diagnostics;

    // The identical mutual recursion declared entirely in the entry package.
    let same_package_source = r#"
        operation LibPing(op : Int => Unit, n : Int) : Unit {
            if n > 0 {
                op(n);
                LibPong(op, n - 1);
            }
        }
        operation LibPong(op : Int => Unit, n : Int) : Unit {
            if n > 0 {
                op(n);
                LibPing(op, n - 1);
            }
        }
        operation Noop(x : Int) : Unit {}
        @EntryPoint()
        operation Main() : Unit {
            LibPing(Noop, 3);
        }
    "#;
    let (mut same_store, same_pkg_id) =
        crate::test_utils::compile_to_monomorphized_fir(same_package_source);
    let mut same_assigners = PackageAssigners::new(&same_store, same_pkg_id);
    let same_package_errors =
        defunctionalize(&mut same_store, same_pkg_id, &mut same_assigners).diagnostics;

    // Both reject the forwarded callable parameter.
    assert!(
        !cross_package_errors.is_empty(),
        "cross-package recursive HOF forwarding its callable parameter must be rejected"
    );
    for error in &cross_package_errors {
        assert_eq!(
            error.to_string(),
            "callable argument could not be resolved statically",
            "expected the documented DynamicCallable diagnostic"
        );
    }

    // The diagnostic count and messages match for these two fixtures.
    assert_eq!(
        cross_package_errors.len(),
        same_package_errors.len(),
        "cross-package and same-package recursive HOFs must yield the same number of \
         diagnostics; cross-package: {cross_package_errors:?}, same-package: \
         {same_package_errors:?}"
    );
    let cross_messages: Vec<String> = cross_package_errors
        .iter()
        .map(ToString::to_string)
        .collect();
    let same_messages: Vec<String> = same_package_errors
        .iter()
        .map(ToString::to_string)
        .collect();
    assert_eq!(
        cross_messages, same_messages,
        "cross-package recursive HOF must be rejected identically to the same-package equivalent"
    );
}

/// A library function whose return type is a callable hands an operation value
/// back across the package boundary for the entry package to invoke.
/// Defunctionalize and the rest of the pipeline must handle the callable-typed
/// return without dangling closures or errors.
#[test]
fn cross_package_function_typed_return_flows_across_packages() {
    let lib_source = r#"
        namespace TestLib {
            operation LibTarget(x : Int) : Unit {}
            function LibSelectOp() : (Int => Unit) {
                return LibTarget;
            }
            export LibTarget, LibSelectOp;
        }
    "#;
    let user_source = r#"
        import TestLib.*;

        @EntryPoint()
        operation Main() : Unit {
            let op = LibSelectOp();
            op(5);
        }
    "#;

    let (mut fir_store, fir_pkg_id) =
        crate::test_utils::compile_to_fir_with_library(lib_source, user_source);
    let mut assigners = PackageAssigners::new(&fir_store, fir_pkg_id);
    crate::monomorphize::monomorphize(&mut fir_store, fir_pkg_id, &mut assigners)
        .expect("monomorphization should succeed");

    let errors = defunctionalize(&mut fir_store, fir_pkg_id, &mut assigners).diagnostics;
    assert_no_defunctionalization_errors(
        "cross_package_function_typed_return_flows_across_packages",
        &errors,
    );

    // A callable-typed return must not leave any closure referencing a foreign
    // package-local id.
    assert_no_dangling_cross_package_closures(&fir_store);

    // The whole pipeline runs to completion.
    let _ = crate::test_utils::compile_and_run_pipeline_to_with_library(
        lib_source,
        user_source,
        crate::PipelineStage::Full,
    );
}

#[test]
fn foreign_factory_capturing_callable_field_is_defunctionalized() {
    let lib_source = r#"
        namespace TestLib {
            struct Config {
                Count : Int,
                Apply : Qubit[] => Unit,
            }

            function MakeConfig(angle : Double) : Config {
                new Config {
                    Count = 1,
                    Apply = qs => {
                        for q in qs {
                            Rz(angle, q);
                        }
                    },
                }
            }

            operation InvokeFactory(angle : Double, qs : Qubit[]) : Unit {
                let config = MakeConfig(angle);
                config.Apply(qs);
            }

            export InvokeFactory;
        }
    "#;
    let user_source = r#"
        import TestLib.*;

        @EntryPoint()
        operation Main() : Unit {
            use q = Qubit();
            InvokeFactory(0.25, [q]);
            Reset(q);
        }
    "#;

    let (mut fir_store, fir_pkg_id) =
        crate::test_utils::compile_to_fir_with_library(lib_source, user_source);
    let mut assigners = PackageAssigners::new(&fir_store, fir_pkg_id);
    crate::monomorphize::monomorphize(&mut fir_store, fir_pkg_id, &mut assigners)
        .expect("monomorphization should succeed");

    let errors = defunctionalize(&mut fir_store, fir_pkg_id, &mut assigners).diagnostics;
    assert_no_defunctionalization_errors(
        "foreign_factory_capturing_callable_field_is_defunctionalized",
        &errors,
    );
    fir_invariants::check(&fir_store, fir_pkg_id, InvariantLevel::PostDefunc);
    assert_no_dangling_cross_package_closures(&fir_store);

    let _ = crate::test_utils::compile_and_run_pipeline_to_with_library(
        lib_source,
        user_source,
        crate::PipelineStage::Full,
    );
}

#[test]
fn unresolved_foreign_projected_callee_emits_dynamic_callable() {
    let lib_source = r#"
        namespace TestLib {
            struct Config {
                Count : Int,
                Apply : Qubit => Unit,
                Keep : Qubit => Unit,
            }

            operation InvokeDynamic(q : Qubit) : Unit {
                mutable op = H;
                for _ in 0..3 {
                    op = X;
                }
                let config = new Config {
                    Count = 1,
                    Apply = op,
                    Keep = q2 => {
                        H(q2);
                        S(q2);
                    },
                };
                config.Apply(q);
            }

            export InvokeDynamic;
        }
    "#;
    let user_source = r#"
        import TestLib.*;

        @EntryPoint()
        operation Main() : Unit {
            use q = Qubit();
            InvokeDynamic(q);
        }
    "#;

    let (mut fir_store, fir_pkg_id) =
        crate::test_utils::compile_to_fir_with_library(lib_source, user_source);
    let mut assigners = PackageAssigners::new(&fir_store, fir_pkg_id);
    crate::monomorphize::monomorphize(&mut fir_store, fir_pkg_id, &mut assigners)
        .expect("monomorphization should succeed");

    let errors = defunctionalize(&mut fir_store, fir_pkg_id, &mut assigners).diagnostics;
    assert_eq!(
        errors.len(),
        1,
        "the unresolved foreign projected call should produce one diagnostic: {errors:?}"
    );
    let error = &errors[0];
    assert!(
        matches!(error, crate::defunctionalize::Error::DynamicCallable(_)),
        "the unresolved foreign projected call should produce DynamicCallable: {errors:?}"
    );
    assert_ne!(
        error.owner(),
        fir_pkg_id,
        "the diagnostic should be owned by the foreign library package"
    );
    assert_eq!(error.owner(), error.package_span().package);
    assert_eq!(
        error
            .code()
            .expect("DynamicCallable should have a code")
            .to_string(),
        "Qdk.Qsc.Defunctionalize.DynamicCallable"
    );

    let label = error
        .labels()
        .and_then(|mut labels| labels.next())
        .expect("DynamicCallable should have a source label");
    assert_eq!(label.inner(), &error.package_span().span.into());
    let span = error.package_span().span;
    assert_eq!(
        &lib_source[span.lo as usize..span.hi as usize],
        "config.Apply(q)",
        "the foreign diagnostic label should retain the unresolved call expression"
    );
}

#[test]
fn analysis_apply_operation_power_ca_consumer() {
    let source = r#"
        operation Consume(apply_power_of_u : (Int, Qubit[]) => Unit is Adj + Ctl, target : Qubit[]) : Unit {
            apply_power_of_u(1, target);
        }

        operation U(qs : Qubit[]) : Unit is Adj + Ctl {
            H(qs[0]);
        }

        operation Main() : Unit {
            use qs = Qubit[1];
            Consume(ApplyOperationPowerCA(_, U, _), qs);
        }
                "#;
    check_analysis_with_capabilities(
        source,
        adaptive_qirgen_capabilities(),
        &expect![[r#"
            callable_params: 3
              param: callable_id=<item 4 in package 2>, path=[0], ty=((Qubit)[] => Unit is Adj + Ctl)
              param: callable_id=<item 5 in package 2>, path=[0], ty=((Int, (Qubit)[]) => Unit is Adj + Ctl)
              param: callable_id=<item 1064 in package 1>, path=[1], ty=((Qubit)[] => Unit is Adj + Ctl)
            call_sites: 5
              site: hof=ApplyOperationPowerCA<(Qubit)[], AdjCtl>, arg=Dynamic
              site: hof=ApplyOperationPowerCA<(Qubit)[], AdjCtl>, arg=Dynamic
              site: hof=ApplyOperationPowerCA<(Qubit)[], AdjCtl>, arg=Dynamic
              site: hof=ApplyOperationPowerCA<(Qubit)[], AdjCtl>, arg=Dynamic
              site: hof=Consume<AdjCtl>, arg=Closure(target=4, Body)
            direct_call_sites: 3
              site: callee=H:Adj, default
              site: callee=H:Ctl, default
              site: callee=H:CtlAdj, default
            lattice states:
              callable Main:
                2: Single(U:Body)"#]],
    );
    check_rewrite_with_capabilities(
        source,
        adaptive_qirgen_capabilities(),
        &expect![[r#"
            BEFORE:
            operation Consume(apply_power_of_u : ((Int, Qubit[]) => Unit), target : Qubit[]) : Unit {
                apply_power_of_u(1, target);
            }
            operation U(qs : Qubit[]) : Unit is Adj + Ctl {
                body ... {
                    H(qs[0]);
                }
                adjoint ... {
                    Adjoint H(qs[0]);
                }
                controlled (ctls, ...) {
                    Controlled H(ctls, qs[0]);
                }
                controlled adjoint (ctls, ...) {
                    Controlled Adjoint H(ctls, qs[0]);
                }
            }
            operation Main() : Unit {
                let qs : Qubit[] = AllocateQubitArray(1);
                Consume_AdjCtl_({
                    let arg : (Qubit[] => Unit is Adj + Ctl) = U;
                    / * closure item = 4 captures = [arg] * / _lambda_4
                }, qs);
                ReleaseQubitArray(qs);
            }
            operation _lambda_4(arg : (Qubit[] => Unit is Adj + Ctl), (hole : Int, hole_1 : Qubit[])) : Unit is Adj + Ctl {
                body ... {
                    ApplyOperationPowerCA__Qubit_____AdjCtl_(hole, arg, hole_1)
                }
                adjoint ... {
                    Adjoint ApplyOperationPowerCA__Qubit_____AdjCtl_(hole, arg, hole_1)
                }
                controlled (ctls, ...) {
                    Controlled ApplyOperationPowerCA__Qubit_____AdjCtl_(ctls, (hole, arg, hole_1))
                }
                controlled adjoint (ctls, ...) {
                    Controlled Adjoint ApplyOperationPowerCA__Qubit_____AdjCtl_(ctls, (hole, arg, hole_1))
                }
            }
            operation Consume_AdjCtl_(apply_power_of_u : ((Int, Qubit[]) => Unit is Adj + Ctl), target : Qubit[]) : Unit {
                apply_power_of_u(1, target);
            }
            // entry
            Main()

            AFTER:
            operation Consume(apply_power_of_u : ((Int, Qubit[]) => Unit), target : Qubit[]) : Unit {
                apply_power_of_u(1, target);
            }
            operation U(qs : Qubit[]) : Unit is Adj + Ctl {
                body ... {
                    H(qs[0]);
                }
                adjoint ... {
                    Adjoint H(qs[0]);
                }
                controlled (ctls, ...) {
                    Controlled H(ctls, qs[0]);
                }
                controlled adjoint (ctls, ...) {
                    Controlled Adjoint H(ctls, qs[0]);
                }
            }
            operation Main() : Unit {
                let qs : Qubit[] = AllocateQubitArray(1);
                Consume_AdjCtl__closure_(qs);
                ReleaseQubitArray(qs);
            }
            operation _lambda_4(arg : (Qubit[] => Unit is Adj + Ctl), (hole : Int, hole_1 : Qubit[])) : Unit is Adj + Ctl {
                body ... {
                    ApplyOperationPowerCA__Qubit_____AdjCtl_(hole, arg, hole_1)
                }
                adjoint ... {
                    Adjoint ApplyOperationPowerCA__Qubit_____AdjCtl_(hole, arg, hole_1)
                }
                controlled (ctls, ...) {
                    Controlled ApplyOperationPowerCA__Qubit_____AdjCtl_(ctls, (hole, arg, hole_1))
                }
                controlled adjoint (ctls, ...) {
                    Controlled Adjoint ApplyOperationPowerCA__Qubit_____AdjCtl_(ctls, (hole, arg, hole_1))
                }
            }
            operation Consume_AdjCtl_(apply_power_of_u : ((Int, Qubit[]) => Unit is Adj + Ctl), target : Qubit[]) : Unit {
                apply_power_of_u(1, target);
            }
            operation Consume_AdjCtl__closure_(target : Qubit[]) : Unit {
                _lambda_4((1, target), );
            }
            operation _lambda_4((hole : Int, hole_1 : Qubit[]), ) : Unit is Adj + Ctl {
                body ... {
                    ApplyOperationPowerCA__Qubit_____AdjCtl__U_(hole, hole_1)
                }
                adjoint ... {
                    Adjoint ApplyOperationPowerCA__Qubit_____AdjCtl__U_(hole, hole_1)
                }
                controlled (ctls, ...) {
                    Controlled ApplyOperationPowerCA__Qubit_____AdjCtl__U_(ctls, (hole, hole_1))
                }
                controlled adjoint (ctls, ...) {
                    Controlled Adjoint ApplyOperationPowerCA__Qubit_____AdjCtl__U_(ctls, (hole, hole_1))
                }
            }
            operation ApplyOperationPowerCA__Qubit_____AdjCtl__U_(power : Int, target : Qubit[]) : Unit is Adj + Ctl {
                body ... {
                    {
                        let _range_id_49073 : Range = 1..AbsI(power);
                        mutable _index_id_49076 : Int = _range_id_49073.Start;
                        let _step_id_49081 : Int = _range_id_49073.Step;
                        let _end_id_49086 : Int = _range_id_49073.End;
                        while ((_step_id_49081 > 0) and (_index_id_49076 <= _end_id_49086)) or ((_step_id_49081 < 0) and (_index_id_49076 >= _end_id_49086)) {
                            let _ : Int = _index_id_49076;
                            if power >= 0 {
                                U(target)
                            } else {
                                Adjoint U(target)
                            };
                            _index_id_49076 += _step_id_49081;
                        }

                    }

                }
                adjoint ... {
                    {
                        let _range : Range = 1..AbsI(power);
                        {
                            let _range_id_49116 : Range = (_range.Start + ((((_range.End - _range.Start) + _range.Step) / _range.Step) * _range.Step)) - _range.Step..(-_range.Step).._range.Start;
                            mutable _index_id_49119 : Int = _range_id_49116.Start;
                            let _step_id_49124 : Int = _range_id_49116.Step;
                            let _end_id_49129 : Int = _range_id_49116.End;
                            while ((_step_id_49124 > 0) and (_index_id_49119 <= _end_id_49129)) or ((_step_id_49124 < 0) and (_index_id_49119 >= _end_id_49129)) {
                                let _ : Int = _index_id_49119;
                                if power >= 0 {
                                    Adjoint U(target)
                                } else {
                                    U(target)
                                };
                                _index_id_49119 += _step_id_49124;
                            }

                        }

                    }

                }
                controlled (ctls, ...) {
                    {
                        let _range_id_49159 : Range = 1..AbsI(power);
                        mutable _index_id_49162 : Int = _range_id_49159.Start;
                        let _step_id_49167 : Int = _range_id_49159.Step;
                        let _end_id_49172 : Int = _range_id_49159.End;
                        while ((_step_id_49167 > 0) and (_index_id_49162 <= _end_id_49172)) or ((_step_id_49167 < 0) and (_index_id_49162 >= _end_id_49172)) {
                            let _ : Int = _index_id_49162;
                            if power >= 0 {
                                Controlled U(ctls, target)
                            } else {
                                Controlled Adjoint U(ctls, target)
                            };
                            _index_id_49162 += _step_id_49167;
                        }

                    }

                }
                controlled adjoint (ctls, ...) {
                    {
                        let _range : Range = 1..AbsI(power);
                        {
                            let _range_id_49202 : Range = (_range.Start + ((((_range.End - _range.Start) + _range.Step) / _range.Step) * _range.Step)) - _range.Step..(-_range.Step).._range.Start;
                            mutable _index_id_49205 : Int = _range_id_49202.Start;
                            let _step_id_49210 : Int = _range_id_49202.Step;
                            let _end_id_49215 : Int = _range_id_49202.End;
                            while ((_step_id_49210 > 0) and (_index_id_49205 <= _end_id_49215)) or ((_step_id_49210 < 0) and (_index_id_49205 >= _end_id_49215)) {
                                let _ : Int = _index_id_49205;
                                if power >= 0 {
                                    Controlled Adjoint U(ctls, target)
                                } else {
                                    Controlled U(ctls, target)
                                };
                                _index_id_49205 += _step_id_49210;
                            }

                        }

                    }

                }
            }
            // entry
            Main()
        "#]],
    );
}

#[test]
fn analysis_bernstein_vazirani_sample_shape() {
    let source = r#"
        import Std.Arrays.*;
        import Std.Convert.*;
        import Std.Diagnostics.*;
        import Std.Math.*;
        import Std.Measurement.*;

        operation Main() : Unit {
            let nQubits = 10;
            let integers = [127, 238, 512];
            for integer in integers {
                let parityOperation = EncodeIntegerAsParityOperation(integer);
                let _ = BernsteinVazirani(parityOperation, nQubits);
            }
        }

        operation BernsteinVazirani(Uf : ((Qubit[], Qubit) => Unit), n : Int) : Result[] {
            use queryRegister = Qubit[n];
            use target = Qubit();
            X(target);
            within {
                ApplyToEachA(H, queryRegister);
            } apply {
                H(target);
                Uf(queryRegister, target);
            }
            let resultArray = MResetEachZ(queryRegister);
            Reset(target);
            resultArray
        }

        operation ApplyParityOperation(bitStringAsInt : Int, xRegister : Qubit[], yQubit : Qubit) : Unit {
            let requiredBits = BitSizeI(bitStringAsInt);
            let availableQubits = Length(xRegister);
            Fact(availableQubits >= requiredBits, "enough qubits");
            for index in IndexRange(xRegister) {
                if ((bitStringAsInt &&& 2^index) != 0) {
                    CNOT(xRegister[index], yQubit);
                }
            }
        }

        function EncodeIntegerAsParityOperation(bitStringAsInt : Int) : (Qubit[], Qubit) => Unit {
            return ApplyParityOperation(bitStringAsInt, _, _);
        }
                "#;
    check_analysis_with_capabilities(
        source,
        adaptive_qirgen_capabilities(),
        &expect![[r#"
            callable_params: 2
              param: callable_id=<item 1064 in package 1>, path=[0], ty=(Qubit => Unit is Adj + Ctl)
              param: callable_id=<item 6 in package 2>, path=[0], ty=(((Qubit)[], Qubit) => Unit)
            call_sites: 3
              site: hof=BernsteinVazirani<Empty>, arg=Closure(target=5, Body)
              site: hof=ApplyToEachA<Qubit, AdjCtl>, arg=Global(H, Body)
              site: hof=ApplyToEachA<Qubit, AdjCtl>, arg=Global(H, Body)
            lattice states:
              callable Main:
                7: Single(Closure(5):Body)"#]],
    );
    check_rewrite_with_capabilities(
        source,
        adaptive_qirgen_capabilities(),
        &expect![[r#"
            BEFORE:
            operation Main() : Unit {
                let nQubits : Int = 10;
                let integers : Int[] = [127, 238, 512];
                {
                    let _array_id_207 : Int[] = integers;
                    let _len_id_211 : Int = Length(_array_id_207);
                    mutable _index_id_216 : Int = 0;
                    while _index_id_216 < _len_id_211 {
                        let integer : Int = _array_id_207[_index_id_216];
                        let parityOperation : ((Qubit[], Qubit) => Unit) = EncodeIntegerAsParityOperation(integer);
                        let _ : Result[] = BernsteinVazirani_Empty_(parityOperation, nQubits);
                        _index_id_216 += 1;
                    }

                }

            }
            operation BernsteinVazirani(Uf : ((Qubit[], Qubit) => Unit), n : Int) : Result[] {
                let queryRegister : Qubit[] = AllocateQubitArray(n);
                let target : Qubit = __quantum__rt__qubit_allocate();
                X(target);
                {
                    {
                        ApplyToEachA_Qubit__AdjCtl_(H, queryRegister);
                    }

                    let _apply_res : Unit = {
                        H(target);
                        Uf(queryRegister, target);
                    };
                    {
                        Adjoint ApplyToEachA_Qubit__AdjCtl_(H, queryRegister);
                    }

                    _apply_res
                }

                let resultArray : Result[] = MResetEachZ(queryRegister);
                Reset(target);
                let _generated_ident_288 : Result[] = resultArray;
                __quantum__rt__qubit_release(target);
                ReleaseQubitArray(queryRegister);
                _generated_ident_288
            }
            operation ApplyParityOperation(bitStringAsInt : Int, xRegister : Qubit[], yQubit : Qubit) : Unit {
                let requiredBits : Int = BitSizeI(bitStringAsInt);
                let availableQubits : Int = Length(xRegister);
                Fact(availableQubits >= requiredBits, $"enough qubits");
                {
                    let _range_id_235 : Range = IndexRange_Qubit_(xRegister);
                    mutable _index_id_238 : Int = _range_id_235.Start;
                    let _step_id_243 : Int = _range_id_235.Step;
                    let _end_id_248 : Int = _range_id_235.End;
                    while ((_step_id_243 > 0) and (_index_id_238 <= _end_id_248)) or ((_step_id_243 < 0) and (_index_id_238 >= _end_id_248)) {
                        let index : Int = _index_id_238;
                        if (bitStringAsInt &&& (2^index)) != 0 {
                            CNOT(xRegister[index], yQubit);
                        }

                        _index_id_238 += _step_id_243;
                    }

                }

            }
            function EncodeIntegerAsParityOperation(bitStringAsInt : Int) : ((Qubit[], Qubit) => Unit) {
                return {
                    let arg : Int = bitStringAsInt;
                    / * closure item = 5 captures = [arg] * / _lambda_5
                };
            }
            operation _lambda_5(arg : Int, (hole : Qubit[], hole_1 : Qubit)) : Unit {
                ApplyParityOperation(arg, hole, hole_1)
            }
            operation BernsteinVazirani_Empty_(Uf : ((Qubit[], Qubit) => Unit), n : Int) : Result[] {
                let queryRegister : Qubit[] = AllocateQubitArray(n);
                let target : Qubit = __quantum__rt__qubit_allocate();
                X(target);
                {
                    {
                        ApplyToEachA_Qubit__AdjCtl_(H, queryRegister);
                    }

                    let _apply_res : Unit = {
                        H(target);
                        Uf(queryRegister, target);
                    };
                    {
                        Adjoint ApplyToEachA_Qubit__AdjCtl_(H, queryRegister);
                    }

                    _apply_res
                }

                let resultArray : Result[] = MResetEachZ(queryRegister);
                Reset(target);
                let _generated_ident_288 : Result[] = resultArray;
                __quantum__rt__qubit_release(target);
                ReleaseQubitArray(queryRegister);
                _generated_ident_288
            }
            // entry
            Main()

            AFTER:
            operation Main() : Unit {
                let nQubits : Int = 10;
                let integers : Int[] = [127, 238, 512];
                {
                    let _array_id_207 : Int[] = integers;
                    let _len_id_211 : Int = Length(_array_id_207);
                    mutable _index_id_216 : Int = 0;
                    while _index_id_216 < _len_id_211 {
                        let integer : Int = _array_id_207[_index_id_216];
                        let _ : Result[] = {
                            let __capture : Int = integer;
                            BernsteinVazirani_Empty__closure_(nQubits, __capture)
                        };
                        _index_id_216 += 1;
                    }

                }

            }
            operation BernsteinVazirani(Uf : ((Qubit[], Qubit) => Unit), n : Int) : Result[] {
                let queryRegister : Qubit[] = AllocateQubitArray(n);
                let target : Qubit = __quantum__rt__qubit_allocate();
                X(target);
                {
                    {
                        ApplyToEachA_Qubit__AdjCtl_(H, queryRegister);
                    }

                    let _apply_res : Unit = {
                        H(target);
                        Uf(queryRegister, target);
                    };
                    {
                        Adjoint ApplyToEachA_Qubit__AdjCtl_(H, queryRegister);
                    }

                    _apply_res
                }

                let resultArray : Result[] = MResetEachZ(queryRegister);
                Reset(target);
                let _generated_ident_288 : Result[] = resultArray;
                __quantum__rt__qubit_release(target);
                ReleaseQubitArray(queryRegister);
                _generated_ident_288
            }
            operation ApplyParityOperation(bitStringAsInt : Int, xRegister : Qubit[], yQubit : Qubit) : Unit {
                let requiredBits : Int = BitSizeI(bitStringAsInt);
                let availableQubits : Int = Length(xRegister);
                Fact(availableQubits >= requiredBits, $"enough qubits");
                {
                    let _range_id_235 : Range = IndexRange_Qubit_(xRegister);
                    mutable _index_id_238 : Int = _range_id_235.Start;
                    let _step_id_243 : Int = _range_id_235.Step;
                    let _end_id_248 : Int = _range_id_235.End;
                    while ((_step_id_243 > 0) and (_index_id_238 <= _end_id_248)) or ((_step_id_243 < 0) and (_index_id_238 >= _end_id_248)) {
                        let index : Int = _index_id_238;
                        if (bitStringAsInt &&& (2^index)) != 0 {
                            CNOT(xRegister[index], yQubit);
                        }

                        _index_id_238 += _step_id_243;
                    }

                }

            }
            function EncodeIntegerAsParityOperation(bitStringAsInt : Int) : ((Qubit[], Qubit) => Unit) {
                return {
                    let arg : Int = bitStringAsInt;
                    / * closure item = 5 captures = [arg] * / _lambda_5
                };
            }
            operation _lambda_5(arg : Int, (hole : Qubit[], hole_1 : Qubit)) : Unit {
                ApplyParityOperation(arg, hole, hole_1)
            }
            operation BernsteinVazirani_Empty_(Uf : ((Qubit[], Qubit) => Unit), n : Int) : Result[] {
                let queryRegister : Qubit[] = AllocateQubitArray(n);
                let target : Qubit = __quantum__rt__qubit_allocate();
                X(target);
                {
                    {
                        ApplyToEachA_Qubit__AdjCtl__H_(queryRegister);
                    }

                    let _apply_res : Unit = {
                        H(target);
                        Uf(queryRegister, target);
                    };
                    {
                        Adjoint ApplyToEachA_Qubit__AdjCtl__H_(queryRegister);
                    }

                    _apply_res
                }

                let resultArray : Result[] = MResetEachZ(queryRegister);
                Reset(target);
                let _generated_ident_288 : Result[] = resultArray;
                __quantum__rt__qubit_release(target);
                ReleaseQubitArray(queryRegister);
                _generated_ident_288
            }
            operation BernsteinVazirani_Empty__closure_(n : Int, __capture_0 : Int) : Result[] {
                let queryRegister : Qubit[] = AllocateQubitArray(n);
                let target : Qubit = __quantum__rt__qubit_allocate();
                X(target);
                {
                    {
                        ApplyToEachA_Qubit__AdjCtl__H_(queryRegister);
                    }

                    let _apply_res : Unit = {
                        H(target);
                        _lambda_5(__capture_0, (queryRegister, target));
                    };
                    {
                        Adjoint ApplyToEachA_Qubit__AdjCtl__H_(queryRegister);
                    }

                    _apply_res
                }

                let resultArray : Result[] = MResetEachZ(queryRegister);
                Reset(target);
                let _generated_ident_288 : Result[] = resultArray;
                __quantum__rt__qubit_release(target);
                ReleaseQubitArray(queryRegister);
                _generated_ident_288
            }
            operation ApplyToEachA_Qubit__AdjCtl__H_(register : Qubit[]) : Unit is Adj {
                body ... {
                    {
                        let _array_id_47290 : Qubit[] = register;
                        let _len_id_47294 : Int = Length(_array_id_47290);
                        mutable _index_id_47299 : Int = 0;
                        while _index_id_47299 < _len_id_47294 {
                            let item : Qubit = _array_id_47290[_index_id_47299];
                            H(item);
                            _index_id_47299 += 1;
                        }

                    }

                }
                adjoint ... {
                    {
                        let _array : Qubit[] = register;
                        {
                            let _range_id_47318 : Range = Length(_array) - 1..-1..0;
                            mutable _index_id_47321 : Int = _range_id_47318.Start;
                            let _step_id_47326 : Int = _range_id_47318.Step;
                            let _end_id_47331 : Int = _range_id_47318.End;
                            while ((_step_id_47326 > 0) and (_index_id_47321 <= _end_id_47331)) or ((_step_id_47326 < 0) and (_index_id_47321 >= _end_id_47331)) {
                                let _index : Int = _index_id_47321;
                                let item : Qubit = _array[_index];
                                Adjoint H(item);
                                _index_id_47321 += _step_id_47326;
                            }

                        }

                    }

                }
            }
            operation ApplyToEachA_Qubit__AdjCtl__H_(register : Qubit[]) : Unit is Adj {
                body ... {
                    {
                        let _array_id_47290 : Qubit[] = register;
                        let _len_id_47294 : Int = Length(_array_id_47290);
                        mutable _index_id_47299 : Int = 0;
                        while _index_id_47299 < _len_id_47294 {
                            let item : Qubit = _array_id_47290[_index_id_47299];
                            H(item);
                            _index_id_47299 += 1;
                        }

                    }

                }
                adjoint ... {
                    {
                        let _array : Qubit[] = register;
                        {
                            let _range_id_47318 : Range = Length(_array) - 1..-1..0;
                            mutable _index_id_47321 : Int = _range_id_47318.Start;
                            let _step_id_47326 : Int = _range_id_47318.Step;
                            let _end_id_47331 : Int = _range_id_47318.End;
                            while ((_step_id_47326 > 0) and (_index_id_47321 <= _end_id_47331)) or ((_step_id_47326 < 0) and (_index_id_47321 >= _end_id_47331)) {
                                let _index : Int = _index_id_47321;
                                let item : Qubit = _array[_index];
                                Adjoint H(item);
                                _index_id_47321 += _step_id_47326;
                            }

                        }

                    }

                }
            }
            // entry
            Main()
        "#]],
    );
}

#[test]
fn analysis_deutsch_jozsa_sample_shape() {
    let source = r#"
        import Std.Diagnostics.*;
        import Std.Math.*;
        import Std.Measurement.*;

        operation Main() : Unit {
            let functionsToTest = [SimpleConstantBoolF, SimpleBalancedBoolF, ConstantBoolF, BalancedBoolF];
            for fn in functionsToTest {
                let _ = DeutschJozsa(fn, 5);
            }
        }

        operation DeutschJozsa(Uf : ((Qubit[], Qubit) => Unit), n : Int) : Bool {
            use queryRegister = Qubit[n];
            use target = Qubit();
            X(target);
            H(target);
            within {
                for q in queryRegister {
                    H(q);
                }
            } apply {
                Uf(queryRegister, target);
            }
            mutable result = true;
            for q in queryRegister {
                if MResetZ(q) == One {
                    result = false;
                }
            }
            Reset(target);
            result
        }

        operation SimpleConstantBoolF(args : Qubit[], target : Qubit) : Unit {
            X(target);
        }

        operation SimpleBalancedBoolF(args : Qubit[], target : Qubit) : Unit {
            CX(args[0], target);
        }

        operation ConstantBoolF(args : Qubit[], target : Qubit) : Unit {
            for i in 0..(2^Length(args)) - 1 {
                ApplyControlledOnInt(i, X, args, target);
            }
        }

        operation BalancedBoolF(args : Qubit[], target : Qubit) : Unit {
            for i in 0..2..(2^Length(args)) - 1 {
                ApplyControlledOnInt(i, X, args, target);
            }
        }
                "#;
    check_analysis_with_capabilities(
        source,
        adaptive_qirgen_capabilities(),
        &expect![[r#"
            callable_params: 2
              param: callable_id=<item 1064 in package 1>, path=[1], ty=(Qubit => Unit is Adj + Ctl)
              param: callable_id=<item 7 in package 2>, path=[0], ty=(((Qubit)[], Qubit) => Unit)
            call_sites: 6
              site: hof=ApplyControlledOnInt<Qubit, AdjCtl>, arg=Global(X, Body)
              site: hof=ApplyControlledOnInt<Qubit, AdjCtl>, arg=Global(X, Body)
              site: hof=DeutschJozsa<Empty>, arg=Global(SimpleConstantBoolF, Body)
              site: hof=DeutschJozsa<Empty>, arg=Global(SimpleBalancedBoolF, Body)
              site: hof=DeutschJozsa<Empty>, arg=Global(ConstantBoolF, Body)
              site: hof=DeutschJozsa<Empty>, arg=Global(BalancedBoolF, Body)
            direct_call_sites: 1
              site: callee=H:Adj, default
            lattice states:
              callable Main:
                5: Dynamic"#]],
    );
    check_rewrite_with_capabilities(
        source,
        adaptive_qirgen_capabilities(),
        &expect![[r#"
            BEFORE:
            operation Main() : Unit {
                let functionsToTest : ((Qubit[], Qubit) => Unit)[] = [SimpleConstantBoolF, SimpleBalancedBoolF, ConstantBoolF, BalancedBoolF];
                {
                    let _array_id_244 : ((Qubit[], Qubit) => Unit)[] = functionsToTest;
                    let _len_id_248 : Int = Length(_array_id_244);
                    mutable _index_id_253 : Int = 0;
                    while _index_id_253 < _len_id_248 {
                        let fn : ((Qubit[], Qubit) => Unit) = _array_id_244[_index_id_253];
                        let _ : Bool = DeutschJozsa_Empty_(fn, 5);
                        _index_id_253 += 1;
                    }

                }

            }
            operation DeutschJozsa(Uf : ((Qubit[], Qubit) => Unit), n : Int) : Bool {
                let queryRegister : Qubit[] = AllocateQubitArray(n);
                let target : Qubit = __quantum__rt__qubit_allocate();
                X(target);
                H(target);
                {
                    {
                        {
                            let _array_id_272 : Qubit[] = queryRegister;
                            let _len_id_276 : Int = Length(_array_id_272);
                            mutable _index_id_281 : Int = 0;
                            while _index_id_281 < _len_id_276 {
                                let q : Qubit = _array_id_272[_index_id_281];
                                H(q);
                                _index_id_281 += 1;
                            }

                        }

                    }

                    let _apply_res : Unit = {
                        Uf(queryRegister, target);
                    };
                    {
                        {
                            let _array : Qubit[] = queryRegister;
                            {
                                let _range_id_300 : Range = Length(_array) - 1..-1..0;
                                mutable _index_id_303 : Int = _range_id_300.Start;
                                let _step_id_308 : Int = _range_id_300.Step;
                                let _end_id_313 : Int = _range_id_300.End;
                                while ((_step_id_308 > 0) and (_index_id_303 <= _end_id_313)) or ((_step_id_308 < 0) and (_index_id_303 >= _end_id_313)) {
                                    let _index : Int = _index_id_303;
                                    let q_1 : Qubit = _array[_index];
                                    Adjoint H(q_1);
                                    _index_id_303 += _step_id_308;
                                }

                            }

                        }

                    }

                    _apply_res
                }

                mutable result : Bool = true;
                {
                    let _array_id_343 : Qubit[] = queryRegister;
                    let _len_id_347 : Int = Length(_array_id_343);
                    mutable _index_id_352 : Int = 0;
                    while _index_id_352 < _len_id_347 {
                        let q_2 : Qubit = _array_id_343[_index_id_352];
                        if MResetZ(q_2) == One {
                            result = false;
                        }

                        _index_id_352 += 1;
                    }

                }

                Reset(target);
                let _generated_ident_467 : Bool = result;
                __quantum__rt__qubit_release(target);
                ReleaseQubitArray(queryRegister);
                _generated_ident_467
            }
            operation SimpleConstantBoolF(args : Qubit[], target : Qubit) : Unit {
                X(target);
            }
            operation SimpleBalancedBoolF(args : Qubit[], target : Qubit) : Unit {
                CX(args[0], target);
            }
            operation ConstantBoolF(args : Qubit[], target : Qubit) : Unit {
                {
                    let _range_id_371 : Range = 0..(2^Length(args)) - 1;
                    mutable _index_id_374 : Int = _range_id_371.Start;
                    let _step_id_379 : Int = _range_id_371.Step;
                    let _end_id_384 : Int = _range_id_371.End;
                    while ((_step_id_379 > 0) and (_index_id_374 <= _end_id_384)) or ((_step_id_379 < 0) and (_index_id_374 >= _end_id_384)) {
                        let i : Int = _index_id_374;
                        ApplyControlledOnInt_Qubit__AdjCtl_(i, X, args, target);
                        _index_id_374 += _step_id_379;
                    }

                }

            }
            operation BalancedBoolF(args : Qubit[], target : Qubit) : Unit {
                {
                    let _range_id_414 : Range = 0..2..(2^Length(args)) - 1;
                    mutable _index_id_417 : Int = _range_id_414.Start;
                    let _step_id_422 : Int = _range_id_414.Step;
                    let _end_id_427 : Int = _range_id_414.End;
                    while ((_step_id_422 > 0) and (_index_id_417 <= _end_id_427)) or ((_step_id_422 < 0) and (_index_id_417 >= _end_id_427)) {
                        let i : Int = _index_id_417;
                        ApplyControlledOnInt_Qubit__AdjCtl_(i, X, args, target);
                        _index_id_417 += _step_id_422;
                    }

                }

            }
            operation DeutschJozsa_Empty_(Uf : ((Qubit[], Qubit) => Unit), n : Int) : Bool {
                let queryRegister : Qubit[] = AllocateQubitArray(n);
                let target : Qubit = __quantum__rt__qubit_allocate();
                X(target);
                H(target);
                {
                    {
                        {
                            let _array_id_272 : Qubit[] = queryRegister;
                            let _len_id_276 : Int = Length(_array_id_272);
                            mutable _index_id_281 : Int = 0;
                            while _index_id_281 < _len_id_276 {
                                let q : Qubit = _array_id_272[_index_id_281];
                                H(q);
                                _index_id_281 += 1;
                            }

                        }

                    }

                    let _apply_res : Unit = {
                        Uf(queryRegister, target);
                    };
                    {
                        {
                            let _array : Qubit[] = queryRegister;
                            {
                                let _range_id_300 : Range = Length(_array) - 1..-1..0;
                                mutable _index_id_303 : Int = _range_id_300.Start;
                                let _step_id_308 : Int = _range_id_300.Step;
                                let _end_id_313 : Int = _range_id_300.End;
                                while ((_step_id_308 > 0) and (_index_id_303 <= _end_id_313)) or ((_step_id_308 < 0) and (_index_id_303 >= _end_id_313)) {
                                    let _index : Int = _index_id_303;
                                    let q_1 : Qubit = _array[_index];
                                    Adjoint H(q_1);
                                    _index_id_303 += _step_id_308;
                                }

                            }

                        }

                    }

                    _apply_res
                }

                mutable result : Bool = true;
                {
                    let _array_id_343 : Qubit[] = queryRegister;
                    let _len_id_347 : Int = Length(_array_id_343);
                    mutable _index_id_352 : Int = 0;
                    while _index_id_352 < _len_id_347 {
                        let q_2 : Qubit = _array_id_343[_index_id_352];
                        if MResetZ(q_2) == One {
                            result = false;
                        }

                        _index_id_352 += 1;
                    }

                }

                Reset(target);
                let _generated_ident_467 : Bool = result;
                __quantum__rt__qubit_release(target);
                ReleaseQubitArray(queryRegister);
                _generated_ident_467
            }
            // entry
            Main()

            AFTER:
            operation Main() : Unit {
                let functionsToTest : ((Qubit[], Qubit) => Unit)[] = [SimpleConstantBoolF, SimpleBalancedBoolF, ConstantBoolF, BalancedBoolF];
                {
                    let _array_id_244 : ((Qubit[], Qubit) => Unit)[] = functionsToTest;
                    let _len_id_248 : Int = Length(_array_id_244);
                    mutable _index_id_253 : Int = 0;
                    while _index_id_253 < _len_id_248 {
                        let fn : ((Qubit[], Qubit) => Unit) = _array_id_244[_index_id_253];
                        let _ : Bool = {
                            [(), (), (), ()][_index_id_253];
                            if (_index_id_253 == 0) or (_index_id_253 == -4) {
                                DeutschJozsa_Empty__SimpleConstantBoolF_(5)
                            } else if (_index_id_253 == 1) or (_index_id_253 == -3) {
                                DeutschJozsa_Empty__SimpleBalancedBoolF_(5)
                            } else if (_index_id_253 == 2) or (_index_id_253 == -2) {
                                DeutschJozsa_Empty__ConstantBoolF_(5)
                            } else {
                                DeutschJozsa_Empty__BalancedBoolF_(5)
                            }
                        };
                        _index_id_253 += 1;
                    }

                }

            }
            operation DeutschJozsa(Uf : ((Qubit[], Qubit) => Unit), n : Int) : Bool {
                let queryRegister : Qubit[] = AllocateQubitArray(n);
                let target : Qubit = __quantum__rt__qubit_allocate();
                X(target);
                H(target);
                {
                    {
                        {
                            let _array_id_272 : Qubit[] = queryRegister;
                            let _len_id_276 : Int = Length(_array_id_272);
                            mutable _index_id_281 : Int = 0;
                            while _index_id_281 < _len_id_276 {
                                let q : Qubit = _array_id_272[_index_id_281];
                                H(q);
                                _index_id_281 += 1;
                            }

                        }

                    }

                    let _apply_res : Unit = {
                        Uf(queryRegister, target);
                    };
                    {
                        {
                            let _array : Qubit[] = queryRegister;
                            {
                                let _range_id_300 : Range = Length(_array) - 1..-1..0;
                                mutable _index_id_303 : Int = _range_id_300.Start;
                                let _step_id_308 : Int = _range_id_300.Step;
                                let _end_id_313 : Int = _range_id_300.End;
                                while ((_step_id_308 > 0) and (_index_id_303 <= _end_id_313)) or ((_step_id_308 < 0) and (_index_id_303 >= _end_id_313)) {
                                    let _index : Int = _index_id_303;
                                    let q_1 : Qubit = _array[_index];
                                    Adjoint H(q_1);
                                    _index_id_303 += _step_id_308;
                                }

                            }

                        }

                    }

                    _apply_res
                }

                mutable result : Bool = true;
                {
                    let _array_id_343 : Qubit[] = queryRegister;
                    let _len_id_347 : Int = Length(_array_id_343);
                    mutable _index_id_352 : Int = 0;
                    while _index_id_352 < _len_id_347 {
                        let q_2 : Qubit = _array_id_343[_index_id_352];
                        if MResetZ(q_2) == One {
                            result = false;
                        }

                        _index_id_352 += 1;
                    }

                }

                Reset(target);
                let _generated_ident_467 : Bool = result;
                __quantum__rt__qubit_release(target);
                ReleaseQubitArray(queryRegister);
                _generated_ident_467
            }
            operation SimpleConstantBoolF(args : Qubit[], target : Qubit) : Unit {
                X(target);
            }
            operation SimpleBalancedBoolF(args : Qubit[], target : Qubit) : Unit {
                CX(args[0], target);
            }
            operation ConstantBoolF(args : Qubit[], target : Qubit) : Unit {
                {
                    let _range_id_371 : Range = 0..(2^Length(args)) - 1;
                    mutable _index_id_374 : Int = _range_id_371.Start;
                    let _step_id_379 : Int = _range_id_371.Step;
                    let _end_id_384 : Int = _range_id_371.End;
                    while ((_step_id_379 > 0) and (_index_id_374 <= _end_id_384)) or ((_step_id_379 < 0) and (_index_id_374 >= _end_id_384)) {
                        let i : Int = _index_id_374;
                        ApplyControlledOnInt_Qubit__AdjCtl__X_(i, args, target);
                        _index_id_374 += _step_id_379;
                    }

                }

            }
            operation BalancedBoolF(args : Qubit[], target : Qubit) : Unit {
                {
                    let _range_id_414 : Range = 0..2..(2^Length(args)) - 1;
                    mutable _index_id_417 : Int = _range_id_414.Start;
                    let _step_id_422 : Int = _range_id_414.Step;
                    let _end_id_427 : Int = _range_id_414.End;
                    while ((_step_id_422 > 0) and (_index_id_417 <= _end_id_427)) or ((_step_id_422 < 0) and (_index_id_417 >= _end_id_427)) {
                        let i : Int = _index_id_417;
                        ApplyControlledOnInt_Qubit__AdjCtl__X_(i, args, target);
                        _index_id_417 += _step_id_422;
                    }

                }

            }
            operation DeutschJozsa_Empty_(Uf : ((Qubit[], Qubit) => Unit), n : Int) : Bool {
                let queryRegister : Qubit[] = AllocateQubitArray(n);
                let target : Qubit = __quantum__rt__qubit_allocate();
                X(target);
                H(target);
                {
                    {
                        {
                            let _array_id_272 : Qubit[] = queryRegister;
                            let _len_id_276 : Int = Length(_array_id_272);
                            mutable _index_id_281 : Int = 0;
                            while _index_id_281 < _len_id_276 {
                                let q : Qubit = _array_id_272[_index_id_281];
                                H(q);
                                _index_id_281 += 1;
                            }

                        }

                    }

                    let _apply_res : Unit = {
                        Uf(queryRegister, target);
                    };
                    {
                        {
                            let _array : Qubit[] = queryRegister;
                            {
                                let _range_id_300 : Range = Length(_array) - 1..-1..0;
                                mutable _index_id_303 : Int = _range_id_300.Start;
                                let _step_id_308 : Int = _range_id_300.Step;
                                let _end_id_313 : Int = _range_id_300.End;
                                while ((_step_id_308 > 0) and (_index_id_303 <= _end_id_313)) or ((_step_id_308 < 0) and (_index_id_303 >= _end_id_313)) {
                                    let _index : Int = _index_id_303;
                                    let q_1 : Qubit = _array[_index];
                                    Adjoint H(q_1);
                                    _index_id_303 += _step_id_308;
                                }

                            }

                        }

                    }

                    _apply_res
                }

                mutable result : Bool = true;
                {
                    let _array_id_343 : Qubit[] = queryRegister;
                    let _len_id_347 : Int = Length(_array_id_343);
                    mutable _index_id_352 : Int = 0;
                    while _index_id_352 < _len_id_347 {
                        let q_2 : Qubit = _array_id_343[_index_id_352];
                        if MResetZ(q_2) == One {
                            result = false;
                        }

                        _index_id_352 += 1;
                    }

                }

                Reset(target);
                let _generated_ident_467 : Bool = result;
                __quantum__rt__qubit_release(target);
                ReleaseQubitArray(queryRegister);
                _generated_ident_467
            }
            operation ApplyControlledOnInt_Qubit__AdjCtl__X_(numberState : Int, controlRegister : Qubit[], target : Qubit) : Unit is Adj + Ctl {
                body ... {
                    {
                        {
                            ApplyPauliFromInt(PauliX, false, numberState, controlRegister);
                        }

                        let _apply_res : Unit = {
                            Controlled X(controlRegister, target);
                        };
                        {
                            Adjoint ApplyPauliFromInt(PauliX, false, numberState, controlRegister);
                        }

                        _apply_res
                    }

                }
                adjoint ... {
                    {
                        {
                            ApplyPauliFromInt(PauliX, false, numberState, controlRegister);
                        }

                        let _apply_res : Unit = {
                            Controlled Adjoint X(controlRegister, target);
                        };
                        {
                            Adjoint ApplyPauliFromInt(PauliX, false, numberState, controlRegister);
                        }

                        _apply_res
                    }

                }
                controlled (ctls, ...) {
                    {
                        {
                            ApplyPauliFromInt(PauliX, false, numberState, controlRegister);
                        }

                        let _apply_res : Unit = {
                            Controlled Controlled X(ctls, (controlRegister, target));
                        };
                        {
                            Adjoint ApplyPauliFromInt(PauliX, false, numberState, controlRegister);
                        }

                        _apply_res
                    }

                }
                controlled adjoint (ctls, ...) {
                    {
                        {
                            ApplyPauliFromInt(PauliX, false, numberState, controlRegister);
                        }

                        let _apply_res : Unit = {
                            Controlled Controlled Adjoint X(ctls, (controlRegister, target));
                        };
                        {
                            Adjoint ApplyPauliFromInt(PauliX, false, numberState, controlRegister);
                        }

                        _apply_res
                    }

                }
            }
            operation DeutschJozsa_Empty__SimpleConstantBoolF_(n : Int) : Bool {
                let queryRegister : Qubit[] = AllocateQubitArray(n);
                let target : Qubit = __quantum__rt__qubit_allocate();
                X(target);
                H(target);
                {
                    {
                        {
                            let _array_id_272 : Qubit[] = queryRegister;
                            let _len_id_276 : Int = Length(_array_id_272);
                            mutable _index_id_281 : Int = 0;
                            while _index_id_281 < _len_id_276 {
                                let q : Qubit = _array_id_272[_index_id_281];
                                H(q);
                                _index_id_281 += 1;
                            }

                        }

                    }

                    let _apply_res : Unit = {
                        SimpleConstantBoolF(queryRegister, target);
                    };
                    {
                        {
                            let _array : Qubit[] = queryRegister;
                            {
                                let _range_id_300 : Range = Length(_array) - 1..-1..0;
                                mutable _index_id_303 : Int = _range_id_300.Start;
                                let _step_id_308 : Int = _range_id_300.Step;
                                let _end_id_313 : Int = _range_id_300.End;
                                while ((_step_id_308 > 0) and (_index_id_303 <= _end_id_313)) or ((_step_id_308 < 0) and (_index_id_303 >= _end_id_313)) {
                                    let _index : Int = _index_id_303;
                                    let q_1 : Qubit = _array[_index];
                                    Adjoint H(q_1);
                                    _index_id_303 += _step_id_308;
                                }

                            }

                        }

                    }

                    _apply_res
                }

                mutable result : Bool = true;
                {
                    let _array_id_343 : Qubit[] = queryRegister;
                    let _len_id_347 : Int = Length(_array_id_343);
                    mutable _index_id_352 : Int = 0;
                    while _index_id_352 < _len_id_347 {
                        let q_2 : Qubit = _array_id_343[_index_id_352];
                        if MResetZ(q_2) == One {
                            result = false;
                        }

                        _index_id_352 += 1;
                    }

                }

                Reset(target);
                let _generated_ident_467 : Bool = result;
                __quantum__rt__qubit_release(target);
                ReleaseQubitArray(queryRegister);
                _generated_ident_467
            }
            operation DeutschJozsa_Empty__SimpleBalancedBoolF_(n : Int) : Bool {
                let queryRegister : Qubit[] = AllocateQubitArray(n);
                let target : Qubit = __quantum__rt__qubit_allocate();
                X(target);
                H(target);
                {
                    {
                        {
                            let _array_id_272 : Qubit[] = queryRegister;
                            let _len_id_276 : Int = Length(_array_id_272);
                            mutable _index_id_281 : Int = 0;
                            while _index_id_281 < _len_id_276 {
                                let q : Qubit = _array_id_272[_index_id_281];
                                H(q);
                                _index_id_281 += 1;
                            }

                        }

                    }

                    let _apply_res : Unit = {
                        SimpleBalancedBoolF(queryRegister, target);
                    };
                    {
                        {
                            let _array : Qubit[] = queryRegister;
                            {
                                let _range_id_300 : Range = Length(_array) - 1..-1..0;
                                mutable _index_id_303 : Int = _range_id_300.Start;
                                let _step_id_308 : Int = _range_id_300.Step;
                                let _end_id_313 : Int = _range_id_300.End;
                                while ((_step_id_308 > 0) and (_index_id_303 <= _end_id_313)) or ((_step_id_308 < 0) and (_index_id_303 >= _end_id_313)) {
                                    let _index : Int = _index_id_303;
                                    let q_1 : Qubit = _array[_index];
                                    Adjoint H(q_1);
                                    _index_id_303 += _step_id_308;
                                }

                            }

                        }

                    }

                    _apply_res
                }

                mutable result : Bool = true;
                {
                    let _array_id_343 : Qubit[] = queryRegister;
                    let _len_id_347 : Int = Length(_array_id_343);
                    mutable _index_id_352 : Int = 0;
                    while _index_id_352 < _len_id_347 {
                        let q_2 : Qubit = _array_id_343[_index_id_352];
                        if MResetZ(q_2) == One {
                            result = false;
                        }

                        _index_id_352 += 1;
                    }

                }

                Reset(target);
                let _generated_ident_467 : Bool = result;
                __quantum__rt__qubit_release(target);
                ReleaseQubitArray(queryRegister);
                _generated_ident_467
            }
            operation DeutschJozsa_Empty__ConstantBoolF_(n : Int) : Bool {
                let queryRegister : Qubit[] = AllocateQubitArray(n);
                let target : Qubit = __quantum__rt__qubit_allocate();
                X(target);
                H(target);
                {
                    {
                        {
                            let _array_id_272 : Qubit[] = queryRegister;
                            let _len_id_276 : Int = Length(_array_id_272);
                            mutable _index_id_281 : Int = 0;
                            while _index_id_281 < _len_id_276 {
                                let q : Qubit = _array_id_272[_index_id_281];
                                H(q);
                                _index_id_281 += 1;
                            }

                        }

                    }

                    let _apply_res : Unit = {
                        ConstantBoolF(queryRegister, target);
                    };
                    {
                        {
                            let _array : Qubit[] = queryRegister;
                            {
                                let _range_id_300 : Range = Length(_array) - 1..-1..0;
                                mutable _index_id_303 : Int = _range_id_300.Start;
                                let _step_id_308 : Int = _range_id_300.Step;
                                let _end_id_313 : Int = _range_id_300.End;
                                while ((_step_id_308 > 0) and (_index_id_303 <= _end_id_313)) or ((_step_id_308 < 0) and (_index_id_303 >= _end_id_313)) {
                                    let _index : Int = _index_id_303;
                                    let q_1 : Qubit = _array[_index];
                                    Adjoint H(q_1);
                                    _index_id_303 += _step_id_308;
                                }

                            }

                        }

                    }

                    _apply_res
                }

                mutable result : Bool = true;
                {
                    let _array_id_343 : Qubit[] = queryRegister;
                    let _len_id_347 : Int = Length(_array_id_343);
                    mutable _index_id_352 : Int = 0;
                    while _index_id_352 < _len_id_347 {
                        let q_2 : Qubit = _array_id_343[_index_id_352];
                        if MResetZ(q_2) == One {
                            result = false;
                        }

                        _index_id_352 += 1;
                    }

                }

                Reset(target);
                let _generated_ident_467 : Bool = result;
                __quantum__rt__qubit_release(target);
                ReleaseQubitArray(queryRegister);
                _generated_ident_467
            }
            operation DeutschJozsa_Empty__BalancedBoolF_(n : Int) : Bool {
                let queryRegister : Qubit[] = AllocateQubitArray(n);
                let target : Qubit = __quantum__rt__qubit_allocate();
                X(target);
                H(target);
                {
                    {
                        {
                            let _array_id_272 : Qubit[] = queryRegister;
                            let _len_id_276 : Int = Length(_array_id_272);
                            mutable _index_id_281 : Int = 0;
                            while _index_id_281 < _len_id_276 {
                                let q : Qubit = _array_id_272[_index_id_281];
                                H(q);
                                _index_id_281 += 1;
                            }

                        }

                    }

                    let _apply_res : Unit = {
                        BalancedBoolF(queryRegister, target);
                    };
                    {
                        {
                            let _array : Qubit[] = queryRegister;
                            {
                                let _range_id_300 : Range = Length(_array) - 1..-1..0;
                                mutable _index_id_303 : Int = _range_id_300.Start;
                                let _step_id_308 : Int = _range_id_300.Step;
                                let _end_id_313 : Int = _range_id_300.End;
                                while ((_step_id_308 > 0) and (_index_id_303 <= _end_id_313)) or ((_step_id_308 < 0) and (_index_id_303 >= _end_id_313)) {
                                    let _index : Int = _index_id_303;
                                    let q_1 : Qubit = _array[_index];
                                    Adjoint H(q_1);
                                    _index_id_303 += _step_id_308;
                                }

                            }

                        }

                    }

                    _apply_res
                }

                mutable result : Bool = true;
                {
                    let _array_id_343 : Qubit[] = queryRegister;
                    let _len_id_347 : Int = Length(_array_id_343);
                    mutable _index_id_352 : Int = 0;
                    while _index_id_352 < _len_id_347 {
                        let q_2 : Qubit = _array_id_343[_index_id_352];
                        if MResetZ(q_2) == One {
                            result = false;
                        }

                        _index_id_352 += 1;
                    }

                }

                Reset(target);
                let _generated_ident_467 : Bool = result;
                __quantum__rt__qubit_release(target);
                ReleaseQubitArray(queryRegister);
                _generated_ident_467
            }
            // entry
            Main()
        "#]],
    );
}

#[test]
fn full_pipeline_handles_stdlib_apply_to_each() {
    let source = r#"
        open Std.Canon;
        operation Main() : Unit {
            use qs = Qubit[3];
            ApplyToEach(H, qs);
        }
        "#;
    check_pipeline(source);
    check_rewrite(
        source,
        &expect![[r#"
            BEFORE:
            operation Main() : Unit {
                let qs : Qubit[] = AllocateQubitArray(3);
                ApplyToEach_Qubit__AdjCtl_(H, qs);
                ReleaseQubitArray(qs);
            }
            // entry
            Main()

            AFTER:
            operation Main() : Unit {
                let qs : Qubit[] = AllocateQubitArray(3);
                ApplyToEach_Qubit__AdjCtl__H_(qs);
                ReleaseQubitArray(qs);
            }
            operation ApplyToEach_Qubit__AdjCtl__H_(register : Qubit[]) : Unit {
                {
                    let _array_id_47252 : Qubit[] = register;
                    let _len_id_47256 : Int = Length(_array_id_47252);
                    mutable _index_id_47261 : Int = 0;
                    while _index_id_47261 < _len_id_47256 {
                        let item : Qubit = _array_id_47252[_index_id_47261];
                        H(item);
                        _index_id_47261 += 1;
                    }

                }

            }
            // entry
            Main()
        "#]],
    );
}

#[test]
fn full_pipeline_handles_stdlib_apply_to_each_with_custom_intrinsic() {
    let source = r#"
        open Std.Canon;
        operation Main() : Unit {
            use qs = Qubit[3];
            ApplyToEach(SX, qs);
        }
        "#;
    check_pipeline(source);
    check_rewrite(
        source,
        &expect![[r#"
            BEFORE:
            operation Main() : Unit {
                let qs : Qubit[] = AllocateQubitArray(3);
                ApplyToEach_Qubit__AdjCtl_(SX, qs);
                ReleaseQubitArray(qs);
            }
            // entry
            Main()

            AFTER:
            operation Main() : Unit {
                let qs : Qubit[] = AllocateQubitArray(3);
                ApplyToEach_Qubit__AdjCtl__SX_(qs);
                ReleaseQubitArray(qs);
            }
            operation ApplyToEach_Qubit__AdjCtl__SX_(register : Qubit[]) : Unit {
                {
                    let _array_id_47252 : Qubit[] = register;
                    let _len_id_47256 : Int = Length(_array_id_47252);
                    mutable _index_id_47261 : Int = 0;
                    while _index_id_47261 < _len_id_47256 {
                        let item : Qubit = _array_id_47252[_index_id_47261];
                        SX(item);
                        _index_id_47261 += 1;
                    }

                }

            }
            // entry
            Main()
        "#]],
    );
}

#[test]
fn apply_to_each_body_callable_defunctionalizes() {
    let source = r#"
        open Std.Canon;
        operation Main() : Unit {
            use qs = Qubit[3];
            ApplyToEach(H, qs);
        }
        "#;
    check_invariants(source);
    check_rewrite(
        source,
        &expect![[r#"
            BEFORE:
            operation Main() : Unit {
                let qs : Qubit[] = AllocateQubitArray(3);
                ApplyToEach_Qubit__AdjCtl_(H, qs);
                ReleaseQubitArray(qs);
            }
            // entry
            Main()

            AFTER:
            operation Main() : Unit {
                let qs : Qubit[] = AllocateQubitArray(3);
                ApplyToEach_Qubit__AdjCtl__H_(qs);
                ReleaseQubitArray(qs);
            }
            operation ApplyToEach_Qubit__AdjCtl__H_(register : Qubit[]) : Unit {
                {
                    let _array_id_47252 : Qubit[] = register;
                    let _len_id_47256 : Int = Length(_array_id_47252);
                    mutable _index_id_47261 : Int = 0;
                    while _index_id_47261 < _len_id_47256 {
                        let item : Qubit = _array_id_47252[_index_id_47261];
                        H(item);
                        _index_id_47261 += 1;
                    }

                }

            }
            // entry
            Main()
        "#]],
    );
}

#[test]
fn apply_to_each_a_adjoint_callable_defunctionalizes() {
    let source = r#"
        open Std.Canon;
        operation Main() : Unit {
            use qs = Qubit[3];
            ApplyToEachA(S, qs);
            Adjoint ApplyToEachA(S, qs);
        }
        "#;
    check_invariants(source);
    check_rewrite(
        source,
        &expect![[r#"
            BEFORE:
            operation Main() : Unit {
                let qs : Qubit[] = AllocateQubitArray(3);
                ApplyToEachA_Qubit__AdjCtl_(S, qs);
                Adjoint ApplyToEachA_Qubit__AdjCtl_(S, qs);
                ReleaseQubitArray(qs);
            }
            // entry
            Main()

            AFTER:
            operation Main() : Unit {
                let qs : Qubit[] = AllocateQubitArray(3);
                ApplyToEachA_Qubit__AdjCtl__S_(qs);
                Adjoint ApplyToEachA_Qubit__AdjCtl__S_(qs);
                ReleaseQubitArray(qs);
            }
            operation ApplyToEachA_Qubit__AdjCtl__S_(register : Qubit[]) : Unit is Adj {
                body ... {
                    {
                        let _array_id_47280 : Qubit[] = register;
                        let _len_id_47284 : Int = Length(_array_id_47280);
                        mutable _index_id_47289 : Int = 0;
                        while _index_id_47289 < _len_id_47284 {
                            let item : Qubit = _array_id_47280[_index_id_47289];
                            S(item);
                            _index_id_47289 += 1;
                        }

                    }

                }
                adjoint ... {
                    {
                        let _array : Qubit[] = register;
                        {
                            let _range_id_47308 : Range = Length(_array) - 1..-1..0;
                            mutable _index_id_47311 : Int = _range_id_47308.Start;
                            let _step_id_47316 : Int = _range_id_47308.Step;
                            let _end_id_47321 : Int = _range_id_47308.End;
                            while ((_step_id_47316 > 0) and (_index_id_47311 <= _end_id_47321)) or ((_step_id_47316 < 0) and (_index_id_47311 >= _end_id_47321)) {
                                let _index : Int = _index_id_47311;
                                let item : Qubit = _array[_index];
                                Adjoint S(item);
                                _index_id_47311 += _step_id_47316;
                            }

                        }

                    }

                }
            }
            // entry
            Main()
        "#]],
    );
}

#[test]
fn apply_to_each_c_controlled_callable_defunctionalizes() {
    let source = r#"
        open Std.Canon;
        operation Main() : Unit {
            use (ctl, qs) = (Qubit(), Qubit[3]);
            ApplyToEachC(X, qs);
        }
        "#;
    check_invariants(source);
    check_rewrite(
        source,
        &expect![[r#"
            BEFORE:
            operation Main() : Unit {
                let _generated_ident_25 : Qubit = __quantum__rt__qubit_allocate();
                let _generated_ident_27 : Qubit[] = AllocateQubitArray(3);
                let (ctl : Qubit, qs : Qubit[]) = (_generated_ident_25, _generated_ident_27);
                ApplyToEachC_Qubit__AdjCtl_(X, qs);
                ReleaseQubitArray(_generated_ident_27);
                __quantum__rt__qubit_release(_generated_ident_25);
            }
            // entry
            Main()

            AFTER:
            operation Main() : Unit {
                let _generated_ident_25 : Qubit = __quantum__rt__qubit_allocate();
                let _generated_ident_27 : Qubit[] = AllocateQubitArray(3);
                let (ctl : Qubit, qs : Qubit[]) = (_generated_ident_25, _generated_ident_27);
                ApplyToEachC_Qubit__AdjCtl__X_(qs);
                ReleaseQubitArray(_generated_ident_27);
                __quantum__rt__qubit_release(_generated_ident_25);
            }
            operation ApplyToEachC_Qubit__AdjCtl__X_(register : Qubit[]) : Unit is Ctl {
                body ... {
                    {
                        let _array_id_47351 : Qubit[] = register;
                        let _len_id_47355 : Int = Length(_array_id_47351);
                        mutable _index_id_47360 : Int = 0;
                        while _index_id_47360 < _len_id_47355 {
                            let item : Qubit = _array_id_47351[_index_id_47360];
                            X(item);
                            _index_id_47360 += 1;
                        }

                    }

                }
                controlled (ctls, ...) {
                    {
                        let _array_id_47379 : Qubit[] = register;
                        let _len_id_47383 : Int = Length(_array_id_47379);
                        mutable _index_id_47388 : Int = 0;
                        while _index_id_47388 < _len_id_47383 {
                            let item : Qubit = _array_id_47379[_index_id_47388];
                            Controlled X(ctls, item);
                            _index_id_47388 += 1;
                        }

                    }

                }
            }
            // entry
            Main()
        "#]],
    );
}

#[test]
fn apply_to_each_ca_callable_defunctionalizes() {
    let source = r#"
        open Std.Canon;
        operation Main() : Unit {
            use qs = Qubit[3];
            ApplyToEachCA(S, qs);
        }
        "#;
    check_invariants(source);
    check_rewrite(
        source,
        &expect![[r#"
            BEFORE:
            operation Main() : Unit {
                let qs : Qubit[] = AllocateQubitArray(3);
                ApplyToEachCA_Qubit__AdjCtl_(S, qs);
                ReleaseQubitArray(qs);
            }
            // entry
            Main()

            AFTER:
            operation Main() : Unit {
                let qs : Qubit[] = AllocateQubitArray(3);
                ApplyToEachCA_Qubit__AdjCtl__S_(qs);
                ReleaseQubitArray(qs);
            }
            operation ApplyToEachCA_Qubit__AdjCtl__S_(register : Qubit[]) : Unit is Adj + Ctl {
                body ... {
                    {
                        let _array_id_47407 : Qubit[] = register;
                        let _len_id_47411 : Int = Length(_array_id_47407);
                        mutable _index_id_47416 : Int = 0;
                        while _index_id_47416 < _len_id_47411 {
                            let item : Qubit = _array_id_47407[_index_id_47416];
                            S(item);
                            _index_id_47416 += 1;
                        }

                    }

                }
                adjoint ... {
                    {
                        let _array : Qubit[] = register;
                        {
                            let _range_id_47435 : Range = Length(_array) - 1..-1..0;
                            mutable _index_id_47438 : Int = _range_id_47435.Start;
                            let _step_id_47443 : Int = _range_id_47435.Step;
                            let _end_id_47448 : Int = _range_id_47435.End;
                            while ((_step_id_47443 > 0) and (_index_id_47438 <= _end_id_47448)) or ((_step_id_47443 < 0) and (_index_id_47438 >= _end_id_47448)) {
                                let _index : Int = _index_id_47438;
                                let item : Qubit = _array[_index];
                                Adjoint S(item);
                                _index_id_47438 += _step_id_47443;
                            }

                        }

                    }

                }
                controlled (ctls, ...) {
                    {
                        let _array_id_47478 : Qubit[] = register;
                        let _len_id_47482 : Int = Length(_array_id_47478);
                        mutable _index_id_47487 : Int = 0;
                        while _index_id_47487 < _len_id_47482 {
                            let item : Qubit = _array_id_47478[_index_id_47487];
                            Controlled S(ctls, item);
                            _index_id_47487 += 1;
                        }

                    }

                }
                controlled adjoint (ctls, ...) {
                    {
                        let _array : Qubit[] = register;
                        {
                            let _range_id_47506 : Range = Length(_array) - 1..-1..0;
                            mutable _index_id_47509 : Int = _range_id_47506.Start;
                            let _step_id_47514 : Int = _range_id_47506.Step;
                            let _end_id_47519 : Int = _range_id_47506.End;
                            while ((_step_id_47514 > 0) and (_index_id_47509 <= _end_id_47519)) or ((_step_id_47514 < 0) and (_index_id_47509 >= _end_id_47519)) {
                                let _index : Int = _index_id_47509;
                                let item : Qubit = _array[_index];
                                Controlled Adjoint S(ctls, item);
                                _index_id_47509 += _step_id_47514;
                            }

                        }

                    }

                }
            }
            // entry
            Main()
        "#]],
    );
}

#[test]
fn cross_package_apply_to_each_closure_arg_defunctionalizes() {
    let source = r#"
        open Std.Canon;
        operation Main() : Unit {
            use qs = Qubit[3];
            let angle = 1.0;
            ApplyToEach(q => Rx(angle, q), qs);
        }
        "#;
    check_invariants(source);
    check_rewrite(
        source,
        &expect![[r#"
            BEFORE:
            operation Main() : Unit {
                let qs : Qubit[] = AllocateQubitArray(3);
                let angle : Double = 1.;
                ApplyToEach_Qubit__Empty_(/ * closure item = 2 captures = [angle] * / _lambda_2, qs);
                ReleaseQubitArray(qs);
            }
            operation _lambda_2(angle : Double, q : Qubit) : Unit {
                Rx(angle, q)
            }
            // entry
            Main()

            AFTER:
            operation Main() : Unit {
                let qs : Qubit[] = AllocateQubitArray(3);
                let angle : Double = 1.;
                ApplyToEach_Qubit__Empty__closure_(qs, angle);
                ReleaseQubitArray(qs);
            }
            operation _lambda_2(angle : Double, q : Qubit) : Unit {
                Rx(angle, q)
            }
            operation ApplyToEach_Qubit__Empty__closure_(register : Qubit[], __capture_0 : Double) : Unit {
                {
                    let _array_id_47252 : Qubit[] = register;
                    let _len_id_47256 : Int = Length(_array_id_47252);
                    mutable _index_id_47261 : Int = 0;
                    while _index_id_47261 < _len_id_47256 {
                        let item : Qubit = _array_id_47252[_index_id_47261];
                        _lambda_2(__capture_0, item);
                        _index_id_47261 += 1;
                    }

                }

            }
            // entry
            Main()
        "#]],
    );
}

#[test]
fn cross_package_apply_to_each_adjoint_arg_defunctionalizes() {
    let source = r#"
        open Std.Canon;
        operation Main() : Unit {
            use qs = Qubit[3];
            ApplyToEach(Adjoint S, qs);
        }
        "#;
    check_invariants(source);
    check_rewrite(
        source,
        &expect![[r#"
            BEFORE:
            operation Main() : Unit {
                let qs : Qubit[] = AllocateQubitArray(3);
                ApplyToEach_Qubit__AdjCtl_(Adjoint S, qs);
                ReleaseQubitArray(qs);
            }
            // entry
            Main()

            AFTER:
            operation Main() : Unit {
                let qs : Qubit[] = AllocateQubitArray(3);
                ApplyToEach_Qubit__AdjCtl__Adj_S_(qs);
                ReleaseQubitArray(qs);
            }
            operation ApplyToEach_Qubit__AdjCtl__Adj_S_(register : Qubit[]) : Unit {
                {
                    let _array_id_47252 : Qubit[] = register;
                    let _len_id_47256 : Int = Length(_array_id_47252);
                    mutable _index_id_47261 : Int = 0;
                    while _index_id_47261 < _len_id_47256 {
                        let item : Qubit = _array_id_47252[_index_id_47261];
                        Adjoint S(item);
                        _index_id_47261 += 1;
                    }

                }

            }
            // entry
            Main()
        "#]],
    );
}

#[test]
fn adjoint_cross_package_apply_to_each_ca_defunctionalizes() {
    let source = r#"
        open Std.Canon;
        operation Main() : Unit {
            use qs = Qubit[3];
            Adjoint ApplyToEachCA(S, qs);
        }
        "#;
    check_invariants(source);
    check_rewrite(
        source,
        &expect![[r#"
            BEFORE:
            operation Main() : Unit {
                let qs : Qubit[] = AllocateQubitArray(3);
                Adjoint ApplyToEachCA_Qubit__AdjCtl_(S, qs);
                ReleaseQubitArray(qs);
            }
            // entry
            Main()

            AFTER:
            operation Main() : Unit {
                let qs : Qubit[] = AllocateQubitArray(3);
                Adjoint ApplyToEachCA_Qubit__AdjCtl__S_(qs);
                ReleaseQubitArray(qs);
            }
            operation ApplyToEachCA_Qubit__AdjCtl__S_(register : Qubit[]) : Unit is Adj + Ctl {
                body ... {
                    {
                        let _array_id_47407 : Qubit[] = register;
                        let _len_id_47411 : Int = Length(_array_id_47407);
                        mutable _index_id_47416 : Int = 0;
                        while _index_id_47416 < _len_id_47411 {
                            let item : Qubit = _array_id_47407[_index_id_47416];
                            S(item);
                            _index_id_47416 += 1;
                        }

                    }

                }
                adjoint ... {
                    {
                        let _array : Qubit[] = register;
                        {
                            let _range_id_47435 : Range = Length(_array) - 1..-1..0;
                            mutable _index_id_47438 : Int = _range_id_47435.Start;
                            let _step_id_47443 : Int = _range_id_47435.Step;
                            let _end_id_47448 : Int = _range_id_47435.End;
                            while ((_step_id_47443 > 0) and (_index_id_47438 <= _end_id_47448)) or ((_step_id_47443 < 0) and (_index_id_47438 >= _end_id_47448)) {
                                let _index : Int = _index_id_47438;
                                let item : Qubit = _array[_index];
                                Adjoint S(item);
                                _index_id_47438 += _step_id_47443;
                            }

                        }

                    }

                }
                controlled (ctls, ...) {
                    {
                        let _array_id_47478 : Qubit[] = register;
                        let _len_id_47482 : Int = Length(_array_id_47478);
                        mutable _index_id_47487 : Int = 0;
                        while _index_id_47487 < _len_id_47482 {
                            let item : Qubit = _array_id_47478[_index_id_47487];
                            Controlled S(ctls, item);
                            _index_id_47487 += 1;
                        }

                    }

                }
                controlled adjoint (ctls, ...) {
                    {
                        let _array : Qubit[] = register;
                        {
                            let _range_id_47506 : Range = Length(_array) - 1..-1..0;
                            mutable _index_id_47509 : Int = _range_id_47506.Start;
                            let _step_id_47514 : Int = _range_id_47506.Step;
                            let _end_id_47519 : Int = _range_id_47506.End;
                            while ((_step_id_47514 > 0) and (_index_id_47509 <= _end_id_47519)) or ((_step_id_47514 < 0) and (_index_id_47509 >= _end_id_47519)) {
                                let _index : Int = _index_id_47509;
                                let item : Qubit = _array[_index];
                                Controlled Adjoint S(ctls, item);
                                _index_id_47509 += _step_id_47514;
                            }

                        }

                    }

                }
            }
            // entry
            Main()
        "#]],
    );
}

#[test]
fn controlled_apply_to_each_ca_keeps_body_callable_static() {
    let source = r#"
        open Std.Canon;

        operation PrepareUniform(inputQubits : Qubit[]) : Unit is Adj + Ctl {
            ApplyToEachCA(H, inputQubits);
        }

        operation PrepareAllOnes(inputQubits : Qubit[]) : Unit is Adj + Ctl {
            ApplyToEachCA(X, inputQubits);
        }

        @EntryPoint()
        operation Main() : Unit {
            use qs = Qubit[3];
            let register = [qs[1], qs[2]];
            Controlled PrepareUniform([qs[0]], register);
            Controlled PrepareAllOnes([qs[0]], register);
        }
        "#;
    check_pipeline(source);
    check_rewrite(
        source,
        &expect![[r#"
            BEFORE:
            operation PrepareUniform(inputQubits : Qubit[]) : Unit is Adj + Ctl {
                body ... {
                    ApplyToEachCA_Qubit__AdjCtl_(H, inputQubits);
                }
                adjoint ... {
                    Adjoint ApplyToEachCA_Qubit__AdjCtl_(H, inputQubits);
                }
                controlled (ctls, ...) {
                    Controlled ApplyToEachCA_Qubit__AdjCtl_(ctls, (H, inputQubits));
                }
                controlled adjoint (ctls, ...) {
                    Controlled Adjoint ApplyToEachCA_Qubit__AdjCtl_(ctls, (H, inputQubits));
                }
            }
            operation PrepareAllOnes(inputQubits : Qubit[]) : Unit is Adj + Ctl {
                body ... {
                    ApplyToEachCA_Qubit__AdjCtl_(X, inputQubits);
                }
                adjoint ... {
                    Adjoint ApplyToEachCA_Qubit__AdjCtl_(X, inputQubits);
                }
                controlled (ctls, ...) {
                    Controlled ApplyToEachCA_Qubit__AdjCtl_(ctls, (X, inputQubits));
                }
                controlled adjoint (ctls, ...) {
                    Controlled Adjoint ApplyToEachCA_Qubit__AdjCtl_(ctls, (X, inputQubits));
                }
            }
            operation Main() : Unit {
                let qs : Qubit[] = AllocateQubitArray(3);
                let register : Qubit[] = [qs[1], qs[2]];
                Controlled PrepareUniform([qs[0]], register);
                Controlled PrepareAllOnes([qs[0]], register);
                ReleaseQubitArray(qs);
            }
            // entry
            Main()

            AFTER:
            operation PrepareUniform(inputQubits : Qubit[]) : Unit is Adj + Ctl {
                body ... {
                    ApplyToEachCA_Qubit__AdjCtl__H_(inputQubits);
                }
                adjoint ... {
                    Adjoint ApplyToEachCA_Qubit__AdjCtl__H_(inputQubits);
                }
                controlled (ctls, ...) {
                    Controlled ApplyToEachCA_Qubit__AdjCtl__H_(ctls, inputQubits);
                }
                controlled adjoint (ctls, ...) {
                    Controlled Adjoint ApplyToEachCA_Qubit__AdjCtl__H_(ctls, inputQubits);
                }
            }
            operation PrepareAllOnes(inputQubits : Qubit[]) : Unit is Adj + Ctl {
                body ... {
                    ApplyToEachCA_Qubit__AdjCtl__X_(inputQubits);
                }
                adjoint ... {
                    Adjoint ApplyToEachCA_Qubit__AdjCtl__X_(inputQubits);
                }
                controlled (ctls, ...) {
                    Controlled ApplyToEachCA_Qubit__AdjCtl__X_(ctls, inputQubits);
                }
                controlled adjoint (ctls, ...) {
                    Controlled Adjoint ApplyToEachCA_Qubit__AdjCtl__X_(ctls, inputQubits);
                }
            }
            operation Main() : Unit {
                let qs : Qubit[] = AllocateQubitArray(3);
                let register : Qubit[] = [qs[1], qs[2]];
                Controlled PrepareUniform([qs[0]], register);
                Controlled PrepareAllOnes([qs[0]], register);
                ReleaseQubitArray(qs);
            }
            operation ApplyToEachCA_Qubit__AdjCtl__X_(register : Qubit[]) : Unit is Adj + Ctl {
                body ... {
                    {
                        let _array_id_47407 : Qubit[] = register;
                        let _len_id_47411 : Int = Length(_array_id_47407);
                        mutable _index_id_47416 : Int = 0;
                        while _index_id_47416 < _len_id_47411 {
                            let item : Qubit = _array_id_47407[_index_id_47416];
                            X(item);
                            _index_id_47416 += 1;
                        }

                    }

                }
                adjoint ... {
                    {
                        let _array : Qubit[] = register;
                        {
                            let _range_id_47435 : Range = Length(_array) - 1..-1..0;
                            mutable _index_id_47438 : Int = _range_id_47435.Start;
                            let _step_id_47443 : Int = _range_id_47435.Step;
                            let _end_id_47448 : Int = _range_id_47435.End;
                            while ((_step_id_47443 > 0) and (_index_id_47438 <= _end_id_47448)) or ((_step_id_47443 < 0) and (_index_id_47438 >= _end_id_47448)) {
                                let _index : Int = _index_id_47438;
                                let item : Qubit = _array[_index];
                                Adjoint X(item);
                                _index_id_47438 += _step_id_47443;
                            }

                        }

                    }

                }
                controlled (ctls, ...) {
                    {
                        let _array_id_47478 : Qubit[] = register;
                        let _len_id_47482 : Int = Length(_array_id_47478);
                        mutable _index_id_47487 : Int = 0;
                        while _index_id_47487 < _len_id_47482 {
                            let item : Qubit = _array_id_47478[_index_id_47487];
                            Controlled X(ctls, item);
                            _index_id_47487 += 1;
                        }

                    }

                }
                controlled adjoint (ctls, ...) {
                    {
                        let _array : Qubit[] = register;
                        {
                            let _range_id_47506 : Range = Length(_array) - 1..-1..0;
                            mutable _index_id_47509 : Int = _range_id_47506.Start;
                            let _step_id_47514 : Int = _range_id_47506.Step;
                            let _end_id_47519 : Int = _range_id_47506.End;
                            while ((_step_id_47514 > 0) and (_index_id_47509 <= _end_id_47519)) or ((_step_id_47514 < 0) and (_index_id_47509 >= _end_id_47519)) {
                                let _index : Int = _index_id_47509;
                                let item : Qubit = _array[_index];
                                Controlled Adjoint X(ctls, item);
                                _index_id_47509 += _step_id_47514;
                            }

                        }

                    }

                }
            }
            operation ApplyToEachCA_Qubit__AdjCtl__H_(register : Qubit[]) : Unit is Adj + Ctl {
                body ... {
                    {
                        let _array_id_47407 : Qubit[] = register;
                        let _len_id_47411 : Int = Length(_array_id_47407);
                        mutable _index_id_47416 : Int = 0;
                        while _index_id_47416 < _len_id_47411 {
                            let item : Qubit = _array_id_47407[_index_id_47416];
                            H(item);
                            _index_id_47416 += 1;
                        }

                    }

                }
                adjoint ... {
                    {
                        let _array : Qubit[] = register;
                        {
                            let _range_id_47435 : Range = Length(_array) - 1..-1..0;
                            mutable _index_id_47438 : Int = _range_id_47435.Start;
                            let _step_id_47443 : Int = _range_id_47435.Step;
                            let _end_id_47448 : Int = _range_id_47435.End;
                            while ((_step_id_47443 > 0) and (_index_id_47438 <= _end_id_47448)) or ((_step_id_47443 < 0) and (_index_id_47438 >= _end_id_47448)) {
                                let _index : Int = _index_id_47438;
                                let item : Qubit = _array[_index];
                                Adjoint H(item);
                                _index_id_47438 += _step_id_47443;
                            }

                        }

                    }

                }
                controlled (ctls, ...) {
                    {
                        let _array_id_47478 : Qubit[] = register;
                        let _len_id_47482 : Int = Length(_array_id_47478);
                        mutable _index_id_47487 : Int = 0;
                        while _index_id_47487 < _len_id_47482 {
                            let item : Qubit = _array_id_47478[_index_id_47487];
                            Controlled H(ctls, item);
                            _index_id_47487 += 1;
                        }

                    }

                }
                controlled adjoint (ctls, ...) {
                    {
                        let _array : Qubit[] = register;
                        {
                            let _range_id_47506 : Range = Length(_array) - 1..-1..0;
                            mutable _index_id_47509 : Int = _range_id_47506.Start;
                            let _step_id_47514 : Int = _range_id_47506.Step;
                            let _end_id_47519 : Int = _range_id_47506.End;
                            while ((_step_id_47514 > 0) and (_index_id_47509 <= _end_id_47519)) or ((_step_id_47514 < 0) and (_index_id_47509 >= _end_id_47519)) {
                                let _index : Int = _index_id_47509;
                                let item : Qubit = _array[_index];
                                Controlled Adjoint H(ctls, item);
                                _index_id_47509 += _step_id_47514;
                            }

                        }

                    }

                }
            }
            // entry
            Main()
        "#]],
    );
}

#[test]
fn cross_package_mapped_defunctionalizes() {
    let source = r#"
        open Std.Arrays;
        function Double(x : Int) : Int { x * 2 }
        @EntryPoint()
        operation Main() : Unit {
            let arr = [1, 2, 3];
            let _ = Mapped(Double, arr);
        }
        "#;
    check_pipeline(source);
    check_rewrite(
        source,
        &expect![[r#"
            BEFORE:
            function Double(x : Int) : Int {
                x * 2
            }
            operation Main() : Unit {
                let arr : Int[] = [1, 2, 3];
                let _ : Int[] = Mapped_Int__Int_(Double, arr);
            }
            // entry
            Main()

            AFTER:
            function Double(x : Int) : Int {
                x * 2
            }
            operation Main() : Unit {
                let arr : Int[] = [1, 2, 3];
                let _ : Int[] = Mapped_Int__Int__Double_(arr);
            }
            function Mapped_Int__Int__Double_(array : Int[]) : Int[] {
                mutable mapped : Int[] = [];
                {
                    let _array_id_46766 : Int[] = array;
                    let _len_id_46770 : Int = Length(_array_id_46766);
                    mutable _index_id_46775 : Int = 0;
                    while _index_id_46775 < _len_id_46770 {
                        let element : Int = _array_id_46766[_index_id_46775];
                        mapped += [Double(element)];
                        _index_id_46775 += 1;
                    }

                }

                mapped
            }
            // entry
            Main()
        "#]],
    );
}

#[test]
fn cross_package_for_each_defunctionalizes() {
    let source = r#"
        open Std.Arrays;
        operation Main() : Unit {
            use qs = Qubit[3];
            ForEach(H, qs);
        }
        "#;
    check_pipeline(source);
    check_rewrite(
        source,
        &expect![[r#"
            BEFORE:
            operation Main() : Unit {
                let qs : Qubit[] = AllocateQubitArray(3);
                ForEach_Qubit__Unit__AdjCtl_(H, qs);
                ReleaseQubitArray(qs);
            }
            // entry
            Main()

            AFTER:
            operation Main() : Unit {
                let qs : Qubit[] = AllocateQubitArray(3);
                ForEach_Qubit__Unit__AdjCtl__H_(qs);
                ReleaseQubitArray(qs);
            }
            operation ForEach_Qubit__Unit__AdjCtl__H_(array : Qubit[]) : Unit[] {
                mutable output : Unit[] = [];
                {
                    let _array_id_46538 : Qubit[] = array;
                    let _len_id_46542 : Int = Length(_array_id_46538);
                    mutable _index_id_46547 : Int = 0;
                    while _index_id_46547 < _len_id_46542 {
                        let element : Qubit = _array_id_46538[_index_id_46547];
                        output += [H(element)];
                        _index_id_46547 += 1;
                    }

                }

                output
            }
            // entry
            Main()
        "#]],
    );
}

#[test]
fn stdlib_hof_specialized_with_concrete_callable() {
    let source = r#"
        open Microsoft.Quantum.Arrays;

        operation Main() : Int[] {
            let arr = [1, 2, 3];
            Mapped(x -> x + 1, arr)
        }
        "#;
    check(
        source,
        &expect![[r#"
            .lambda_2: input_ty=(Int,)
            Main: input_ty=Unit
            Mapped<Int, Int>{closure}: input_ty=(Int)[]"#]],
    );
    check_rewrite(
        source,
        &expect![[r#"
            BEFORE:
            operation Main() : Int[] {
                let arr : Int[] = [1, 2, 3];
                Mapped_Int__Int_(/ * closure item = 2 captures = [] * / _lambda_2, arr)
            }
            function _lambda_2(x : Int, ) : Int {
                x + 1
            }
            // entry
            Main()

            AFTER:
            operation Main() : Int[] {
                let arr : Int[] = [1, 2, 3];
                Mapped_Int__Int__closure_(arr)
            }
            function _lambda_2(x : Int, ) : Int {
                x + 1
            }
            function Mapped_Int__Int__closure_(array : Int[]) : Int[] {
                mutable mapped : Int[] = [];
                {
                    let _array_id_46766 : Int[] = array;
                    let _len_id_46770 : Int = Length(_array_id_46766);
                    mutable _index_id_46775 : Int = 0;
                    while _index_id_46775 < _len_id_46770 {
                        let element : Int = _array_id_46766[_index_id_46775];
                        mapped += [_lambda_2(element, )];
                        _index_id_46775 += 1;
                    }

                }

                mapped
            }
            // entry
            Main()
        "#]],
    );
}

#[test]
fn lambda_expression_sample_shape_has_no_defunctionalization_errors() {
    let source = r#"
        import Std.Arrays.*;

        operation Main() : Unit {
            let add = (x, y) -> x + y;
            let _ = add(2, 3);

            use control = Qubit();
            let cnotOnControl = q => CNOT(control, q);

            let intArray = [1, 2, 3, 4, 5];
            let _ = Fold(add, 0, intArray);
            let _ = Mapped(x -> x + 1, intArray);
        }
        "#;
    check_errors(source, &expect!["(no error)"]);
    check_rewrite(
        source,
        &expect![[r#"
            BEFORE:
            operation Main() : Unit {
                let add : ((Int, Int) -> Int) = / * closure item = 2 captures = [] * / _lambda_2;
                let _ : Int = add(2, 3);
                let control : Qubit = __quantum__rt__qubit_allocate();
                let cnotOnControl : (Qubit => Unit) = / * closure item = 3 captures = [control] * / _lambda_3;
                let intArray : Int[] = [1, 2, 3, 4, 5];
                let _ : Int = Fold_Int__Int_(add, 0, intArray);
                let _ : Int[] = Mapped_Int__Int_(/ * closure item = 4 captures = [] * / _lambda_4, intArray);
                __quantum__rt__qubit_release(control);
            }
            function _lambda_2((x : Int, y : Int), ) : Int {
                x + y
            }
            operation _lambda_3(control : Qubit, q : Qubit) : Unit {
                CNOT(control, q)
            }
            function _lambda_4(x : Int, ) : Int {
                x + 1
            }
            // entry
            Main()

            AFTER:
            operation Main() : Unit {
                let _ : Int = _lambda_2((2, 3), );
                let control : Qubit = __quantum__rt__qubit_allocate();
                let intArray : Int[] = [1, 2, 3, 4, 5];
                let _ : Int = Fold_Int__Int__closure_(0, intArray);
                let _ : Int[] = Mapped_Int__Int__closure_(intArray);
                __quantum__rt__qubit_release(control);
            }
            function _lambda_2((x : Int, y : Int), ) : Int {
                x + y
            }
            operation _lambda_3(control : Qubit, q : Qubit) : Unit {
                CNOT(control, q)
            }
            function _lambda_4(x : Int, ) : Int {
                x + 1
            }
            function Fold_Int__Int__closure_(state : Int, array : Int[]) : Int {
                mutable current : Int = state;
                {
                    let _array_id_46510 : Int[] = array;
                    let _len_id_46514 : Int = Length(_array_id_46510);
                    mutable _index_id_46519 : Int = 0;
                    while _index_id_46519 < _len_id_46514 {
                        let element : Int = _array_id_46510[_index_id_46519];
                        current = _lambda_2((current, element), );
                        _index_id_46519 += 1;
                    }

                }

                current
            }
            function Mapped_Int__Int__closure_(array : Int[]) : Int[] {
                mutable mapped : Int[] = [];
                {
                    let _array_id_46766 : Int[] = array;
                    let _len_id_46770 : Int = Length(_array_id_46766);
                    mutable _index_id_46775 : Int = 0;
                    while _index_id_46775 < _len_id_46770 {
                        let element : Int = _array_id_46766[_index_id_46775];
                        mapped += [_lambda_4(element, )];
                        _index_id_46775 += 1;
                    }

                }

                mapped
            }
            // entry
            Main()
        "#]],
    );
}

#[test]
fn partial_application_sample_shape_has_no_defunctionalization_errors() {
    let source = r#"
        import Std.Arrays.*;

        function Main() : Unit {
            let incrementByOne = Add(_, 1);
            let incrementByOneLambda = x -> Add(x, 1);

            let _ = incrementByOne(4);

            let sumAndAddOne = AddMany(_, _, _, 1);
            let sumAndAddOneLambda = (a, b, c) -> AddMany(a, b, c, 1);

            let intArray = [1, 2, 3, 4, 5];
            let _ = Mapped(Add(_, 1), intArray);
        }

        function Add(x : Int, y : Int) : Int {
            return x + y;
        }

        function AddMany(a : Int, b : Int, c : Int, d : Int) : Int {
            return a + b + c + d;
        }
        "#;
    check_errors(source, &expect!["(no error)"]);
    check_rewrite(
        source,
        &expect![[r#"
            BEFORE:
            function Main() : Unit {
                let incrementByOne : (Int -> Int) = {
                    let arg : Int = 1;
                    / * closure item = 4 captures = [arg] * / _lambda_4
                };
                let incrementByOneLambda : (Int -> Int) = / * closure item = 5 captures = [] * / _lambda_5;
                let _ : Int = incrementByOne(4);
                let sumAndAddOne : ((Int, Int, Int) -> Int) = {
                    let arg_1 : Int = 1;
                    / * closure item = 6 captures = [arg_1] * / _lambda_6
                };
                let sumAndAddOneLambda : ((Int, Int, Int) -> Int) = / * closure item = 7 captures = [] * / _lambda_7;
                let intArray : Int[] = [1, 2, 3, 4, 5];
                let _ : Int[] = Mapped_Int__Int_({
                    let arg_2 : Int = 1;
                    / * closure item = 8 captures = [arg_2] * / _lambda_8
                }, intArray);
            }
            function Add(x : Int, y : Int) : Int {
                return x + y;
            }
            function AddMany(a : Int, b : Int, c : Int, d : Int) : Int {
                return ((a + b) + c) + d;
            }
            function _lambda_4(arg : Int, hole : Int) : Int {
                Add(hole, arg)
            }
            function _lambda_5(x : Int, ) : Int {
                Add(x, 1)
            }
            function _lambda_6(arg : Int, (hole : Int, hole_1 : Int, hole_2 : Int)) : Int {
                AddMany(hole, hole_1, hole_2, arg)
            }
            function _lambda_7((a : Int, b : Int, c : Int), ) : Int {
                AddMany(a, b, c, 1)
            }
            function _lambda_8(arg : Int, hole : Int) : Int {
                Add(hole, arg)
            }
            // entry
            Main()

            AFTER:
            function Main() : Unit {
                let _ : Int = _lambda_4(1, 4);
                let intArray : Int[] = [1, 2, 3, 4, 5];
                let _ : Int[] = Mapped_Int__Int__closure_(intArray, 1);
            }
            function Add(x : Int, y : Int) : Int {
                return x + y;
            }
            function AddMany(a : Int, b : Int, c : Int, d : Int) : Int {
                return ((a + b) + c) + d;
            }
            function _lambda_4(arg : Int, hole : Int) : Int {
                Add(hole, arg)
            }
            function _lambda_5(x : Int, ) : Int {
                Add(x, 1)
            }
            function _lambda_6(arg : Int, (hole : Int, hole_1 : Int, hole_2 : Int)) : Int {
                AddMany(hole, hole_1, hole_2, arg)
            }
            function _lambda_7((a : Int, b : Int, c : Int), ) : Int {
                AddMany(a, b, c, 1)
            }
            function _lambda_8(arg : Int, hole : Int) : Int {
                Add(hole, arg)
            }
            function Mapped_Int__Int__closure_(array : Int[], __capture_0 : Int) : Int[] {
                mutable mapped : Int[] = [];
                {
                    let _array_id_46766 : Int[] = array;
                    let _len_id_46770 : Int = Length(_array_id_46766);
                    mutable _index_id_46775 : Int = 0;
                    while _index_id_46775 < _len_id_46770 {
                        let element : Int = _array_id_46766[_index_id_46775];
                        mapped += [_lambda_8(__capture_0, element)];
                        _index_id_46775 += 1;
                    }

                }

                mapped
            }
            // entry
            Main()
        "#]],
    );
}

#[test]
fn cross_package_callable_value_defunctionalized() {
    let lib_source = indoc! {"
        namespace TestLib {
            function ApplyFunc(f: Int -> Int, x: Int) : Int { f(x) }
            function Double(x: Int) : Int { x * 2 }
            export ApplyFunc, Double;
        }
    "};

    let user_source = indoc! {"
        import TestLib.*;
        @EntryPoint()
        operation Main() : Int {
            ApplyFunc(Double, 5)
        }
    "};

    let (_store, _pkg_id) = crate::test_utils::compile_and_run_pipeline_to_with_library(
        lib_source,
        user_source,
        crate::test_utils::PipelineStage::Defunc,
    );
}

#[test]
fn cross_package_callable_value_semantic_equivalence() {
    let lib_source = indoc! {"
        namespace TestLib {
            function ApplyFunc(f: Int -> Int, x: Int) : Int { f(x) }
            function Double(x: Int) : Int { x * 2 }
            export ApplyFunc, Double;
        }
    "};

    let user_source = indoc! {"
        import TestLib.*;
        @EntryPoint()
        operation Main() : Int {
            ApplyFunc(Double, 5)
        }
    "};

    crate::test_utils::check_semantic_equivalence_with_library(lib_source, user_source);
}

/// The same library HOF is called with the same global callable from two
/// packages: the user entry and a sibling library function. Defunctionalization
/// keys the specialization on the callee, not the caller package, so both call
/// sites can share a specialization. This test checks return-value equivalence
/// across that boundary, not the number or destination of specializations.
#[test]
fn cross_package_same_hof_same_global_from_two_packages_is_correct() {
    let lib_source = indoc! {"
        namespace TestLib {
            function Inc(x : Int) : Int { x + 1 }
            function ApplyFn(f : Int -> Int, x : Int) : Int { f(x) }
            function LibUsesInc(x : Int) : Int { ApplyFn(Inc, x) }
            export Inc, ApplyFn, LibUsesInc;
        }
    "};
    let user_source = indoc! {"
        import TestLib.*;
        @EntryPoint()
        operation Main() : Int {
            ApplyFn(Inc, 10) + LibUsesInc(20)
        }
    "};

    // Inc(10) + Inc(20) = 32, both before and after the transforms.
    crate::test_utils::check_semantic_equivalence_with_library(lib_source, user_source);
}

const SWEEP_LIB: &str = r#"
namespace TestLib {
    operation FA(q : Qubit) : Unit { X(q); }
    operation FB(q : Qubit) : Unit { Y(q); }
    operation Run(f : Qubit => Unit, q : Qubit) : Unit { f(q); }
    export FA, FB, Run;
}
"#;

/// Renders the entry package after the full pipeline, tolerating diagnostics so
/// a declined shape can be inspected rather than aborting the test.
fn swept_cross_package_rendering(user_source: &str) -> String {
    let (store, package_id, _result) =
        crate::test_utils::compile_and_run_pipeline_to_with_library_and_errors(
            SWEEP_LIB,
            user_source,
            crate::PipelineStage::Full,
        );
    crate::pretty::write_package_qsharp_parseable(&store, package_id)
}

/// Asserts both candidates appear after the guard and in selection order, which
/// a swapped candidate-to-guard mapping would violate.
fn assert_guarded_in_order(rendered: &str, guard: &str, first: &str, second: &str) {
    let g = rendered
        .find(guard)
        .unwrap_or_else(|| panic!("missing guard `{guard}` in:\n{rendered}"));
    let f = rendered
        .find(first)
        .unwrap_or_else(|| panic!("missing candidate `{first}` in:\n{rendered}"));
    let s = rendered
        .find(second)
        .unwrap_or_else(|| panic!("missing candidate `{second}` in:\n{rendered}"));
    assert!(
        g < f && f < s,
        "expected `{guard}` then `{first}` then `{second}` in:\n{rendered}"
    );
}

/// Candidates defined in a foreign package and chosen by a measurement-dependent
/// condition must dispatch to both, in selection order.
#[test]
fn cross_package_conditional_selection_dispatches_both_candidates() {
    let rendered = swept_cross_package_rendering(
        r#"
import TestLib.*;
@EntryPoint()
operation Main() : Unit {
    use q = Qubit();
    let pick = MResetZ(q) == One;
    let f = pick ? FA | FB;
    f(q);
}
"#,
    );
    assert_guarded_in_order(&rendered, "if pick", "FA(q)", "FB(q)");
}

/// The same foreign candidates routed through a foreign higher-order operation
/// must reach per-candidate specializations rather than collapsing to one.
#[test]
fn cross_package_hof_dispatches_both_specializations() {
    let rendered = swept_cross_package_rendering(
        r#"
import TestLib.*;
@EntryPoint()
operation Main() : Unit {
    use q = Qubit();
    let pick = MResetZ(q) == One;
    Run(pick ? FA | FB, q);
}
"#,
    );
    assert_guarded_in_order(&rendered, "if pick", "Run_Empty__FA_", "Run_Empty__FB_");
}

/// Foreign candidates selected by a dynamic array index must be dispatched under
/// an index guard that reaches every candidate; emitting one unconditionally
/// would drop the other.
#[test]
fn cross_package_indexed_selection_guards_every_candidate() {
    let rendered = swept_cross_package_rendering(
        r#"
import TestLib.*;
@EntryPoint()
operation Main() : Unit {
    use q = Qubit();
    let ops = [FA, FB];
    let idx = MResetZ(q) == One ? 0 | 1;
    ops[idx](q);
}
"#,
    );
    assert_guarded_in_order(&rendered, "idx == 0", "FA(q)", "FB(q)");
}

/// Semantic anchor for the cross-package sweep.
///
/// Emitted-code assertions are necessary but not sufficient here, so one shape
/// is also checked for behavioral equivalence. The oracle compares returned
/// values, so the fixture returns a `Result` that differs by which candidate
/// ran: only `Applied` flips the target, so dispatching the wrong candidate
/// changes the returned value rather than going unnoticed.
///
/// The measured qubit starts in |0>, so `pick` is deterministically `false` and
/// both qubits are released in |0>.
#[test]
fn cross_package_conditional_selection_preserves_semantics() {
    let lib_source = r#"
namespace TestLib {
    operation Applied(q : Qubit) : Unit { X(q); }
    operation Skipped(q : Qubit) : Unit { }
    export Applied, Skipped;
}
"#;
    let user_source = r#"
import TestLib.*;
@EntryPoint()
operation Main() : Result {
    use q = Qubit();
    use target = Qubit();
    let pick = MResetZ(q) == One;
    let f = pick ? Applied | Skipped;
    f(target);
    return MResetZ(target);
}
"#;
    crate::test_utils::check_semantic_equivalence_with_library(lib_source, user_source);
}

fn eval_entry_with_output(
    store: &fir::PackageStore,
    package_id: PackageId,
) -> (Result<qsc_eval::val::Value, String>, String) {
    let mut output = Vec::new();
    let result = qsc_eval::eval(
        package_id,
        Some(qsc_eval::backend::Seed::new(42)),
        store.get(package_id).entry_exec_graph.clone(),
        fir::ExecGraphConfig::NoDebug,
        store,
        &mut qsc_eval::Env::default(),
        &mut qsc_eval::backend::TracingBackend::no_tracer(&mut qsc_eval::backend::SparseSim::new()),
        &mut qsc_eval::output::GenericReceiver::new(&mut output),
    )
    .map_err(|(error, _)| format!("{error:?}"));
    (
        result,
        String::from_utf8(output).expect("valid receiver output"),
    )
}

/// Library-owned captures must not reorder or replay caller-side field effects.
/// A failing final field preserves the emitted prefix and never invokes the closure.
#[test]
fn library_deep_capture_preserves_field_output_order_snapshot_and_failure_prefix() {
    use crate::PipelineStage;
    use crate::test_utils::{
        compile_and_run_pipeline_to_with_library, compile_to_fir_with_library,
    };

    let library = indoc! {r#"
        namespace TestLib {
            newtype Inner = (Bias : Int, Action : Int -> Int);
            function Shift(offset : Int) : Int -> Int { value -> offset + value }
            function Evaluate(payload : (Int, (Int, Inner)), value : Int) : Int {
                let (scale, (offset, inner)) = payload;
                let action = inner::Action;
                scale * action(value) + offset + inner::Bias
            }
            function Make(payload : (Int, (Int, Inner))) : Int -> Int {
                value -> Evaluate(payload, value)
            }
            export Inner, Shift, Make;
        }
    "#};
    for (last_value, output) in [
        ("5", "field 2\nfield 3\nfield 5\n"),
        ("-5", "field 2\nfield 3\nfield -5\n"),
    ] {
        let user = indoc::formatdoc! {r#"
            import TestLib.*;
            operation Mark(value : Int) : Int {{
                Message($"field {{value}}");
                if value < 0 {{ fail "field producer failed"; }}
                value
            }}
            function Forward(action : Int -> Int) : Int -> Int {{ action }}
            @EntryPoint()
            operation Main() : Int {{
                mutable seed = 7;
                let action = Make((Mark(2), (Mark(3), Inner(Mark({last_value}), Shift(seed)))));
                set seed = 100;
                Forward(action)(1)
            }}
        "#};
        let (original, package_id) = compile_to_fir_with_library(library, &user);
        let library_id =
            crate::test_utils::find_library_callable(&original, package_id, "Make").package;
        assert!(original.get(library_id).exprs.values().any(|expr| {
            matches!(&expr.kind, fir::ExprKind::Closure(captures, _) if !captures.is_empty())
        }));
        assert_no_dangling_cross_package_closures(&original);
        let expected = eval_entry_with_output(&original, package_id);
        assert_eq!(expected.1, output);
        if last_value == "5" {
            assert_eq!(expected.0, Ok(qsc_eval::val::Value::Int(24)));
        } else {
            assert!(
                expected
                    .0
                    .as_ref()
                    .expect_err("producer must fail")
                    .contains("field producer failed")
            );
        }
        let (normalized, normalized_id) =
            compile_and_run_pipeline_to_with_library(library, &user, PipelineStage::Defunc);
        assert_no_dangling_cross_package_closures(&normalized);
        assert!(!normalized.get(normalized_id).pats.values().any(|pat| {
            matches!(&pat.kind, fir::PatKind::Bind(ident) if ident.name.as_ref() == "capture_leaf")
        }), "the entry package must not acquire bindings for the library-owned capture");
        assert!(
            normalized.get(library_id).exprs.values().any(|expr| {
                matches!(&expr.kind, fir::ExprKind::Closure(captures, target)
                if !captures.is_empty() && original.get(library_id).items.contains_key(*target))
            }),
            "the original library closure and its owner must remain available"
        );
        let (full, full_id) =
            compile_and_run_pipeline_to_with_library(library, &user, PipelineStage::Full);
        let actual = eval_entry_with_output(&full, full_id);
        assert_eq!(actual.1, output);
        assert_eq!(actual, expected);
    }
}

/// A foreign UDT remains nominal and opaque. A callable sibling may expand the
/// surrounding tuple, but must preserve the original payload's owner and value.
#[test]
fn foreign_udt_capture_preserves_owner_and_snapshot_beside_normalized_arrow() {
    use crate::PipelineStage;
    use crate::test_utils::{
        compile_and_run_pipeline_to_with_library, compile_to_fir_with_library,
    };
    use qsc_fir::ty::Ty;

    let library = indoc! {r#"
        namespace TestLib {
            newtype Payload = (Bias : Int, Offset : Int);
            export Payload;
        }
    "#};
    for replace_payload in [false, true] {
        let replacement = if replace_payload {
            "set payload = Payload(50, seed);"
        } else {
            ""
        };
        for (mixed, binding, answer) in [
            (
                false,
                "let environment = payload; let saved = value -> Evaluate(environment, value);",
                11,
            ),
            (
                true,
                "let environment = (payload, Add17); let saved = value -> { let (opaque, action) = environment; Evaluate(opaque, value) + action(value) };",
                29,
            ),
        ] {
            let user = indoc::formatdoc! {r#"
            import TestLib.*;
            function Add17(value : Int) : Int {{ 17 + value }}
            function Evaluate(payload : Payload, value : Int) : Int {{
                payload::Bias + payload::Offset + value
            }}
            @EntryPoint()
            operation Main() : Int {{
                mutable seed = 7;
                mutable payload = Payload(3, seed);
                {binding}
                set seed = 100;
                {replacement}
                saved(1)
            }}
        "#};
            let (original, package_id) = compile_to_fir_with_library(library, &user);
            let foreign_item = (&original)
                .into_iter()
                .find_map(|(owner, package)| {
                    package.items.iter().find_map(|(item_id, item)| {
                matches!(&item.kind, ItemKind::Ty(ident, _) if ident.name.as_ref() == "Payload")
                    .then_some(ItemId { package: owner, item: item_id })
            })
                })
                .expect("foreign type exists");
            assert_ne!(foreign_item.package, package_id);
            assert!(original.get(package_id).exprs.values().any(|expr| {
                matches!(&expr.kind, fir::ExprKind::Closure(captures, _) if captures.len() == 1)
            }));
            let expected = eval_entry_with_output(&original, package_id);
            assert_eq!(
                expected,
                (Ok(qsc_eval::val::Value::Int(answer)), String::new())
            );
            let (normalized, normalized_id) =
                compile_and_run_pipeline_to_with_library(library, &user, PipelineStage::Defunc);
            let leaves: Vec<_> = normalized.get(normalized_id).pats.values().filter(|pat| {
            matches!(&pat.kind, fir::PatKind::Bind(ident) if ident.name.as_ref() == "capture_leaf")
        }).collect();
            assert_eq!(!leaves.is_empty(), mixed);
            if mixed {
                assert!(
                    leaves
                        .iter()
                        .any(|pat| pat.ty == Ty::Udt(fir::Res::Item(foreign_item)))
                );
                assert!(leaves.iter().any(|pat| matches!(&pat.ty, Ty::Arrow(_))));
            }
            assert!(matches!(
                &normalized
                    .get(foreign_item.package)
                    .items
                    .get(foreign_item.item)
                    .expect("foreign owner retained")
                    .kind,
                ItemKind::Ty(_, _)
            ));
            assert_no_dangling_cross_package_closures(&normalized);
            let (full, full_id) =
                compile_and_run_pipeline_to_with_library(library, &user, PipelineStage::Full);
            assert_eq!(eval_entry_with_output(&full, full_id), expected);
        }
    }
}

#[test]
fn cross_package_conditional_specializations_preserve_abis() {
    for reverse_declarations in [false, true] {
        for foreign_first in [false, true] {
            for captured in [false, true] {
                let body = if captured {
                    "let offset = 2; let invoke = y -> f(y) + offset; invoke(x)"
                } else {
                    "f(x)"
                };
                let mut declarations = [
                    "function Inc(x : Int) : Int { x + 1 }".to_string(),
                    "function Twice(x : Int) : Int { 2 * x }".to_string(),
                    format!("function Apply(f : Int -> Int, x : Int) : Int {{ {body} }}"),
                    "function Choose(flag : Bool, x : Int) : Int {
                        Apply(if flag { Inc } else { Twice }, x)
                    }"
                    .to_string(),
                ];
                if reverse_declarations {
                    declarations.reverse();
                }
                let library = format!(
                    "namespace Lib {{ {} export Inc, Twice, Apply, Choose; }}",
                    declarations.join("\n"),
                );
                let calls = if foreign_first {
                    "Lib.Choose(false, 3) + Pick(true)"
                } else {
                    "Pick(true) + Lib.Choose(false, 3)"
                };
                let pick = "function Pick(flag : Bool) : Int {
                    Lib.Apply(if flag { Lib.Inc } else { Lib.Twice }, 3)
                }";
                let main = format!("@EntryPoint() operation Main() : Int {{ {calls} }}");
                let source = if reverse_declarations {
                    format!("{main}\n{pick}")
                } else {
                    format!("{pick}\n{main}")
                };
                let expected = if captured { 14 } else { 10 };
                assert_eq!(
                    crate::test_utils::eval_qsharp_original_with_library(&library, &source),
                    Ok(qsc_eval::val::Value::Int(expected)),
                );
                crate::test_utils::check_semantic_equivalence_with_library(&library, &source);
                let (store, package_id) =
                    crate::test_utils::compile_and_run_pipeline_to_with_library(
                        &library,
                        &source,
                        crate::PipelineStage::Defunc,
                    );
                assert_cross_package_specialization_abis(&store, package_id, "Apply", 2);
            }
        }
    }
}

#[test]
fn cross_package_combined_specializations_preserve_abis() {
    for reverse_declarations in [false, true] {
        for foreign_first in [false, true] {
            let mut declarations = [
                "function Inc(x : Int) : Int { x + 1 }",
                "function Twice(x : Int) : Int { 2 * x }",
                "function ApplyBoth(f : Int -> Int, g : Int -> Int, x : Int) : Int {
                    f(x) + g(x)
                }",
                "function Choose(x : Int) : Int { ApplyBoth(Inc, Twice, x) }",
            ];
            if reverse_declarations {
                declarations.reverse();
            }
            let library = format!(
                "namespace Lib {{ {} export Inc, Twice, ApplyBoth, Choose; }}",
                declarations.join("\n"),
            );
            let calls = if foreign_first {
                "Lib.Choose(3) + Lib.ApplyBoth(Lib.Inc, Lib.Twice, 3)"
            } else {
                "Lib.ApplyBoth(Lib.Inc, Lib.Twice, 3) + Lib.Choose(3)"
            };
            let source = format!("@EntryPoint() operation Main() : Int {{ {calls} }}");
            assert_eq!(
                crate::test_utils::eval_qsharp_original_with_library(&library, &source),
                Ok(qsc_eval::val::Value::Int(20)),
            );
            crate::test_utils::check_semantic_equivalence_with_library(&library, &source);
            let (store, package_id) = crate::test_utils::compile_and_run_pipeline_to_with_library(
                &library,
                &source,
                crate::PipelineStage::Defunc,
            );
            assert_cross_package_specialization_abis(&store, package_id, "ApplyBoth", 1);
        }
    }
}

#[test]
fn cross_package_dispatch_preserves_output_and_gate_order() {
    let library = r#"
        namespace Lib {
            operation A(q : Qubit) : Unit { X(q); }
            operation B(q : Qubit) : Unit { H(q); }
            operation Apply(f : Qubit => Unit, q : Qubit) : Unit { f(q); }
            operation Choose(flag : Bool, q : Qubit) : Unit {
                Message("foreign");
                Apply(if flag { A } else { B }, q);
            }
            export A, B, Apply, Choose;
        }
    "#;
    for calls in [
        "Pick(true, q); Lib.Choose(false, q);",
        "Lib.Choose(false, q); Pick(true, q);",
    ] {
        let source = formatdoc! {r#"
            operation Pick(flag : Bool, q : Qubit) : Unit {{
                Message("local");
                Lib.Apply(if flag {{ Lib.A }} else {{ Lib.B }}, q);
            }}
            @EntryPoint() operation Main() : Int {{
                use q = Qubit();
                {calls}
                Reset(q);
                0
            }}
        "#};
        assert_eq!(
            crate::test_utils::eval_qsharp_original_with_library(library, &source),
            Ok(qsc_eval::val::Value::Int(0)),
        );
        crate::test_utils::check_semantic_equivalence_with_library(library, &source);
        let (store, package_id) = crate::test_utils::compile_and_run_pipeline_to_with_library(
            library,
            &source,
            crate::PipelineStage::Defunc,
        );
        assert_cross_package_specialization_abis(&store, package_id, "Apply", 2);
    }
}

#[test]
fn cross_package_layout_preserves_nominal_data() {
    let library = r#"
        namespace Lib {
            struct Data { N : Int, Tail : Int }
            function Inc(x : Int) : Int { x + 1 }
            function Twice(x : Int) : Int { 2 * x }
            function Read(pair : (Int -> Int, Data)) : Int {
                let (f, data) = pair;
                f(data.N) + data.Tail
            }
            export Data, Inc, Twice, Read;
        }
    "#;
    for stored in [false, true] {
        let argument = "(selected, new Lib.Data { N = 3, Tail = 10 })";
        let invocation = if stored {
            format!("let held = {argument}; Lib.Read(held)")
        } else {
            format!("Lib.Read({argument})")
        };
        let source = formatdoc! {r#"
            struct Different {{ F : Int -> Int }}
            function Pick(flag : Bool) : Int {{
                let selected = if flag {{ Lib.Inc }} else {{ Lib.Twice }};
                {invocation}
            }}
            @EntryPoint() operation Main() : Int {{ Pick(true) + Pick(false) }}
        "#};
        assert_eq!(
            crate::test_utils::eval_qsharp_original_with_library(library, &source),
            Ok(qsc_eval::val::Value::Int(30)),
        );
        crate::test_utils::check_semantic_equivalence_with_library(library, &source);
    }
}

#[test]
fn foreign_capture_normalization_preserves_output_order() {
    for (body, expected) in [
        ("let f=Add(Log(17),_); Message(\"ready\"); f(1)", 18),
        ("Read(new Payload {N=Log(4),F=Add(Log(2),_)})", 403),
        (
            "let f={let g=Add(Log(17),_);x->g(x)}; Message(\"ready\"); f(1)",
            18,
        ),
    ] {
        let library = formatdoc! {r#"
            namespace Lib {{
                struct Payload {{N : Int, F : Int -> Int}}
                function Log(n : Int) : Int {{Message($"value:{{n}}");n}}
                function Add(n : Int, x : Int) : Int {{n+x}}
                function Read(p : Payload) : Int {{100*p.N+p.F(1)}}
                function Run() : Int {{{body}}}
                export Run;
            }}
        "#};
        let source = "@EntryPoint() operation Main() : Int {Lib.Run()}";
        assert_eq!(
            crate::test_utils::eval_qsharp_original_with_library(&library, source),
            Ok(qsc_eval::val::Value::Int(expected)),
        );
        crate::test_utils::check_semantic_equivalence_with_library(&library, source);
    }
}

#[test]
fn foreign_capture_normalization_preserves_quantum_order() {
    let library = r#"
        namespace Lib {
            operation Angle(q : Qubit) : Double {X(q);0.0}
            operation Run() : Int {
                use q=Qubit();
                let f=Rx(Angle(q),_);
                H(q);
                f(q);
                Reset(q);
                0
            }
            export Run;
        }
    "#;
    crate::test_utils::check_semantic_equivalence_with_library(
        library,
        "@EntryPoint() operation Main() : Int {Lib.Run()}",
    );
}

fn assert_cross_package_specialization_abis(
    store: &fir::PackageStore,
    entry_package: PackageId,
    name: &str,
    minimum_targets: usize,
) {
    let mut callers: FxHashMap<fir::StoreItemId, FxHashSet<PackageId>> = FxHashMap::default();
    for owner in crate::reachability::collect_reachable_from_entry(store, entry_package) {
        let package = store.get(owner.package);
        let fir::ItemKind::Callable(decl) = &package.get_item(owner.item).kind else {
            continue;
        };
        crate::walk_utils::for_each_expr_in_callable_impl(
            package,
            &decl.implementation,
            &mut |_, expr| {
                let fir::ExprKind::Call(callee, args) = expr.kind else {
                    return;
                };
                let fir::ExprKind::Var(fir::Res::Item(target), _) = package.get_expr(callee).kind
                else {
                    return;
                };
                let target_package = store.get(target.package);
                let fir::ItemKind::Callable(target_decl) =
                    &target_package.get_item(target.item).kind
                else {
                    return;
                };
                if !target_decl.name.name.starts_with(name) || !target_decl.name.name.contains('{')
                {
                    return;
                }
                let expected = &target_package.get_pat(target_decl.input).ty;
                let qsc_fir::ty::Ty::Arrow(arrow) = &package.get_expr(callee).ty else {
                    panic!("specialized callee must be arrow-typed");
                };
                assert_eq!(arrow.input.as_ref(), expected);
                assert_eq!(&package.get_expr(args).ty, expected);
                callers
                    .entry((target.package, target.item).into())
                    .or_default()
                    .insert(owner.package);
            },
        );
    }
    assert!(
        callers.len() >= minimum_targets,
        "expected every specialized alternative"
    );
    let caller_packages: FxHashSet<_> = callers.values().flatten().copied().collect();
    assert_eq!(
        caller_packages.len(),
        2,
        "both packages must invoke ABI-checked specializations"
    );
}
