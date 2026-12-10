// Copyright (c) Microsoft Corporation.
// Licensed under the MIT License.

#![allow(clippy::unicode_not_nfc)]

mod group_scopes;
mod logical_stack_trace;
mod prune_classical_qubits;

use std::{rc::Rc, vec};

use super::*;
use expect_test::expect;
use indoc::indoc;
use qsc_data_structures::{functors::FunctorApp, span::Span};
use qsc_eval::debug::Frame;
use qsc_fir::fir::{self, ExprKind, PackageLookup, StoreItemId};
use qsc_frontend::compile::{self, PackageStore, compile};
use qsc_lowerer::map_hir_package_to_fir;
use qsc_passes::{PackageType, run_core_passes, run_default_passes};
use rustc_hash::FxHashMap;

#[derive(Default)]
struct FakeCompilation {
    scopes: Scopes,
}

impl SourceLookup for FakeCompilation {
    fn resolve_package_offset(&self, package_offset: &PackageOffset) -> SourceLocation {
        SourceLocation {
            file: match usize::from(package_offset.package_id) {
                Self::USER_PACKAGE_ID => "user_code.qs".to_string(),
                Self::LIBRARY_PACKAGE_ID => "library_code.qs".to_string(),
                _ => panic!("unexpected package id"),
            },
            line: 0,
            column: package_offset.offset,
        }
    }

    fn resolve_scope(&self, scope: &Scope, _loop_id_cache: &mut LoopIdCache) -> LexicalScope {
        match scope {
            Scope::Callable(CallableId::Id(store_item_id, functor_app)) => {
                let name = self
                    .scopes
                    .id_to_name
                    .get(store_item_id)
                    .expect("unknown scope id")
                    .clone();
                LexicalScope {
                    name,
                    location: Some(PackageOffset {
                        package_id: store_item_id.package,
                        offset: 0,
                    }),
                    is_adjoint: functor_app.adjoint,
                    is_classically_controlled: false,
                }
            }
            s => panic!("unexpected scope id {s:?}"),
        }
    }

    fn resolve_logical_stack_entry_location(
        &self,
        location: LogicalStackEntryLocation,
        _loop_id_cache: &mut LoopIdCache,
    ) -> Option<PackageOffset> {
        match location {
            LogicalStackEntryLocation::Source(package_offset) => Some(package_offset),
            LogicalStackEntryLocation::Branch(package_offset, _) => package_offset,
            _ => panic!("only Call and Branch locations are supported in tests"),
        }
    }

    fn is_synthesized_callable_scope(&self, _scope: &Scope) -> bool {
        false
    }

    fn resolve_callable(&self, _callable_id: &CallableId) -> Option<&fir::CallableDecl> {
        None
    }
}

impl FakeCompilation {
    const LIBRARY_PACKAGE_ID: usize = 0;
    const USER_PACKAGE_ID: usize = 2;

    fn user_package_ids() -> Vec<PackageId> {
        vec![Self::USER_PACKAGE_ID.into()]
    }

    fn library_frame(&mut self, offset: u32) -> Frame {
        let scope_id =
            self.scopes
                .get_or_create_scope(Self::LIBRARY_PACKAGE_ID, "library_item", false);
        Self::frame(&scope_id, offset, false)
    }

    fn user_code_frame(&mut self, scope_name: &str, offset: u32) -> Frame {
        let scope_id = self
            .scopes
            .get_or_create_scope(Self::USER_PACKAGE_ID, scope_name, false);
        Self::frame(&scope_id, offset, false)
    }

    fn user_code_adjoint_frame(&mut self, scope_name: &str, offset: u32) -> Frame {
        let scope_id = self
            .scopes
            .get_or_create_scope(Self::USER_PACKAGE_ID, scope_name, true);
        Self::frame(&scope_id, offset, true)
    }

    fn frame(scope_item_id: &Scope, offset: u32, is_adjoint: bool) -> Frame {
        match scope_item_id {
            Scope::Callable(CallableId::Id(store_item_id, _)) => Frame {
                span: Span {
                    lo: offset,
                    hi: offset + 1,
                },
                id: *store_item_id,
                caller: PackageId::CORE, // unused in tests
                functor: FunctorApp {
                    adjoint: is_adjoint,
                    controlled: 0,
                },
                loop_iterations: Vec::new(),
            },
            _ => panic!("unexpected scope id {scope_item_id:?}"),
        }
    }
}

#[derive(Default)]
struct Scopes {
    id_to_name: FxHashMap<StoreItemId, Rc<str>>,
    name_to_id: FxHashMap<Rc<str>, StoreItemId>,
}

impl Scopes {
    fn get_or_create_scope(&mut self, package_id: usize, name: &str, is_adjoint: bool) -> Scope {
        let name: Rc<str> = name.into();
        let item_id = if let Some(item_id) = self.name_to_id.get(&name) {
            *item_id
        } else {
            let item_id = StoreItemId {
                package: package_id.into(),
                item: self.id_to_name.len().into(),
            };
            self.id_to_name.insert(item_id, name.clone());
            self.name_to_id.insert(name, item_id);
            item_id
        };
        Scope::Callable(CallableId::Id(
            item_id,
            FunctorApp {
                adjoint: is_adjoint,
                controlled: 0,
            },
        ))
    }
}

/// Builds matching HIR and FIR package stores with core, dependency, and user
/// packages for callable-origin lookup tests.
fn compile_origin_lookup_stores() -> (PackageStore, fir::PackageStore, PackageId, PackageId) {
    let mut fir_lowerer = qsc_lowerer::Lowerer::new();

    let mut core = compile::core();
    run_core_passes(&mut core);

    let lowering_store = fir::PackageStore::new();
    let core_fir = fir_lowerer.lower_package(
        &core.package,
        &lowering_store,
        qsc_fir::fir::PackageId::CORE,
    );
    let mut store = PackageStore::new(core);

    let library_source = indoc! {
        r#"
        namespace Library {
            operation LibraryHelper() : Unit { }
        }
        "#
    };
    let mut library_unit = compile(
        &store,
        &[],
        qsc_data_structures::source::SourceMap::new(
            [("Library.qs".into(), library_source.into())],
            None,
        ),
        qsc_data_structures::target::TargetCapabilityFlags::all(),
        qsc_data_structures::language_features::LanguageFeatures::default(),
    );
    assert!(library_unit.errors.is_empty(), "{:?}", library_unit.errors);
    let library_pass_errors = run_default_passes(store.core(), &mut library_unit, PackageType::Lib);
    assert!(library_pass_errors.is_empty(), "{library_pass_errors:?}");
    let dep_unit_id = store.insert(library_unit);
    let dep_pkg_id = map_hir_package_to_fir(dep_unit_id);
    let library_fir = fir_lowerer.lower_package(
        &store
            .get(dep_unit_id)
            .expect("package should exist")
            .package,
        &lowering_store,
        dep_pkg_id,
    );

    let user_source = indoc! {
        r#"
        namespace User {
            operation UserHelper() : Unit { }
        }
        "#
    };
    let mut user_unit = compile(
        &store,
        &[],
        qsc_data_structures::source::SourceMap::new([("User.qs".into(), user_source.into())], None),
        qsc_data_structures::target::TargetCapabilityFlags::all(),
        qsc_data_structures::language_features::LanguageFeatures::default(),
    );
    assert!(user_unit.errors.is_empty(), "{:?}", user_unit.errors);
    let user_pass_errors = run_default_passes(store.core(), &mut user_unit, PackageType::Lib);
    assert!(user_pass_errors.is_empty(), "{user_pass_errors:?}");
    let app_unit_id = store.insert(user_unit);
    let app_pkg_id = map_hir_package_to_fir(app_unit_id);
    let user_fir = fir_lowerer.lower_package(
        &store
            .get(app_unit_id)
            .expect("package should exist")
            .package,
        &lowering_store,
        app_pkg_id,
    );

    let mut fir_store = fir::PackageStore::new();
    fir_store.insert(
        map_hir_package_to_fir(qsc_hir::hir::PackageId::CORE),
        core_fir,
    );
    fir_store.insert(dep_pkg_id, library_fir);
    fir_store.insert(app_pkg_id, user_fir);

    (store, fir_store, dep_pkg_id, app_pkg_id)
}

/// Copies a named FIR callable into another package while preserving its source
/// span, matching synthesized callables that keep their original source origin.
fn clone_callable_into_package(
    fir_store: &mut fir::PackageStore,
    source_package: PackageId,
    target_package: PackageId,
    source_name: &str,
    suffix: &str,
) -> StoreItemId {
    let source_item = fir_store
        .get(source_package)
        .items
        .iter()
        .find_map(|(item_id, item)| match &item.kind {
            fir::ItemKind::Callable(decl) if decl.name.name.as_ref() == source_name => {
                Some((item_id, item.clone()))
            }
            _ => None,
        })
        .expect("expected callable in source package")
        .1;

    let target = fir_store.get_mut(target_package);
    let new_item_id = target
        .items
        .iter()
        .map(|(item_id, _)| usize::from(item_id))
        .max()
        .map_or(0, |max_id| max_id + 1)
        .into();

    let mut new_item = source_item;
    new_item.id = new_item_id;
    if let fir::ItemKind::Callable(decl) = &mut new_item.kind {
        decl.name.name = Rc::from(format!("{}{suffix}", decl.name.name));
    }
    target.items.insert(new_item_id, new_item);

    StoreItemId {
        package: target_package,
        item: new_item_id,
    }
}

/// Creates a source-location callable scope for the given FIR callable so tests
/// exercise origin resolution by package span instead of item id.
fn source_scope_for_callable(fir_store: &fir::PackageStore, callable_id: StoreItemId) -> Scope {
    let callable = fir_store.get_item(callable_id);
    let fir::ItemKind::Callable(decl) = &callable.kind else {
        panic!("expected callable item");
    };

    Scope::Callable(CallableId::Source(
        callable_id,
        PackageOffset {
            package_id: callable_id.package,
            offset: decl.span.lo,
        },
        decl.name.name.clone(),
    ))
}

#[test]
fn synthesized_callable_scope_detected_correctly() {
    let (store, mut fir_store, library_package_id, user_package_id) =
        compile_origin_lookup_stores();

    // Move one dependency callable and one user callable into the user package
    // with synthesized names while leaving their source spans intact.
    let library_clone = clone_callable_into_package(
        &mut fir_store,
        library_package_id,
        user_package_id,
        "LibraryHelper",
        "<Adj>",
    );
    let user_clone = clone_callable_into_package(
        &mut fir_store,
        user_package_id,
        user_package_id,
        "UserHelper",
        "{H}",
    );

    // Check both callable id scopes and source scopes because each path can be
    // used when deciding whether a scope is synthesized.
    let library_id_scope = Scope::Callable(CallableId::Id(library_clone, FunctorApp::default()));
    let user_id_scope = Scope::Callable(CallableId::Id(user_clone, FunctorApp::default()));
    let library_source_scope = source_scope_for_callable(&fir_store, library_clone);
    let user_source_scope = source_scope_for_callable(&fir_store, user_clone);
    let lookup = (&store, &fir_store);

    // Both clones are synthesized (no matching HIR item)
    assert!(lookup.is_synthesized_callable_scope(&library_id_scope));
    assert!(lookup.is_synthesized_callable_scope(&user_id_scope));
    assert!(lookup.is_synthesized_callable_scope(&library_source_scope));
    // The user clone with matching source span is NOT synthesized
    assert!(!lookup.is_synthesized_callable_scope(&user_source_scope));
}

#[test]
fn exceed_max_operations() {
    let mut builder = CircuitTracer::new(
        TracerConfig {
            max_operations: 2,
            max_loop_iterations: None,
            source_locations: false,
            group_by_scope: false,
            prune_classical_qubits: false,
        },
        &FakeCompilation::user_package_ids(),
    );

    builder.qubit_allocate(&[], 0);

    builder.gate(&[], "X", false, &[0], &[], None);
    builder.gate(&[], "X", false, &[0], &[], None);
    builder.gate(&[], "X", false, &[0], &[], None);

    let circuit = builder.finish(&FakeCompilation::default());

    // The current behavior is to silently truncate the circuit
    // if it exceeds the maximum allowed number of operations.
    expect![[r#"
        q_0    ── X ──── X ──
    "#]]
    .assert_eq(&circuit.to_string());
}

#[test]
fn source_locations_enabled() {
    let mut c = FakeCompilation::default();
    let mut builder = CircuitTracer::new(
        TracerConfig {
            max_operations: 10,
            max_loop_iterations: None,
            source_locations: true,
            group_by_scope: false,
            prune_classical_qubits: false,
        },
        &FakeCompilation::user_package_ids(),
    );

    builder.qubit_allocate(&[], 0);

    builder.gate(
        &[c.user_code_frame("Main", 10)],
        "X",
        false,
        &[0],
        &[],
        None,
    );

    let circuit = builder.finish(&c);

    expect![[r#"
        q_0    ─ X@user_code.qs:0:10 ─
    "#]]
    .assert_eq(&circuit.to_string());

    // Also render with the source location annotation disabled.
    expect![[r#"
        q_0    ── X ──
    "#]]
    .assert_eq(&circuit.display_no_locations().to_string());
}

#[test]
fn source_locations_disabled() {
    let mut c = FakeCompilation::default();
    let mut builder = CircuitTracer::new(
        TracerConfig {
            max_operations: 10,
            max_loop_iterations: None,
            source_locations: false,
            group_by_scope: false,
            prune_classical_qubits: false,
        },
        &FakeCompilation::user_package_ids(),
    );

    builder.qubit_allocate(&[], 0);

    builder.gate(
        &[c.user_code_frame("Main", 10)],
        "X",
        false,
        &[0],
        &[],
        None,
    );

    let circuit = builder.finish(&c);

    expect![[r#"
        q_0    ── X ──
    "#]]
    .assert_eq(&circuit.to_string());
}

#[test]
fn source_locations_multiple_user_frames() {
    let mut c = FakeCompilation::default();
    let mut builder = CircuitTracer::new(
        TracerConfig {
            max_operations: 10,
            max_loop_iterations: None,
            source_locations: true,
            group_by_scope: false,
            prune_classical_qubits: false,
        },
        &FakeCompilation::user_package_ids(),
    );

    builder.qubit_allocate(&[], 0);

    builder.gate(
        &[c.user_code_frame("Main", 10), c.user_code_frame("Main", 20)],
        "X",
        false,
        &[0],
        &[],
        None,
    );

    let circuit = builder.finish(&c);

    // Use the most current user frame for the source location.
    expect![[r#"
        q_0    ─ X@user_code.qs:0:20 ─
    "#]]
    .assert_eq(&circuit.to_string());

    // Also render with the source location annotation disabled.
    expect![[r#"
        q_0    ── X ──
    "#]]
    .assert_eq(&circuit.display_no_locations().to_string());
}

#[test]
fn source_locations_library_frames_excluded() {
    let mut c = FakeCompilation::default();
    let mut builder = CircuitTracer::new(
        TracerConfig {
            max_operations: 10,
            max_loop_iterations: None,
            source_locations: true,
            group_by_scope: false,
            prune_classical_qubits: false,
        },
        &FakeCompilation::user_package_ids(),
    );

    builder.qubit_allocate(&[], 0);
    builder.gate(
        &[c.user_code_frame("Main", 10), c.library_frame(20)],
        "X",
        false,
        &[0],
        &[],
        None,
    );

    let circuit = builder.finish(&c);

    // Most recent frame is a library frame - source
    // location should fall back to the nearest user frame.
    expect![[r#"
        q_0    ─ X@user_code.qs:0:10 ─
    "#]]
    .assert_eq(&circuit.to_string());
}

#[test]
fn source_locations_only_library_frames() {
    let mut c = FakeCompilation::default();
    let mut builder = CircuitTracer::new(
        TracerConfig {
            max_operations: 10,
            max_loop_iterations: None,
            source_locations: true,
            group_by_scope: false,
            prune_classical_qubits: false,
        },
        &FakeCompilation::user_package_ids(),
    );

    builder.qubit_allocate(&[], 0);

    builder.gate(
        &[c.library_frame(20), c.library_frame(30)],
        "X",
        false,
        &[0],
        &[],
        None,
    );

    let circuit = builder.finish(&c);

    // Only library frames, no user source to show
    expect![[r#"
        q_0    ── X ──
    "#]]
    .assert_eq(&circuit.to_string());
}

#[test]
fn source_locations_enabled_no_stack() {
    let c = FakeCompilation::default();
    let mut builder = CircuitTracer::new(
        TracerConfig {
            max_operations: 10,
            max_loop_iterations: None,
            source_locations: true,
            group_by_scope: false,
            prune_classical_qubits: false,
        },
        &FakeCompilation::user_package_ids(),
    );

    builder.qubit_allocate(&[], 0);

    builder.gate(&[], "X", false, &[0], &[], None);

    let circuit = builder.finish(&c);

    // No stack was passed, so no source location to show
    expect![[r#"
        q_0    ── X ──
    "#]]
    .assert_eq(&circuit.to_string());
}

#[test]
fn qubit_source_locations_via_stack() {
    let mut c = FakeCompilation::default();
    let mut builder = CircuitTracer::new(
        TracerConfig {
            max_operations: 10,
            max_loop_iterations: None,
            source_locations: true,
            group_by_scope: false,
            prune_classical_qubits: false,
        },
        &FakeCompilation::user_package_ids(),
    );

    builder.qubit_allocate(&[c.user_code_frame("Main", 10)], 0);

    builder.gate(&[], "X", false, &[0], &[], None);

    let circuit = builder.finish(&c);

    expect![[r#"
        q_0@user_code.qs:0:10  ── X ──
    "#]]
    .assert_eq(&circuit.to_string());
}

#[test]
fn qubit_labels_for_preallocated_qubits() {
    let mut c = FakeCompilation::default();
    let mut builder = CircuitTracer::with_qubit_input_params(
        TracerConfig {
            max_operations: 10,
            max_loop_iterations: None,
            source_locations: true,
            group_by_scope: false,
            prune_classical_qubits: false,
        },
        &FakeCompilation::user_package_ids(),
        Some((
            FakeCompilation::USER_PACKAGE_ID.into(),
            vec![QubitParam {
                dimensions: 1,
                sizes: vec![2],
                source_offset: 10,
            }],
        )),
    );

    builder.qubit_allocate(&[], 0);

    builder.gate(
        &[c.user_code_frame("Main", 20)],
        "X",
        false,
        &[0],
        &[],
        None,
    );

    let circuit = builder.finish(&c);

    expect![[r#"
        q_0@user_code.qs:0:10  ─ X@user_code.qs:0:20 ─
        q_1@user_code.qs:0:10  ───────────────────────
    "#]]
    .assert_eq(&circuit.to_string());
}

#[test]
fn measurement_target_propagated_to_group() {
    let mut c = FakeCompilation::default();
    let mut builder = CircuitTracer::new(
        TracerConfig {
            max_operations: usize::MAX,
            max_loop_iterations: None,
            source_locations: false,
            group_by_scope: true,
            prune_classical_qubits: false,
        },
        &FakeCompilation::user_package_ids(),
    );

    builder.qubit_allocate(&[], 0);

    builder.gate(&[c.user_code_frame("Main", 1)], "H", false, &[0], &[], None);

    builder.measure(&[c.user_code_frame("Main", 2)], "M", 0, &0.into());

    let circuit = builder.finish(&c);

    // Verify that there's a grouped operation, with a measurement operation
    // inside it, and that the measurement target register is also propagated
    // to the group operation.

    // Get the group

    let mut group_ops = circuit.component_grid.iter().flat_map(|col| {
        col.components.iter().filter_map(|c| {
            if let Operation::Unitary(u) = c
                && !u.children.is_empty()
            {
                Some(u)
            } else {
                None
            }
        })
    });

    let group_op = group_ops
        .next()
        .expect("expected to find grouped operation");
    assert!(
        group_ops.next().is_none(),
        "expected only one grouped operation"
    );

    // Get the measurement operation

    let mut measurement_ops = group_op.children.iter().filter_map(|col| {
        col.components.iter().find_map(|c| {
            if let Operation::Measurement(m) = c {
                Some(m)
            } else {
                None
            }
        })
    });

    let measurement_op = measurement_ops
        .next()
        .expect("expected to find measurement operation");
    assert!(
        measurement_ops.next().is_none(),
        "expected only one measurement operation"
    );

    // Now verify that the measurement qubit and result registers exist in the parent
    // group operation's targets as well.
    group_op
        .targets
        .iter()
        .find(|reg| *reg == &measurement_op.qubits[0])
        .expect("expected measurement qubit in group operation's targets");
    group_op
        .targets
        .iter()
        .find(|reg| *reg == &measurement_op.results[0])
        .expect("expected measurement result in group operation's targets");
}

/// Verifies that loop scope resolution falls back to the loop expression when a
/// condition span cannot be mapped into the source package.
#[test]
fn resolve_scope_for_loop_tolerates_out_of_range_condition_span() {
    let mut fir_lowerer = qsc_lowerer::Lowerer::new();
    let mut core = compile::core();
    run_core_passes(&mut core);
    let lowering_store = fir::PackageStore::new();
    let core_fir = fir_lowerer.lower_package(
        &core.package,
        &lowering_store,
        qsc_fir::fir::PackageId::CORE,
    );
    let mut store = PackageStore::new(core);

    let source = indoc! {
        r#"
        namespace Test {
            operation Main() : Unit {
                mutable i = 0;
                while i < 2 {
                    set i += 1;
                }
            }
        }
        "#
    };
    let mut unit = compile(
        &store,
        &[],
        qsc_data_structures::source::SourceMap::new(
            [("A.qs".into(), source.into())],
            Some("Test.Main()".into()),
        ),
        qsc_data_structures::target::TargetCapabilityFlags::all(),
        qsc_data_structures::language_features::LanguageFeatures::default(),
    );
    assert!(unit.errors.is_empty(), "{:?}", unit.errors);
    let pass_errors = run_default_passes(store.core(), &mut unit, PackageType::Lib);
    assert!(pass_errors.is_empty(), "{pass_errors:?}");
    let hir_package_id = store.insert(unit);
    let fir_package_id = map_hir_package_to_fir(hir_package_id);
    let unit_fir = fir_lowerer.lower_package(
        &store
            .get(hir_package_id)
            .expect("package should exist")
            .package,
        &lowering_store,
        fir_package_id,
    );

    let mut fir_store = fir::PackageStore::new();
    fir_store.insert(
        map_hir_package_to_fir(qsc_hir::hir::PackageId::CORE),
        core_fir,
    );
    fir_store.insert(fir_package_id, unit_fir);

    // Capture the while expression and its condition separately so only the
    // condition span is corrupted.
    let (loop_expr_id, cond_expr_id) = {
        let package = fir_store.get(fir_package_id);
        package
            .exprs
            .iter()
            .find_map(|(expr_id, expr)| {
                if let ExprKind::While(cond_expr_id, _) = expr.kind {
                    Some((expr_id, cond_expr_id))
                } else {
                    None
                }
            })
            .expect("expected while loop in lowered FIR")
    };

    // Simulate transform-produced FIR whose condition span points beyond the
    // source file while the enclosing loop span remains valid.
    let source_len = u32::try_from(source.len()).expect("source length should fit in u32");
    let cond_expr = fir_store
        .get_mut(fir_package_id)
        .exprs
        .get_mut(cond_expr_id)
        .expect("condition expr should exist");
    cond_expr.span.span.hi = source_len + 100;

    // Resolution should tolerate the bad condition span and still produce a
    // stable group name and source location from the loop expression itself.
    let scope = (&store, &fir_store).resolve_scope(
        &Scope::Loop(LoopId::Id(fir_package_id, loop_expr_id)),
        &mut Default::default(),
    );

    assert_eq!(scope.name.as_ref(), "loop: ");
    assert_eq!(
        scope.location,
        Some(PackageOffset {
            package_id: fir_package_id,
            offset: fir_store.get(fir_package_id).get_expr(loop_expr_id).span.lo,
        })
    );
}

fn compile_and_lower_test_package(
    store: &mut PackageStore,
    source_name: &str,
    source: &str,
    entry: Option<&str>,
) -> (qsc_fir::fir::PackageId, fir::Package) {
    let capabilities = qsc_data_structures::target::TargetCapabilityFlags::all();
    let mut unit = compile(
        store,
        &[],
        qsc_data_structures::source::SourceMap::new(
            [(source_name.into(), source.into())],
            entry.map(Into::into),
        ),
        capabilities,
        qsc_data_structures::language_features::LanguageFeatures::default(),
    );
    assert!(unit.errors.is_empty(), "{:?}", unit.errors);
    let pass_errors = run_default_passes(store.core(), &mut unit, PackageType::Lib);
    assert!(pass_errors.is_empty(), "{pass_errors:?}");
    let hir_package = store.insert(unit);
    let fir_package = map_hir_package_to_fir(hir_package);
    let package = qsc_lowerer::Lowerer::new().lower_package(
        &store
            .get(hir_package)
            .expect("package should exist")
            .package,
        &fir::PackageStore::new(),
        fir_package,
    );
    (fir_package, package)
}

#[test]
fn resolve_scope_for_loop_uses_condition_source_package() {
    let mut core = compile::core();
    run_core_passes(&mut core);
    let mut store = PackageStore::new(core);

    let dependency_source = indoc! {
        r#"
        namespace Dependency {
            operation Foreign() : Unit {
                mutable dependency_index = 0;
                while dependency_index < 17 {
                    set dependency_index += 1;
                }
            }
        }
        "#
    };
    let (dependency_package, dependency_fir) =
        compile_and_lower_test_package(&mut store, "Dependency.qs", dependency_source, None);

    let user_source = indoc! {
        r#"
        namespace Test {
            operation Main() : Unit {
                mutable i = 0;
                while i < 2 {
                    set i += 1;
                }
            }
        }
        "#
    };
    let (user_package, user_fir) =
        compile_and_lower_test_package(&mut store, "User.qs", user_source, Some("Test.Main()"));
    let mut fir_store = fir::PackageStore::new();
    fir_store.insert(dependency_package, dependency_fir);
    fir_store.insert(user_package, user_fir);

    let dependency_condition_span = {
        let package = fir_store.get(dependency_package);
        package
            .exprs
            .values()
            .find_map(|expr| match expr.kind {
                ExprKind::While(condition, _) => Some(package.get_expr(condition).span),
                _ => None,
            })
            .expect("expected dependency while loop")
    };
    let (user_loop, user_condition) = {
        let package = fir_store.get(user_package);
        package
            .exprs
            .iter()
            .find_map(|(expr_id, expr)| match expr.kind {
                ExprKind::While(condition, _) => Some((expr_id, condition)),
                _ => None,
            })
            .expect("expected user while loop")
    };
    assert_eq!(dependency_condition_span.package, dependency_package);
    assert_ne!(dependency_condition_span.package, user_package);
    fir_store
        .get_mut(user_package)
        .exprs
        .get_mut(user_condition)
        .expect("user condition should exist")
        .span = dependency_condition_span;

    let scope = (&store, &fir_store).resolve_scope(
        &Scope::Loop(LoopId::Id(user_package, user_loop)),
        &mut Default::default(),
    );

    assert_eq!(scope.name.as_ref(), "loop: dependency_index < 17");
    assert_eq!(
        scope.location,
        Some(PackageOffset {
            package_id: user_package,
            offset: fir_store.get(user_package).get_expr(user_loop).span.lo,
        })
    );
}

#[test]
fn source_locations_for_groups() {
    let mut c = FakeCompilation::default();
    let mut builder = CircuitTracer::new(
        TracerConfig {
            max_operations: 10,
            max_loop_iterations: None,
            source_locations: true,
            group_by_scope: true,
            prune_classical_qubits: false,
        },
        &FakeCompilation::user_package_ids(),
    );

    builder.qubit_allocate(&[], 0);

    builder.gate(
        &[c.user_code_frame("Main", 10), c.user_code_frame("Foo", 10)],
        "X",
        false,
        &[0],
        &[],
        None,
    );

    let circuit = builder.finish(&c);

    expect![[r#"
        q_0    ─ [ [Main] ─── [ [Foo@user_code.qs:0:10] ── X@user_code.qs:0:10 ─── ] ──── ] ──
    "#]]
    .assert_eq(&circuit.display_with_groups().to_string());
}

/// Traces one measurement per name on its own qubit and returns the rendered measurement gates.
fn traced_measurement_gates(names: &[&str]) -> Vec<String> {
    let c = FakeCompilation::default();
    let mut builder = CircuitTracer::new(
        TracerConfig {
            max_operations: usize::MAX,
            max_loop_iterations: None,
            source_locations: false,
            group_by_scope: false,
            prune_classical_qubits: false,
        },
        &FakeCompilation::user_package_ids(),
    );

    for (id, name) in names.iter().enumerate() {
        builder.qubit_allocate(&[], id);
        builder.measure(&[], name, id, &id.into());
    }

    builder
        .finish(&c)
        .component_grid
        .iter()
        .flat_map(|column| &column.components)
        .filter_map(|operation| match operation {
            Operation::Measurement(measurement) => Some(measurement.gate.clone()),
            Operation::Unitary(_) | Operation::Ket(_) => None,
        })
        .collect()
}

#[test]
fn mx_my_mz_name_is_preserved() {
    assert_eq!(
        traced_measurement_gates(&["MX", "MY", "MZ"]),
        ["MX", "MY", "MZ"]
    );
}

#[test]
fn z_measurements_stay_m_without_other_bases() {
    assert_eq!(traced_measurement_gates(&["M"]), ["M"]);
    assert_eq!(traced_measurement_gates(&["MResetZ"]), ["M"]);
}

#[test]
fn z_measurements_labeled_mz_with_other_bases() {
    assert_eq!(traced_measurement_gates(&["MX", "M"]), ["MX", "MZ"]);
    assert_eq!(traced_measurement_gates(&["MY", "MResetZ"]), ["MY", "MZ"]);
}

/// Traces `M` on qubit 0 followed by each joint measurement in `names_qubits` (qubits in operand
/// order), over `num_qubits` allocated qubits, and returns the finished circuit.
fn traced_joint_measurement(names_qubits: &[(&str, Vec<usize>)], num_qubits: usize) -> Circuit {
    let c = FakeCompilation::default();
    let mut builder = CircuitTracer::new(
        TracerConfig {
            max_operations: usize::MAX,
            max_loop_iterations: None,
            source_locations: false,
            group_by_scope: false,
            prune_classical_qubits: false,
        },
        &FakeCompilation::user_package_ids(),
    );
    for q in 0..num_qubits {
        builder.qubit_allocate(&[], q);
    }
    for (result, (name, qubits)) in (1..).zip(names_qubits) {
        if *name == "M" || *name == "MZ" {
            builder.measure(&[], name, qubits[0], &result.into());
            continue;
        }
        builder.measure_joint(&[], name, qubits[0], qubits[1], &result.into());
    }
    builder.finish(&c)
}

/// Returns the joint (two-qubit) measurements in `circuit`, in column order.
fn joint_measurements(circuit: &Circuit) -> Vec<&Measurement> {
    circuit
        .component_grid
        .iter()
        .flat_map(|column| &column.components)
        .filter_map(|operation| match operation {
            Operation::Measurement(m) if m.qubits.len() == 2 => Some(m),
            _ => None,
        })
        .collect()
}

#[test]
fn joint_measurement_is_one_operation_with_both_qubits_and_one_result() {
    let circuit = traced_joint_measurement(&[("MZY", vec![0, 1])], 2);
    let measurements = joint_measurements(&circuit);

    assert_eq!(measurements.len(), 1,);
    assert_eq!(measurements[0].gate, "MZY");
    assert_eq!(
        measurements[0].qubits,
        [Register::quantum(0), Register::quantum(1)]
    );
    assert_eq!(measurements[0].results, [Register::classical(1, 0)]);

    expect![[r#"
        q_0    ─ MZY ─
                  │
        q_1    ─ MZY ─
                  ╘═══
    "#]]
    .assert_eq(&circuit.to_string());
}

#[test]
fn joint_measurement_keeps_operand_order_and_links_result_to_lower_wire() {
    let circuit = traced_joint_measurement(&[("MYY", vec![0, 1]), ("MXX", vec![2, 0])], 3);
    let measurements = joint_measurements(&circuit);
    assert_eq!(measurements.len(), 2);
    let mxx = measurements[1];

    // Qubits stay in operand order, since the order defines which basis acts on which qubit.
    assert_eq!(mxx.qubits, [Register::quantum(2), Register::quantum(0)]);
    // The result wire hangs off the bottom measured wire, whatever the operand order.
    assert_eq!(mxx.results, [Register::classical(2, 0)]);
    assert_eq!(
        circuit
            .qubits
            .iter()
            .map(|q| q.num_results)
            .collect::<Vec<_>>(),
        [0, 1, 1]
    );

    expect![[r#"
        q_0    ─ MYY ── MXX ─
                  │      │
        q_1    ─ MYY ────┼───
                  ╘══════╪═══
        q_2    ──────── MXX ─
                         ╘═══
    "#]]
    .assert_eq(&circuit.to_string());
}

#[test]
fn joint_measurement_labels_z_measurements_mz() {
    let circuit = traced_joint_measurement(
        &[
            ("M", vec![0]),
            ("MZZ", vec![0, 1]),
            ("MZY", vec![1, 0]),
            ("MYY", vec![0, 1]),
            ("MXX", vec![1, 0]),
            ("MZ", vec![1]),
        ],
        2,
    );
    let gates: Vec<_> = circuit
        .component_grid
        .iter()
        .flat_map(|column| &column.components)
        .map(Operation::gate)
        .collect();
    assert_eq!(gates, ["MZ", "MZZ", "MZY", "MYY", "MXX", "MZ"]);
}
