// Copyright (c) Microsoft Corporation.
// Licensed under the MIT License.

use super::*;
use crate::invariants::test_utils::find_package_with_callable;
use crate::invariants::test_utils::{
    clear_external_body_exec_graph, clear_external_copy_update_field_range,
    compile_external_copy_update_to_exec_graph_rebuild, convert_last_body_expr_to_semi,
    inject_arrow_param, inject_binding_type_mismatch, inject_call_argument_shape_mismatch,
    inject_callable_input_tuple_pattern_arity_mismatch, inject_callable_output_type,
    inject_closure_expr, inject_cross_spec_local_reference, inject_dangling_stmt_expr_id,
    inject_dangling_stmt_id, inject_functor_param_arrow, inject_initializer_self_reference,
    inject_local_tuple_pattern_arity_mismatch, inject_nested_non_tuple_field_path_target,
    inject_nested_tuple_bound_arrow_local, inject_nested_tuple_eq_in_if_branch,
    inject_non_copy_struct, inject_non_tuple_field_path_target,
    inject_non_unit_assignment_expression_type, inject_stale_local_var,
    inject_tuple_arity_mismatch, inject_ty_param, inject_udt_callable_output, inject_udt_expr_type,
    inject_udt_expr_type_in_callable,
};
use crate::test_utils::{
    PipelineStage, assert_panics_with, compile_and_run_pipeline_to,
    compile_and_run_pipeline_to_with_library, find_callable_body_block,
};

use qsc_fir::fir::{CallableKind, ExprKind, LocalVarId};
use qsc_fir::ty::{Arrow, FunctorSetValue, Prim};

#[test]
fn assignment_compatibility_allows_functor_weakening_but_rejects_type_and_capability_mismatches() {
    use crate::fir_builder::types_assignable;
    use qsc_fir::fir::{CallableKind, ItemId, LocalItemId, PackageId, Res};
    use qsc_fir::ty::{FunctorSet, Ty};
    let arrow = |input, output, functors| {
        Ty::Arrow(Box::new(Arrow {
            kind: CallableKind::Operation,
            input: Box::new(input),
            output: Box::new(output),
            functors: FunctorSet::Value(functors),
        }))
    };
    let strong = arrow(Ty::Prim(Prim::Qubit), Ty::UNIT, FunctorSetValue::CtlAdj);
    let weak = arrow(Ty::Prim(Prim::Qubit), Ty::UNIT, FunctorSetValue::Empty);
    assert!(types_assignable(&strong, &weak));
    assert!(!types_assignable(&weak, &strong));
    assert!(types_assignable(
        &Ty::Array(Box::new(strong.clone())),
        &Ty::Array(Box::new(weak.clone()))
    ));
    assert!(!types_assignable(&Ty::Tuple(vec![strong.clone()]), &weak));
    assert!(!types_assignable(
        &strong,
        &arrow(Ty::Prim(Prim::Int), Ty::UNIT, FunctorSetValue::Empty)
    ));
    assert!(!types_assignable(
        &strong,
        &arrow(
            Ty::Prim(Prim::Qubit),
            Ty::Prim(Prim::Int),
            FunctorSetValue::Empty
        )
    ));
    let mut function = weak.clone();
    if let Ty::Arrow(arrow) = &mut function {
        arrow.kind = CallableKind::Function;
    }
    assert!(!types_assignable(&strong, &function));
    let nominal = |id| {
        Ty::Udt(Res::Item(ItemId {
            package: PackageId::CORE,
            item: LocalItemId::from(id),
        }))
    };
    assert!(!types_assignable(&nominal(20usize), &nominal(21usize)));
    // A consumer accepting any operation may stand in for one that only needs
    // adjointable operations, but not the reverse.
    let consume_weak = arrow(weak.clone(), Ty::UNIT, FunctorSetValue::Empty);
    let consume_strong = arrow(strong.clone(), Ty::UNIT, FunctorSetValue::Empty);
    assert!(types_assignable(&consume_weak, &consume_strong));
    assert!(!types_assignable(&consume_strong, &consume_weak));
}

#[test]
fn post_udt_erasure_rejects_restored_source_constructor_call() {
    let source = r#"
        newtype Data = (Value : Int);
        @EntryPoint() function Main() : Int { Data(23)::Value }
    "#;
    let (mut store, package_id) = compile_and_run_pipeline_to(source, PipelineStage::Defunc);
    let package = store.get(package_id);
    let (id, constructor) = package
        .exprs
        .iter()
        .find_map(|(id, expr)| {
            let ExprKind::Call(callee, _) = expr.kind else {
                return None;
            };
            let ExprKind::Var(Res::Item(item), _) = package.get_expr(callee).kind else {
                return None;
            };
            matches!(
                store.get(item.package).get_item(item.item).kind,
                ItemKind::Ty(..)
            )
            .then(|| (id, expr.kind.clone()))
        })
        .expect("Q# input contains a scalar constructor call");
    // Restore the call at its live projection; the original call node can become orphaned.
    let projection = package
        .exprs
        .iter()
        .find_map(|(field_id, expr)| {
            matches!(expr.kind, ExprKind::Field(record, _) if record == id).then_some(field_id)
        })
        .expect("source projects the constructor result");
    let mut assigners = crate::package_assigners::PackageAssigners::new(&store, package_id);
    crate::udt_erase::erase_udts(&mut store, package_id, &mut assigners);
    check(&store, package_id, InvariantLevel::PostUdtErase);
    store
        .get_mut(package_id)
        .exprs
        .get_mut(projection)
        .expect("source expression remains")
        .kind = constructor;
    assert_panics_with("calls a UDT constructor", || {
        check(&store, package_id, InvariantLevel::PostUdtErase);
    });
}

#[test]
fn post_udt_erasure_rejects_restored_constructor_values() {
    let source = r#"
        newtype Data = (Value : Int);
        @EntryPoint() operation Main() : Int {
            mutable choice = 0;
            let factories = [Data, Data];
            let data = factories[choice]({ choice = 1; 23 });
            data::Value
        }
    "#;
    let (mut store, package_id) = compile_and_run_pipeline_to(source, PipelineStage::Defunc);
    let (id, reference) = store
        .get(package_id)
        .exprs
        .iter()
        .find_map(|(id, expr)| {
            let ExprKind::Var(Res::Item(item), _) = expr.kind else {
                return None;
            };
            matches!(
                store.get(item.package).get_item(item.item).kind,
                ItemKind::Ty(..)
            )
            .then(|| (id, expr.kind.clone()))
        })
        .expect("Q# input contains a constructor value");
    let mut assigners = crate::package_assigners::PackageAssigners::new(&store, package_id);
    crate::udt_erase::erase_udts(&mut store, package_id, &mut assigners);
    check(&store, package_id, InvariantLevel::PostUdtErase);
    store
        .get_mut(package_id)
        .exprs
        .get_mut(id)
        .expect("reference remains")
        .kind = reference;
    assert_panics_with("references a UDT constructor", || {
        check(&store, package_id, InvariantLevel::PostUdtErase);
    });
}

/// Simple Q# source with a local variable binding.
const SIMPLE_LOCAL_VAR: &str = r#"
    namespace Test {
        @EntryPoint()
        function Main() : Int {
            let x = 42;
            x
        }
    }
"#;

const SIMPLE_ASSIGNMENT: &str = r#"
    namespace Test {
        @EntryPoint()
        function Main() : Int {
            mutable x = 1;
            x = 2;
            x
        }
    }
"#;

/// Q# with a struct field access to ensure `Field::Path` survives the full pipeline.
const STRUCT_FIELD_ACCESS: &str = r#"
    namespace Test {
        struct Pair { Fst: Int, Snd: Double }
        @EntryPoint()
        function Main() : (Int, Double) {
            let p = new Pair { Fst = 1, Snd = 2.0 };
            (p.Fst, p.Snd)
        }
    }
"#;

const STRUCT_FIELD_ACCESS_INSIDE_IF: &str = r#"
    namespace Test {
        @EntryPoint()
        function Main() : (Int, Double) {
            if true {
                (1, 2.0)
            } else {
                (0, 0.0)
            }
        }
    }
"#;

const PROMOTED_CALLABLE_INPUT: &str = r#"
    namespace Test {
        struct Pair { Fst: Int, Snd: Int }

        function Foo(p : Pair) : Int {
            p.Fst + p.Snd
        }

        @EntryPoint()
        function Main() : Int {
            Foo(new Pair { Fst = 1, Snd = 2 })
        }
    }
"#;

const PROMOTED_CALLABLE_VARIABLE_ARG: &str = r#"
    namespace Test {
        struct Pair { Fst: Int, Snd: Int }

        function Foo(p : Pair) : Int {
            p.Fst + p.Snd
        }

        @EntryPoint()
        function Main() : Int {
            let pair = new Pair { Fst = 1, Snd = 2 };
            Foo(pair)
        }
    }
"#;

const FUNCTOR_PROMOTED_CALLABLE_VARIABLE_ARG: &str = r#"
    namespace Test {
        struct Pair { Fst: Int, Snd: Int }

        operation Foo(p : Pair) : Unit is Ctl {
            body ... {
                let _ = p.Fst + p.Snd;
            }
            controlled (cs, ...) {
                let _ = p.Fst + p.Snd;
            }
        }

        @EntryPoint()
        operation Main() : Unit {
            use q = Qubit();
            let pair = new Pair { Fst = 1, Snd = 2 };
            Controlled Foo([q], pair);
        }
    }
"#;

const NESTED_TUPLE_LITERAL_INSIDE_IF: &str = r#"
    namespace Test {
        @EntryPoint()
        function Main() : ((Int, Int), (Int, Int)) {
            if true {
                ((1, 2), (3, 4))
            } else {
                ((5, 6), (7, 8))
            }
        }
    }
"#;

#[test]
fn invariant_passes_with_valid_local_var() {
    let (store, pkg_id) = compile_and_run_pipeline_to(SIMPLE_LOCAL_VAR, PipelineStage::Mono);
    check(&store, pkg_id, InvariantLevel::PostMono);
}

#[test]
fn post_udt_erase_passes_when_no_udt_types() {
    let (store, pkg_id) = compile_and_run_pipeline_to(SIMPLE_LOCAL_VAR, PipelineStage::UdtErase);
    check(&store, pkg_id, InvariantLevel::PostUdtErase);
}

#[test]
fn post_udt_erase_allows_copy_update_struct() {
    let source = r#"
        namespace Test {
            struct Pair { Fst: Int, Snd: Int }
            @EntryPoint()
            function Main() : Int {
                let p = new Pair { Fst = 1, Snd = 2 };
                let q = new Pair { ...p, Fst = 10 };
                q.Fst
            }
        }
    "#;
    let (store, pkg_id) = compile_and_run_pipeline_to(source, PipelineStage::UdtErase);
    check(&store, pkg_id, InvariantLevel::PostUdtErase);
}

#[test]
fn integration_post_udt_erase_invariant_passes() {
    let source = r#"
        namespace Test {
            struct Pair { Fst: Int, Snd: Double }
            @EntryPoint()
            function Main() : (Int, Double) {
                let p = new Pair { Fst = 1, Snd = 2.0 };
                (p.Fst, p.Snd)
            }
        }
    "#;
    let (store, pkg_id) = compile_and_run_pipeline_to(source, PipelineStage::UdtErase);
    check(&store, pkg_id, InvariantLevel::PostUdtErase);
}

#[test]
fn invariant_post_all_passes_after_full_pipeline() {
    let source = r#"
        namespace Test {
            struct Pair { Fst: Int, Snd: Double }
            operation ApplyOp(op : Qubit => Unit, q : Qubit) : Unit { op(q); }
            @EntryPoint()
            operation Main() : Unit {
                let p = new Pair { Fst = 1, Snd = 2.0 };
                use q = Qubit();
                ApplyOp(H, q);
            }
        }
    "#;
    let (store, pkg_id) = compile_and_run_pipeline_to(source, PipelineStage::Full);
    check(&store, pkg_id, InvariantLevel::PostAll);
}

#[test]
fn divergent_fail_body_of_non_unit_callable_passes_block_tail() {
    // A function whose entire body is `fail` declares a non-Unit return type
    // but its trailing expression is divergent (never yields a value). Typeck
    // leaves the `fail` tail with a defaulted Unit type, so block.ty (Int) and
    // the tail type (Unit) differ; the block-tail invariant must tolerate this.
    let source = r#"
        namespace Test {
            function NotImplemented() : Int { fail "todo" }
            @EntryPoint()
            operation Main() : Unit {
                let _ = NotImplemented();
            }
        }
    "#;
    let (store, pkg_id) = compile_and_run_pipeline_to(source, PipelineStage::Full);
    check(&store, pkg_id, InvariantLevel::PostAll);
}

#[test]
fn divergent_nested_if_fail_tail_passes_block_tail() {
    // Both branches of the trailing `if` diverge, so the `if` (typed Unit)
    // never yields a value even though the enclosing block is Int. The
    // block-tail invariant must tolerate this nested divergence.
    let source = r#"
        namespace Test {
            operation Choose(cond : Bool) : Int {
                if cond { fail "a" } else { fail "b" }
            }
            @EntryPoint()
            operation Main() : Unit {
                let _ = Choose(true);
            }
        }
    "#;
    let (store, pkg_id) = compile_and_run_pipeline_to(source, PipelineStage::Full);
    check(&store, pkg_id, InvariantLevel::PostAll);
}

#[test]
fn divergent_while_true_fail_body_passes_block_tail() {
    let source = r#"
        namespace Test {
            @EntryPoint(Adaptive)
            operation Main() : Int {
                while true {
                    fail "hello"
                }
                0
            }
        }
    "#;
    let (store, pkg_id) = compile_and_run_pipeline_to(source, PipelineStage::Full);
    check(&store, pkg_id, InvariantLevel::PostAll);
}

#[test]
fn divergent_repeat_fail_body_passes_block_tail() {
    // Compatibility coverage: the Int tail remains well-typed even though the
    // lowered repeat body fails before reaching it.
    let source = r#"
        namespace Test {
            @EntryPoint(Adaptive)
            operation Main() : Int {
                repeat {
                    fail "hello"
                } until 1 < 2
                0
            }
        }
    "#;
    let (store, pkg_id) = compile_and_run_pipeline_to(source, PipelineStage::Full);
    check(&store, pkg_id, InvariantLevel::PostAll);
}

#[test]
fn non_entered_while_body_does_not_exempt_mismatched_block_tail() {
    let source = r#"
        namespace Test {
            @EntryPoint()
            operation Main() : Int {
                while false {
                    fail "unreachable"
                }
                0
            }
        }
    "#;
    let (mut store, pkg_id) = compile_and_run_pipeline_to(source, PipelineStage::Defunc);
    let body_id = find_callable_body_block(store.get(pkg_id), "Main");
    // Leave the Unit-typed while as the tail of an Int block. Its unreachable
    // fail body must not exempt the resulting type mismatch.
    let removed = store
        .get_mut(pkg_id)
        .blocks
        .get_mut(body_id)
        .expect("body block should exist")
        .stmts
        .pop();
    assert!(removed.is_some(), "body should have a value tail to remove");

    assert_panics_with("Non-Unit block-tail invariant violation", || {
        check(&store, pkg_id, InvariantLevel::PostDefunc);
    });
}

#[test]
fn nonunit_if_with_one_value_branch_passes_block_tail() {
    // Regression guard against over-broadening: a trailing `if` with one
    // value-producing branch (Int) is non-divergent and correctly typed Int,
    // so it must continue to pass the block-tail invariant.
    let source = r#"
        namespace Test {
            operation Pick(cond : Bool) : Int {
                if cond { 5 } else { fail "b" }
            }
            @EntryPoint()
            operation Main() : Unit {
                let _ = Pick(true);
            }
        }
    "#;
    let (store, pkg_id) = compile_and_run_pipeline_to(source, PipelineStage::Full);
    check(&store, pkg_id, InvariantLevel::PostAll);
}

#[test]
fn invariant_rejects_non_unit_assignment_expression() {
    let (mut store, pkg_id) =
        compile_and_run_pipeline_to(SIMPLE_ASSIGNMENT, PipelineStage::TupleDecompose);
    inject_non_unit_assignment_expression_type(&mut store, pkg_id, "Main");
    assert_panics_with("Assignment type invariant violation", || {
        check(&store, pkg_id, InvariantLevel::PostTupleDecompose);
    });
}

#[test]
fn reachable_exec_graph_checker_rejects_empty_mutated_external_spec_graph() {
    // After `exec_graph_rebuild` rebuilds every reachable spec across the
    // package closure, the `PostAll` walk validates each reachable spec's exec
    // graph in its owning package. An emptied library-callable body graph is
    // therefore caught even though the callable lives in a foreign package.
    let (mut store, pkg_id, external_callable) =
        compile_external_copy_update_to_exec_graph_rebuild();
    clear_external_body_exec_graph(&mut store, external_callable);

    assert_panics_with(
        "Exec graph for MakeUpdated/body (no_debug) is empty",
        || {
            check(&store, pkg_id, InvariantLevel::PostAll);
        },
    );
}

#[test]
fn reachable_exec_graph_checker_rejects_empty_mutated_external_expr_range() {
    let (mut store, pkg_id, external_callable) =
        compile_external_copy_update_to_exec_graph_rebuild();
    clear_external_copy_update_field_range(&mut store, external_callable);

    assert_panics_with("Exec graph range for MakeUpdated/body Expr", || {
        check(&store, pkg_id, InvariantLevel::PostAll);
    });
}

/// `ExprId`s are package-relative, so two different packages can
/// legitimately reuse the same `ExprId` value. With `check_expr_id_ownership`
/// keyed on `(PackageId, ExprId)`, walking a reachable set that spans packages
/// must not flag that shared value as a uniqueness violation.
#[test]
fn expr_id_ownership_keys_per_package_for_shared_expr_id_values() {
    let lib = r#"
        namespace TestLib {
            function LibHelper(x : Int) : Int {
                let a = x + 1;
                let b = a + 2;
                let c = b + 3;
                let d = c + 4;
                let e = d + 5;
                let f = e + 6;
                let g = f + 7;
                a + b + c + d + e + f + g
            }
            export LibHelper;
        }
    "#;
    let user = r#"
        import TestLib.*;
        @EntryPoint()
        function Main() : Int { LibHelper(41) }
    "#;
    let (mut store, pkg_id) = crate::test_utils::compile_to_fir_with_library(lib, user);
    let result =
        crate::run_pipeline_to_with_diagnostics(&mut store, pkg_id, PipelineStage::Defunc, &[]);
    assert!(
        result.errors.is_empty(),
        "pipeline to Defunc should succeed"
    );

    let reachable = crate::reachability::collect_reachable_from_entry(&store, pkg_id);

    // Confirm the scenario actually exercises cross-package keying: two distinct
    // packages contribute reachable callable-body ExprIds that overlap in value.
    assert!(
        shared_expr_id_value_across_packages(&store, &reachable),
        "test requires a reachable ExprId value shared across two packages"
    );

    let entry_id = store.get(pkg_id).entry.expect("entry expression");

    // Keyed per (PackageId, ExprId): must not panic on the shared values.
    check_expr_id_ownership(&store, pkg_id, &reachable, entry_id);
}

#[test]
fn expr_id_ownership_allows_repeated_expression_in_one_spec() {
    let (mut store, pkg_id) = compile_and_run_pipeline_to(SIMPLE_LOCAL_VAR, PipelineStage::Defunc);
    let pkg = store.get_mut(pkg_id);
    let body = find_callable_body_block(pkg, "Main");
    let block = pkg.blocks.get_mut(body).expect("body block");
    block
        .stmts
        .push(*block.stmts.last().expect("body statement"));
    let entry = pkg.entry.expect("entry expression");
    let reachable = crate::reachability::collect_reachable_from_entry(&store, pkg_id);
    check_expr_id_ownership(&store, pkg_id, &reachable, entry);
}

#[test]
fn expr_id_ownership_rejects_sharing_between_specializations_of_one_item() {
    let (mut store, pkg_id) = compile_and_run_pipeline_to(SIMPLE_LOCAL_VAR, PipelineStage::Defunc);
    let reachable = crate::reachability::collect_reachable_from_entry(&store, pkg_id);
    let pkg = store.get_mut(pkg_id);
    let main_body = find_callable_body_block(pkg, "Main");
    let (item_id, specs) = pkg
        .items
        .iter_mut()
        .find_map(|(id, item)| {
            if let ItemKind::Callable(decl) = &mut item.kind
                && let CallableImpl::Spec(specs) = &mut decl.implementation
                && specs.body.block == main_body
            {
                Some((id, specs))
            } else {
                None
            }
        })
        .expect("Main specialization");
    specs.adj = Some(specs.body.clone());
    let entry = pkg.entry.expect("entry expression");
    assert_panics_with(&format!("both {item_id}/body and {item_id}/adj"), || {
        check_expr_id_ownership(&store, pkg_id, &reachable, entry);
    });
}

#[test]
fn expr_id_ownership_rejects_entry_using_a_body_expression() {
    let (store, pkg_id) = compile_and_run_pipeline_to(SIMPLE_LOCAL_VAR, PipelineStage::Defunc);
    let reachable = crate::reachability::collect_reachable_from_entry(&store, pkg_id);
    let body_expr = test_utils::find_body_stmt_expr(store.get(pkg_id));
    assert_panics_with("entry/spec disjointness violation", || {
        check_expr_id_ownership(&store, pkg_id, &reachable, body_expr);
    });
}

/// Returns whether two distinct packages in `reachable` have callable bodies
/// that share at least one `ExprId` value.
fn shared_expr_id_value_across_packages(
    store: &PackageStore,
    reachable: &FxHashSet<StoreItemId>,
) -> bool {
    let mut per_package: FxHashMap<PackageId, FxHashSet<ExprId>> = FxHashMap::default();
    for item_id in reachable {
        let package = store.get(item_id.package);
        let ItemKind::Callable(decl) = &package.get_item(item_id.item).kind else {
            continue;
        };
        let CallableImpl::Spec(spec_impl) = &decl.implementation else {
            continue;
        };
        let ids = per_package.entry(item_id.package).or_default();
        crate::walk_utils::for_each_expr_in_block(package, spec_impl.body.block, &mut |id, _| {
            ids.insert(id);
        });
    }

    let sets: Vec<&FxHashSet<ExprId>> = per_package.values().collect();
    for i in 0..sets.len() {
        for j in (i + 1)..sets.len() {
            if sets[i].iter().any(|e| sets[j].contains(e)) {
                return true;
            }
        }
    }
    false
}

#[test]
fn invariant_catches_stale_local_var() {
    let (mut store, pkg_id) = compile_and_run_pipeline_to(SIMPLE_LOCAL_VAR, PipelineStage::Mono);
    inject_stale_local_var(&mut store, pkg_id, LocalVarId::from(9999u32));
    assert_panics_with("LocalVarId consistency", || {
        check(&store, pkg_id, InvariantLevel::PostMono);
    });
}

#[test]
fn scoped_local_rejects_cross_spec_local_reference() {
    let source = r#"
        namespace Test {
            operation CrossSpec() : Unit is Adj {
                body (...) {
                    let bodyOnly = 1;
                    let _ = bodyOnly;
                }

                adjoint (...) {
                    let adjOnly = 2;
                    let _ = adjOnly;
                }
            }

            @EntryPoint()
            operation Main() : Unit {
                CrossSpec();
                Adjoint CrossSpec();
            }
        }
    "#;

    let (mut store, pkg_id) = compile_and_run_pipeline_to(source, PipelineStage::Mono);
    inject_cross_spec_local_reference(&mut store, pkg_id, "CrossSpec");
    assert_panics_with("LocalVarId consistency", || {
        check(&store, pkg_id, InvariantLevel::PostMono);
    });
}

#[test]
fn scoped_local_rejects_initializer_self_reference() {
    let source = r#"
        namespace Test {
            @EntryPoint()
            function Main() : Int {
                let value = 1;
                value
            }
        }
    "#;

    let (mut store, pkg_id) = compile_and_run_pipeline_to(source, PipelineStage::Mono);
    inject_initializer_self_reference(&mut store, pkg_id, "Main");
    assert_panics_with("LocalVarId consistency", || {
        check(&store, pkg_id, InvariantLevel::PostMono);
    });
}

#[test]
fn post_udt_erase_catches_remaining_udt_type() {
    let (mut store, pkg_id) =
        compile_and_run_pipeline_to(SIMPLE_LOCAL_VAR, PipelineStage::UdtErase);
    inject_udt_expr_type(&mut store, pkg_id);
    assert_panics_with("Ty::Udt after UDT erasure", || {
        check(&store, pkg_id, InvariantLevel::PostUdtErase);
    });
}

#[test]
fn post_udt_erase_catches_non_copy_struct_expr() {
    let (mut store, pkg_id) =
        compile_and_run_pipeline_to(SIMPLE_LOCAL_VAR, PipelineStage::UdtErase);
    inject_non_copy_struct(&mut store, pkg_id);
    assert_panics_with("ExprKind::Struct after UDT erasure", || {
        check(&store, pkg_id, InvariantLevel::PostUdtErase);
    });
}

#[test]
fn post_udt_erase_catches_udt_in_callable_output() {
    let (mut store, pkg_id) =
        compile_and_run_pipeline_to(SIMPLE_LOCAL_VAR, PipelineStage::UdtErase);
    inject_udt_callable_output(&mut store, pkg_id);
    assert_panics_with("Ty::Udt after UDT erasure", || {
        check(&store, pkg_id, InvariantLevel::PostUdtErase);
    });
}

/// The reachable-item-scoped UDT-erase check must still validate foreign
/// (library) callables that are reachable from the entry package. This plants a
/// residual `Ty::Udt` in a reachable library callable's body (a package other
/// than the entry package) and confirms the scoped check still panics — proving
/// the scope reduction did not stop validating reachable foreign code.
#[test]
fn post_udt_erase_catches_udt_in_reachable_foreign_callable() {
    // Seven sequential `let`s keep `LibHelper` a distinct reachable callable
    // (rather than being inlined into `Main`), so it survives as a foreign
    // package callable in the reachable closure.
    let lib = r#"
        namespace TestLib {
            function LibHelper(x : Int) : Int {
                let a = x + 1;
                let b = a + 2;
                let c = b + 3;
                let d = c + 4;
                let e = d + 5;
                let f = e + 6;
                let g = f + 7;
                a + b + c + d + e + f + g
            }
            export LibHelper;
        }
    "#;
    let user = r#"
        import TestLib.*;
        @EntryPoint()
        function Main() : Int { LibHelper(41) }
    "#;
    let (mut store, pkg_id) =
        compile_and_run_pipeline_to_with_library(lib, user, PipelineStage::UdtErase);

    // Locate the foreign (library) package and plant the violation there.
    let lib_pkg_id = find_package_with_callable(&store, "LibHelper");
    assert_ne!(
        lib_pkg_id, pkg_id,
        "LibHelper must live in a foreign package, not the entry package"
    );
    inject_udt_expr_type_in_callable(&mut store, lib_pkg_id, "LibHelper");

    assert_panics_with("Ty::Udt after UDT erasure", || {
        check(&store, pkg_id, InvariantLevel::PostUdtErase);
    });
}

#[test]
fn invariant_catches_functor_set_param_post_mono() {
    let (mut store, pkg_id) = compile_and_run_pipeline_to(SIMPLE_LOCAL_VAR, PipelineStage::Mono);
    inject_functor_param_arrow(&mut store, pkg_id);
    assert_panics_with("FunctorSet::Param after monomorphization", || {
        check(&store, pkg_id, InvariantLevel::PostMono);
    });
}

#[test]
fn invariant_post_defunc_catches_closure() {
    let (mut store, pkg_id) = compile_and_run_pipeline_to(SIMPLE_LOCAL_VAR, PipelineStage::Defunc);
    inject_closure_expr(&mut store, pkg_id);
    assert_panics_with("is a Closure after defunctionalization", || {
        check(&store, pkg_id, InvariantLevel::PostDefunc);
    });
}

#[test]
fn invariant_post_defunc_catches_arrow_param() {
    // Need a callable with a named parameter (PatKind::Bind) so the
    // arrow-type injection is caught by check_pat_for_arrow.
    let source = r#"
        namespace Test {
            function Helper(x : Int) : Int { x }
            @EntryPoint()
            function Main() : Int { Helper(42) }
        }
    "#;
    let (mut store, pkg_id) = compile_and_run_pipeline_to(source, PipelineStage::Defunc);
    inject_arrow_param(&mut store, pkg_id);
    assert_panics_with("Arrow-typed parameter remains in callable input", || {
        check(&store, pkg_id, InvariantLevel::PostDefunc);
    });
}

#[test]
fn post_defunc_catches_combined_arrow_param_and_closure_residue() {
    // Both an arrow-typed parameter and a residual closure are injected into the
    // same callable. PostDefunc must still reject it; the arrow-param check runs
    // before the body walk, so it fires first, but either residue alone is fatal.
    let source = r#"
        namespace Test {
            function Helper(x : Int) : Int { x }
            @EntryPoint()
            function Main() : Int { Helper(42) }
        }
    "#;
    let (mut store, pkg_id) = compile_and_run_pipeline_to(source, PipelineStage::Defunc);
    inject_arrow_param(&mut store, pkg_id);
    inject_closure_expr(&mut store, pkg_id);
    assert_panics_with("Arrow-typed parameter remains in callable input", || {
        check(&store, pkg_id, InvariantLevel::PostDefunc);
    });
}

#[test]
fn post_tuple_decompose_catches_nested_tuple_bound_arrow() {
    let source = r#"
        namespace Test {
            @EntryPoint()
            function Main() : ((Int, Int), Int) {
                let value = ((1, 2), 3);
                value
            }
        }
    "#;
    let (mut store, pkg_id) = compile_and_run_pipeline_to(source, PipelineStage::TupleDecompose);
    inject_nested_tuple_bound_arrow_local(&mut store, pkg_id);
    assert_panics_with("tuple-bound local retains an arrow-typed field", || {
        check(&store, pkg_id, InvariantLevel::PostTupleDecompose);
    });
}

#[test]
fn invariant_post_mono_catches_ty_param() {
    let (mut store, pkg_id) = compile_and_run_pipeline_to(SIMPLE_LOCAL_VAR, PipelineStage::Mono);
    inject_ty_param(&mut store, pkg_id);
    assert_panics_with("Ty::Param", || {
        check(&store, pkg_id, InvariantLevel::PostMono);
    });
}

#[test]
fn post_all_field_path_on_tuple_passes() {
    let (store, pkg_id) = compile_and_run_pipeline_to(STRUCT_FIELD_ACCESS, PipelineStage::Full);
    check(&store, pkg_id, InvariantLevel::PostAll);
}

#[test]
fn post_tuple_decompose_tuple_local_pattern_passes() {
    let (store, pkg_id) =
        compile_and_run_pipeline_to(STRUCT_FIELD_ACCESS, PipelineStage::TupleDecompose);
    check(&store, pkg_id, InvariantLevel::PostTupleDecompose);
}

#[test]
fn post_tuple_decompose_catches_tuple_local_pattern_arity_mismatch() {
    let (mut store, pkg_id) =
        compile_and_run_pipeline_to(STRUCT_FIELD_ACCESS, PipelineStage::TupleDecompose);
    inject_local_tuple_pattern_arity_mismatch(&mut store, pkg_id);
    assert_panics_with("Tuple pattern/type invariant violation", || {
        check(&store, pkg_id, InvariantLevel::PostTupleDecompose);
    });
}

#[test]
fn post_arg_promote_tuple_input_pattern_passes() {
    let (store, pkg_id) =
        compile_and_run_pipeline_to(PROMOTED_CALLABLE_INPUT, PipelineStage::ArgPromote);
    check(&store, pkg_id, InvariantLevel::PostArgPromote);
}

#[test]
fn post_item_dce_cut_point_passes_invariant() {
    let source = r#"
        namespace Test {
            function Unused() : Int { 42 }

            @EntryPoint()
            function Main() : Int { 1 }
        }
    "#;

    let (store, pkg_id) = compile_and_run_pipeline_to(source, PipelineStage::ItemDce);
    check(&store, pkg_id, InvariantLevel::PostItemDce);
}

#[test]
fn post_arg_promote_catches_callable_input_pattern_arity_mismatch() {
    let (mut store, pkg_id) =
        compile_and_run_pipeline_to(PROMOTED_CALLABLE_INPUT, PipelineStage::ArgPromote);
    inject_callable_input_tuple_pattern_arity_mismatch(&mut store, pkg_id, "Foo");
    assert_panics_with("Tuple pattern/type invariant violation", || {
        check(&store, pkg_id, InvariantLevel::PostArgPromote);
    });
}

#[test]
fn post_arg_promote_catches_functor_wrapper_stale_item_signature() {
    let (mut store, pkg_id) = compile_and_run_pipeline_to(
        FUNCTOR_PROMOTED_CALLABLE_VARIABLE_ARG,
        PipelineStage::ArgPromote,
    );
    inject_callable_output_type(&mut store, pkg_id, "Foo", Ty::Prim(Prim::Int));
    assert_panics_with("PostArgPromote/PostAll call invariant violation", || {
        check(&store, pkg_id, InvariantLevel::PostArgPromote);
    });
}

#[test]
fn call_shape_invariant_rejects_missing_adjoint() {
    assert_call_shape_rejects_nested_callable(|operation| {
        operation.functors = FunctorSet::Value(FunctorSetValue::Ctl);
    });
}

#[test]
fn call_shape_invariant_rejects_missing_controlled() {
    assert_call_shape_rejects_nested_callable(|operation| {
        operation.functors = FunctorSet::Value(FunctorSetValue::Adj);
    });
}

#[test]
fn call_shape_invariant_rejects_nested_callable_input_mismatch() {
    assert_call_shape_rejects_nested_callable(|operation| {
        *operation.input = Ty::Prim(Prim::Int);
    });
}

#[test]
fn call_shape_invariant_rejects_nested_callable_output_mismatch() {
    assert_call_shape_rejects_nested_callable(|operation| {
        *operation.output = Ty::Prim(Prim::Int);
    });
}

#[test]
fn call_shape_invariant_rejects_nested_callable_kind_mismatch() {
    assert_call_shape_rejects_nested_callable(|operation| {
        operation.kind = CallableKind::Function;
    });
}

#[test]
fn call_shape_invariant_rejects_non_callable_array_element() {
    assert_call_shape_rejects_argument_type(Ty::Tuple(vec![
        Ty::Array(Box::new(Ty::Prim(Prim::Int))),
        Ty::Prim(Prim::Int),
    ]));
}

#[test]
fn call_shape_invariant_rejects_argument_tuple_arity_mismatch() {
    assert_call_shape_rejects_argument_type(Ty::Tuple(vec![Ty::Prim(Prim::Int)]));
}

fn assert_call_shape_rejects_nested_callable(mutate: impl FnOnce(&mut Arrow)) {
    let mut operation = Arrow {
        kind: CallableKind::Operation,
        input: Box::new(Ty::UNIT),
        output: Box::new(Ty::UNIT),
        functors: FunctorSet::Value(FunctorSetValue::CtlAdj),
    };
    mutate(&mut operation);
    assert_call_shape_rejects_argument_type(Ty::Tuple(vec![
        Ty::Array(Box::new(Ty::Arrow(Box::new(operation)))),
        Ty::Prim(Prim::Int),
    ]));
}

fn assert_call_shape_rejects_argument_type(actual: Ty) {
    let (mut store, pkg_id) = crate::test_utils::compile_to_fir(
        r#"
        operation Consume(payload : ((Unit => Unit is Adj + Ctl)[], Int)) : Unit {}
        operation Identity() : Unit is Adj + Ctl {}
        @EntryPoint()
        operation Main() : Unit { Consume(([Identity], 0)); }
        "#,
    );
    let package = store.get(pkg_id);
    let call_id = super::test_utils::find_expr_in_named_callable(package, "Main", |_, _, expr| {
        matches!(expr.kind, ExprKind::Call(..))
    });
    let ExprKind::Call(callee_id, arg_id) = package.get_expr(call_id).kind else {
        panic!("Main should call Consume");
    };
    check_call_shape_matches_callee(&store, package, call_id, callee_id, arg_id);

    store
        .get_mut(pkg_id)
        .exprs
        .get_mut(arg_id)
        .expect("argument should exist")
        .ty = actual;
    assert_panics_with("PostArgPromote/PostAll call invariant violation", || {
        check_call_shape_matches_callee(&store, store.get(pkg_id), call_id, callee_id, arg_id);
    });
}

#[test]
fn call_shape_invariant_allows_extra_functors_in_nested_values() {
    let (store, pkg_id) = crate::test_utils::compile_to_fir(
        r#"
        operation Consume(payload : ((Unit => Unit is Adj)[], Int)) : Unit {}
        operation Identity() : Unit is Adj + Ctl {}
        @EntryPoint()
        operation Main() : Unit { Consume(([Identity], 0)); }
        "#,
    );
    let package = store.get(pkg_id);
    let call_id = super::test_utils::find_expr_in_named_callable(package, "Main", |_, _, expr| {
        matches!(expr.kind, ExprKind::Call(..))
    });
    let ExprKind::Call(callee_id, arg_id) = package.get_expr(call_id).kind else {
        panic!("Main should call Consume");
    };
    let (expected_input, _) = resolve_call_signature(&store, package, callee_id)
        .expect("Consume should have a signature");
    assert_ne!(
        package.get_expr(arg_id).ty,
        expected_input,
        "the fixture should retain the argument's extra functor"
    );
    check_call_shape_matches_callee(&store, package, call_id, callee_id, arg_id);
}

#[test]
fn post_all_field_path_on_non_tuple_panics() {
    let (mut store, pkg_id) = compile_and_run_pipeline_to(STRUCT_FIELD_ACCESS, PipelineStage::Full);
    inject_non_tuple_field_path_target(&mut store, pkg_id);
    assert_panics_with("Field::Path on non-tuple", || {
        check(&store, pkg_id, InvariantLevel::PostAll);
    });
}

#[test]
fn post_all_catches_nested_field_path_on_non_tuple_inside_if_branch() {
    let (mut store, pkg_id) =
        compile_and_run_pipeline_to(STRUCT_FIELD_ACCESS_INSIDE_IF, PipelineStage::Full);
    inject_nested_non_tuple_field_path_target(&mut store, pkg_id);
    assert_panics_with("Field::Path on non-tuple", || {
        check(&store, pkg_id, InvariantLevel::PostAll);
    });
}

#[test]
fn post_all_binding_type_consistency_passes() {
    let (store, pkg_id) = compile_and_run_pipeline_to(SIMPLE_LOCAL_VAR, PipelineStage::Full);
    check(&store, pkg_id, InvariantLevel::PostAll);
}

#[test]
fn post_all_binding_type_mismatch_panics() {
    let (mut store, pkg_id) = compile_and_run_pipeline_to(SIMPLE_LOCAL_VAR, PipelineStage::Full);
    inject_binding_type_mismatch(&mut store, pkg_id);
    assert_panics_with("PostReturnUnify invariant violation: local binding", || {
        check(&store, pkg_id, InvariantLevel::PostAll);
    });
}

#[test]
fn post_all_catches_call_argument_shape_mismatch() {
    let (mut store, pkg_id) =
        compile_and_run_pipeline_to(PROMOTED_CALLABLE_VARIABLE_ARG, PipelineStage::Full);
    inject_call_argument_shape_mismatch(&mut store, pkg_id, "Main");
    assert_panics_with("PostArgPromote/PostAll call invariant violation", || {
        check(&store, pkg_id, InvariantLevel::PostAll);
    });
}

/// The reachable-item-scoped `PostAll` call-shape check must validate call sites
/// in reachable foreign (library) callables, not just the entry package. After
/// argument promotion flattens a library callee, a stale call site to it in
/// another library callable must still be caught, proving the cross-package
/// call invariant is not entry-only.
#[test]
fn post_all_catches_stale_call_site_in_reachable_foreign_callable() {
    let lib = r#"
        namespace TestLib {
            struct Pair { Fst : Int, Snd : Int }
            function Flatten(p : Pair) : Int {
                p.Fst + p.Snd
            }
            function LibCaller() : Int {
                let pair = new Pair { Fst = 1, Snd = 2 };
                Flatten(pair)
            }
            export Flatten, LibCaller;
        }
    "#;
    let user = r#"
        import TestLib.*;
        @EntryPoint()
        function Main() : Int { LibCaller() }
    "#;
    let (mut store, pkg_id) =
        compile_and_run_pipeline_to_with_library(lib, user, PipelineStage::Full);

    // The flattened callee `Flatten` and its caller `LibCaller` both live in the
    // foreign library package; plant the stale call site there.
    let lib_pkg_id = find_package_with_callable(&store, "LibCaller");
    assert_ne!(
        lib_pkg_id, pkg_id,
        "LibCaller must live in a foreign package, not the entry package"
    );
    inject_call_argument_shape_mismatch(&mut store, lib_pkg_id, "LibCaller");

    assert_panics_with("PostArgPromote/PostAll call invariant violation", || {
        check(&store, pkg_id, InvariantLevel::PostAll);
    });
}

#[test]
fn post_defunc_catches_tuple_arity_mismatch() {
    let source = r#"
        namespace Test {
            @EntryPoint()
            function Main() : (Int, Int, Int) {
                (1, 2, 3)
            }
        }
    "#;
    let (mut store, pkg_id) = compile_and_run_pipeline_to(source, PipelineStage::Defunc);
    inject_tuple_arity_mismatch(&mut store, pkg_id);
    assert_panics_with("Tuple arity mismatch", || {
        check(&store, pkg_id, InvariantLevel::PostDefunc);
    });
}

#[test]
fn post_defunc_catches_non_unit_block_tail_violation() {
    let (mut store, pkg_id) = compile_and_run_pipeline_to(SIMPLE_LOCAL_VAR, PipelineStage::Defunc);
    convert_last_body_expr_to_semi(&mut store, pkg_id);
    assert_panics_with("Non-Unit block-tail invariant violation", || {
        check(&store, pkg_id, InvariantLevel::PostDefunc);
    });
}

#[test]
fn post_tuple_comp_lower_catches_nested_tuple_eq_inside_if_branch() {
    let (mut store, pkg_id) = compile_and_run_pipeline_to(
        NESTED_TUPLE_LITERAL_INSIDE_IF,
        PipelineStage::TupleCompLower,
    );
    inject_nested_tuple_eq_in_if_branch(&mut store, pkg_id);
    assert_panics_with("PostTupleCompLower invariant violation", || {
        check(&store, pkg_id, InvariantLevel::PostTupleCompLower);
    });
}

#[test]
fn post_item_dce_catches_dangling_stmt_expr_reference() {
    let (mut store, pkg_id) = compile_and_run_pipeline_to(SIMPLE_LOCAL_VAR, PipelineStage::ItemDce);
    inject_dangling_stmt_expr_id(&mut store, pkg_id);
    assert_panics_with("references nonexistent Expr", || {
        check(&store, pkg_id, InvariantLevel::PostItemDce);
    });
}

#[test]
fn invariant_catches_dangling_stmt_id_in_block() {
    let (mut store, pkg_id) = compile_and_run_pipeline_to(SIMPLE_LOCAL_VAR, PipelineStage::Full);
    inject_dangling_stmt_id(&mut store, pkg_id);
    assert_panics_with("references nonexistent Stmt", || {
        check(&store, pkg_id, InvariantLevel::PostAll);
    });
}

// `InvariantLevel::enforces` special-cases `PostSignaturePreserving`, while the
// main-pipeline levels use ordered stage thresholds. The tests below check that
// the body-only level rejects returns but permits arrow parameters, closures,
// and UDT types, and that the corresponding main-pipeline levels reject them.
//
// These complement the behavioral checks in `signature_preserving_tests.rs`, which
// drive the real seed-rooted sub-pipeline end to end. Here we inject a single
// isolated residue into staged FIR (or retain a return at `Mono`) and check the
// levels directly, so a membership change is caught at its source.

/// A dynamic (measurement-dependent) early return inside the entry callable.
/// `monomorphize` runs before `return_unify`, so compiling only to
/// `PipelineStage::Mono` leaves the `ExprKind::Return` in place.
const DYNAMIC_EARLY_RETURN: &str = r#"
    namespace Test {
        import Std.Measurement.*;
        @EntryPoint()
        operation Main() : Int {
            use q = Qubit();
            if MResetZ(q) == One {
                return 1;
            }
            2
        }
    }
"#;

/// A callable with a named (`PatKind::Bind`) parameter so `inject_arrow_param`
/// produces an arrow-typed input pattern the defunc predicate inspects.
const NAMED_PARAM_CALLABLE: &str = r#"
    namespace Test {
        function Helper(x : Int) : Int { x }
        @EntryPoint()
        function Main() : Int { Helper(42) }
    }
"#;

// Include side: the sub-pipeline runs `return_unify`, so `PostSignaturePreserving`
// must still reject a residual dynamic `ExprKind::Return`. Removing
// `StageCheck::ReturnUnify` from its `enforces` case would silently
// weaken the sub-pipeline check and stop this test from panicking.
#[test]
fn sig_preserving_rejects_residual_return() {
    let (store, pkg_id) = compile_and_run_pipeline_to(DYNAMIC_EARLY_RETURN, PipelineStage::Mono);
    assert_panics_with("ExprKind::Return found", || {
        check(&store, pkg_id, InvariantLevel::PostSignaturePreserving);
    });
}

// Exclude side: the sub-pipeline preserves arrow-typed parameters, so
// `PostSignaturePreserving` must not fire on an injected arrow param. Adding
// `StageCheck::Defunc` to its `enforces` case would make this panic.
#[test]
fn sig_preserving_allows_arrow_param() {
    let (mut store, pkg_id) =
        compile_and_run_pipeline_to(NAMED_PARAM_CALLABLE, PipelineStage::Defunc);
    inject_arrow_param(&mut store, pkg_id);
    check(&store, pkg_id, InvariantLevel::PostSignaturePreserving);
}

// Cross-level confirmation on the same fragment: `PostDefunc` still rejects the
// arrow residue that `PostSignaturePreserving` allows.
#[test]
fn sig_preserving_arrow_param_still_rejected_post_defunc() {
    let (mut store, pkg_id) =
        compile_and_run_pipeline_to(NAMED_PARAM_CALLABLE, PipelineStage::Defunc);
    inject_arrow_param(&mut store, pkg_id);
    assert_panics_with("Arrow-typed parameter remains in callable input", || {
        check(&store, pkg_id, InvariantLevel::PostDefunc);
    });
}

// Exclude side: the sub-pipeline preserves `ExprKind::Closure`.
#[test]
fn sig_preserving_allows_closure() {
    let (mut store, pkg_id) = compile_and_run_pipeline_to(SIMPLE_LOCAL_VAR, PipelineStage::Defunc);
    inject_closure_expr(&mut store, pkg_id);
    check(&store, pkg_id, InvariantLevel::PostSignaturePreserving);
}

// Cross-level confirmation on the same fragment: `PostDefunc` still rejects the
// closure residue that `PostSignaturePreserving` allows.
#[test]
fn sig_preserving_closure_still_rejected_post_defunc() {
    let (mut store, pkg_id) = compile_and_run_pipeline_to(SIMPLE_LOCAL_VAR, PipelineStage::Defunc);
    inject_closure_expr(&mut store, pkg_id);
    assert_panics_with("is a Closure after defunctionalization", || {
        check(&store, pkg_id, InvariantLevel::PostDefunc);
    });
}

// Exclude side: the sub-pipeline preserves `Ty::Udt`.
#[test]
fn sig_preserving_allows_udt_type() {
    let (mut store, pkg_id) =
        compile_and_run_pipeline_to(SIMPLE_LOCAL_VAR, PipelineStage::UdtErase);
    inject_udt_expr_type(&mut store, pkg_id);
    check(&store, pkg_id, InvariantLevel::PostSignaturePreserving);
}

// Cross-level confirmation on the same fragment: `PostUdtErase` still rejects the
// UDT residue that `PostSignaturePreserving` allows.
#[test]
fn sig_preserving_udt_still_rejected_post_udt_erase() {
    let (mut store, pkg_id) =
        compile_and_run_pipeline_to(SIMPLE_LOCAL_VAR, PipelineStage::UdtErase);
    inject_udt_expr_type(&mut store, pkg_id);
    assert_panics_with("Ty::Udt after UDT erasure", || {
        check(&store, pkg_id, InvariantLevel::PostUdtErase);
    });
}

// ----------------------------------------------------------------------------
// Structural-scope forcing function: every structural pass runs across the
// whole reachable closure, so the forcing function admits every stage.
// ----------------------------------------------------------------------------

/// Every structural pass runs across the whole reachable package closure, so
/// `structural_check_in_scope` admits every stage.
#[test]
fn structural_check_admits_every_stage() {
    for check in [
        StageCheck::Mono,
        StageCheck::ReturnUnify,
        StageCheck::Defunc,
        StageCheck::UdtErase,
        StageCheck::TupleCompLower,
        StageCheck::TupleDecompose,
        StageCheck::ArgPromote,
    ] {
        assert!(
            structural_check_in_scope(check),
            "every structural stage is in scope"
        );
    }
}

#[test]
fn earlier_eager_failure_allows_non_unit_block_without_value_tail() {
    for body in [
        "fail \"expected\";",
        "{ fail \"expected\"; 0 };",
        "let value = { fail \"expected\"; 0 };",
        "if true { fail \"expected\"; } else { fail \"other\"; }",
    ] {
        let source = format!("@EntryPoint() operation Main() : Int {{ {body} (); 42 }}");
        let (mut store, pkg_id) = compile_and_run_pipeline_to(&source, PipelineStage::Mono);
        let body_id = find_callable_body_block(store.get(pkg_id), "Main");
        // Remove the value tail before simplification can discard unreachable
        // statements. The preceding failure, not the Unit tail, justifies this block.
        store
            .get_mut(pkg_id)
            .blocks
            .get_mut(body_id)
            .expect("body block")
            .stmts
            .pop()
            .expect("value tail");
        let package = store.get(pkg_id);
        let last = *package.get_block(body_id).stmts.last().expect("Unit tail");
        let StmtKind::Semi(tail) = package.get_stmt(last).kind else {
            panic!("expected a semicolon-terminated Unit tail");
        };
        assert_eq!(package.get_expr(tail).ty, Ty::UNIT);
        check(&store, pkg_id, InvariantLevel::PostReturnUnify);
    }
}

#[test]
fn unexecuted_failures_do_not_exempt_mismatched_block_tails() {
    for body in [
        "if false { fail \"unreachable\"; } ()",
        "let unused = false and (fail \"unreachable\"); ()",
        "let unused = true or (fail \"unreachable\"); ()",
        "mutable unused = false; set unused and= (fail \"unreachable\"); ()",
        "mutable unused = true; set unused or= (fail \"unreachable\"); ()",
        "let unused = if false { fail \"unreachable\" } else { true }; ()",
        "let unused : Int -> Int = x -> { fail \"unreachable\"; x }; ()",
    ] {
        let source = format!("@EntryPoint() operation Main() : Int {{ {{ {body} }} 0 }}");
        assert_eq!(
            crate::test_utils::eval_qsharp_original(&source),
            Ok(qsc_eval::val::Value::Int(0)),
            "{body}"
        );
        let (mut store, pkg_id) = compile_and_run_pipeline_to(&source, PipelineStage::Mono);
        let body_id = find_callable_body_block(store.get(pkg_id), "Main");
        let removed = store
            .get_mut(pkg_id)
            .blocks
            .get_mut(body_id)
            .expect("body block should exist")
            .stmts
            .pop();
        assert!(removed.is_some(), "body should have a value tail to remove");

        assert_panics_with("Non-Unit block-tail invariant violation", || {
            check(&store, pkg_id, InvariantLevel::PostReturnUnify);
        });
    }
}

#[test]
fn removing_the_value_tail_from_a_non_unit_block_is_rejected() {
    // Compile valid source, then remove its `42` tail from FIR while retaining
    // the block's Int type. Unlike a guaranteed failure, `();` cannot justify
    // the missing value, so this negative control must still be rejected.
    let source = r#"
        @EntryPoint()
        operation Main() : Int {
            ();
            42
        }
    "#;
    let (mut store, pkg_id) = compile_and_run_pipeline_to(source, PipelineStage::ReturnUnify);
    let body_id = find_callable_body_block(store.get(pkg_id), "Main");
    store
        .get_mut(pkg_id)
        .blocks
        .get_mut(body_id)
        .expect("body should exist")
        .stmts
        .pop()
        .expect("body should have a value tail to remove");
    let package = store.get(pkg_id);
    let tail_id = *package.get_block(body_id).stmts.last().expect("Unit tail");
    let StmtKind::Semi(expr_id) = package.get_stmt(tail_id).kind else {
        panic!("tail should be a semicolon-terminated expression");
    };
    assert_eq!(package.get_expr(expr_id).ty, Ty::UNIT);
    assert_panics_with("ends with Semi Expr", || {
        check(&store, pkg_id, InvariantLevel::PostReturnUnify);
    });
}
