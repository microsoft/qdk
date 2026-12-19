// Copyright (c) Microsoft Corporation.
// Licensed under the MIT License.

//! Analysis phase of the defunctionalization pass.
//!
//! Discovers callable-typed parameters in higher-order functions, collects
//! call sites where those HOFs are invoked with concrete callable arguments,
//! and resolves each argument to a [`ConcreteCallable`].
//!
//! # Responsibilities
//!
//! - Discover arrow-typed callable parameters on reachable declarations
//!   (via [`find_callable_params`] / [`extract_arrow_params_from_ty`]).
//! - Collect direct and HOF call sites (via [`collect_call_sites`] /
//!   [`inspect_call_expr`] / [`inspect_direct_call_expr`]).
//! - Resolve callee expressions to concrete callables using flow-sensitive
//!   reaching definitions, closure captures, functor applications, indexed
//!   array elements, struct field accesses, and callable returns. Cross-package
//!   return tracing retains global identities but declines foreign closures
//!   (via [`resolve_callee`] and its helpers).
//! - Build per-callable lattice snapshots for diagnostics and tests (via
//!   [`build_callable_flow_state`] / [`analyze_spec_flow`]).
//!
//! The defunctionalization pre-pass runs before this phase and owns callable
//! local promotion plus identity-closure peephole rewrites.

use super::rewrite::{ConsumptionSite, EvaluationDisposition, consumed_callable_expr_disposition};
use super::types::{
    AnalysisResult, CallSite, CallableParam, CalleeLattice, CaptureScope, CaptureSubstitution,
    CapturedVar, ConcreteCallable, DirectCallSite, LatticeStates, ScopedLocal, UdtMetadata,
    compose_functors, peel_body_functors,
};
use crate::fir_builder::functored_specs;
use crate::walk_utils::{
    collect_total_foreign_callables, expr_is_safe_to_discard,
    expr_is_safe_to_discard_with_total_foreign,
};
use qsc_data_structures::functors::FunctorApp;
use qsc_data_structures::span::Span;
use qsc_fir::fir::{
    BinOp, Block, BlockId, CallableImpl, CallableKind, Expr, ExprId, ExprKind, Field, FieldAssign,
    FieldPath, Global, ItemId, ItemKind, Lit, LocalItemId, LocalVarId, Mutability, Package,
    PackageId, PackageLookup, PackageStore, Pat, PatId, PatKind, Res, SpecImpl, Stmt, StmtId,
    StmtKind, StoreExprId, StoreItemId, StringComponent, UnOp,
};
use qsc_fir::ty::{Prim, Ty};
use qsc_fir::visit::{self, Visitor};
use rustc_hash::{FxHashMap, FxHashSet};
use std::rc::Rc;

/// Combined local variable state for the analysis phase.
///
/// `callable` holds flow-sensitive reaching-definitions for callable-typed
/// locals (both mutable and immutable). `exprs` holds raw `ExprId` bindings for all immutable locals,
/// supporting struct field resolution and type look-ups.
/// `condition_substitutions` maps each higher-order-function parameter local to
/// the caller-scope argument expression bound at the call site, so an `if` guard
/// that reads a forwarded parameter can be folded to a literal or remapped to
/// its caller-scope value when reconstructing branch dispatch.
#[derive(Clone, Default)]
pub(super) struct LocalState {
    udt_metadata: Rc<UdtMetadata>,
    owner: CaptureScope,
    clone_items: Rc<FxHashSet<StoreItemId>>,
    callable: FxHashMap<LocalVarId, CalleeLattice>,
    /// A single reaching source for recovering indexed dispatch. Divergent
    /// sources at control-flow joins must not select either branch's index.
    callable_sources: FxHashMap<LocalVarId, ExprId>,
    /// Whole initializers of projected bindings, for invalidation only.
    /// Dispatch still follows the binding's field path, not this aggregate.
    projected_sources: FxHashMap<LocalVarId, ExprId>,
    /// Occurrence-local values already evaluated before later call operands.
    evaluated_callables: FxHashMap<ExprId, CalleeLattice>,
    /// Reaching source paired with each occurrence-local callable value.
    evaluated_callable_sources: FxHashMap<ExprId, ExprId>,
    evaluated_selections: FxHashMap<ExprId, bool>,
    exprs: FxHashMap<LocalVarId, ExprId>,
    condition_substitutions: FxHashMap<LocalVarId, ExprId>,
    /// Producer bodies currently being traced, including through local bindings.
    active_returns: Rc<FxHashSet<StoreItemId>>,
    /// Bindings visible at the current program point. Unlike `exprs`, this is
    /// restored when analysis leaves a lexical block.
    visible_bindings: FxHashSet<LocalVarId>,
    /// Mutable bindings visible at the current program point.
    mutable_bindings: FxHashSet<LocalVarId>,
    /// Types of the enclosing callable's capturable variable bindings
    /// (parameters and immutable `let` bindings), keyed by `LocalVarId`.
    /// `LocalVarId`s are scoped per callable and collide freely across
    /// callables in the same package, so a captured variable's type must be
    /// resolved against this per-callable map rather than a package-wide
    /// pattern scan. This map also identifies stable bindings when deciding
    /// whether a capture expression can be replayed at a later call site.
    /// Mutable locals may still exist and are tracked for flow in `callable`;
    /// they are simply never recorded here because a closure can never capture
    /// one.
    closure_capturable_var_types: FxHashMap<LocalVarId, Ty>,
}

/// Maximum recursion depth when resolving callee expressions to prevent
/// infinite loops from unexpected circular references.
const MAX_RESOLVE_DEPTH: usize = 32;

fn normalize_index(length: usize, index: i64) -> Option<usize> {
    if index >= 0 {
        usize::try_from(index).ok().filter(|&index| index < length)
    } else {
        let from_end = usize::try_from(index.unsigned_abs()).ok()?;
        length.checked_sub(from_end)
    }
}

/// Runs the analysis phase: finds callable parameters and collects call sites.
///
/// `previous_direct_call_sites` contains all direct call sites from the prior
/// iteration. Lifted-lambda calls use it to recover occurrence-local capture
/// operands after their closure callees have been rewritten to lifted items.
///
/// `total_foreign` names the callables outside `package_id` that are known
/// side-effect free and total. It reaches the argument-position disposition
/// check in [`record_hof_call_sites`], where it keeps a pure cross-package
/// factory from being mistaken for an observable producer.
pub(super) fn analyze(
    store: &mut PackageStore,
    package_id: PackageId,
    reachable: &FxHashSet<StoreItemId>,
    specialized_items: &FxHashSet<StoreItemId>,
    collapsed_spans: &FxHashMap<ExprId, Span>,
    previous_direct_call_sites: &[DirectCallSite],
    total_foreign: &FxHashSet<ItemId>,
) -> AnalysisResult {
    let udt_metadata = Rc::new(UdtMetadata::new(store));
    let hof_params = find_callable_params(store, reachable, &udt_metadata);
    let CollectedCallSites {
        call_sites,
        direct_call_sites,
        unresolved_direct_call_sites,
        lattice_states,
    } = collect_call_sites(
        &udt_metadata,
        store,
        package_id,
        reachable,
        specialized_items,
        &hof_params,
        collapsed_spans,
        previous_direct_call_sites,
        total_foreign,
    );
    AnalysisResult {
        udt_metadata,
        callable_params: hof_params.into_values().flatten().collect(),
        call_sites,
        direct_call_sites,
        unresolved_direct_call_sites,
        lattice_states,
    }
}

/// Scans all reachable callables (including cross-package ones like the
/// standard library) and returns a map from each HOF's `StoreItemId` to the
/// list of its arrow-typed parameters.
fn find_callable_params(
    store: &PackageStore,
    reachable: &FxHashSet<StoreItemId>,
    udt_metadata: &UdtMetadata,
) -> FxHashMap<StoreItemId, Vec<CallableParam>> {
    let mut result: FxHashMap<StoreItemId, Vec<CallableParam>> = FxHashMap::default();

    for &store_id in reachable {
        let pkg = store.get(store_id.package);
        let item = pkg.get_item(store_id.item);
        if let ItemKind::Callable(decl) = &item.kind {
            // An intrinsic callable has no body for the pass to rewrite, so its
            // callable parameters can never be invoked in a way that could be
            // specialized. Treating one as a higher-order function and dropping
            // the parameter would corrupt intrinsics that consume the argument
            // as data rather than invoking it (for example `Length`, whose
            // element type can monomorphize to a callable array): the parameter
            // would be removed from the signature while call sites still pass
            // the argument. Skip intrinsics so their callable arguments survive
            // unchanged.
            if matches!(decl.implementation, CallableImpl::Intrinsic) {
                continue;
            }
            let params = extract_arrow_params(udt_metadata, pkg, store_id, decl.input);
            if !params.is_empty() {
                result.insert(store_id, params);
            }
        }
    }

    result
}

/// Extracts arrow-typed parameters from a callable's input pattern.
fn extract_arrow_params(
    udt_metadata: &UdtMetadata,
    pkg: &Package,
    callable_id: StoreItemId,
    input_pat_id: qsc_fir::fir::PatId,
) -> Vec<CallableParam> {
    let pat = pkg.get_pat(input_pat_id);
    let mut params = Vec::new();
    let hof_input_is_tuple = matches!(pat.kind, PatKind::Tuple(_));

    match &pat.kind {
        PatKind::Tuple(sub_pats) => {
            for (index, &sub_pat_id) in sub_pats.iter().enumerate() {
                let sub_pat = pkg.get_pat(sub_pat_id);
                if let PatKind::Bind(ident) = &sub_pat.kind {
                    let mut field_path = Vec::new();
                    let context = ArrowParamExtraction {
                        udt_metadata,
                        callable_id,
                        param_pat_id: sub_pat_id,
                        param_var: ident.id,
                        top_level_param: index,
                        hof_input_is_tuple,
                    };
                    extract_arrow_params_from_ty(
                        &context,
                        &sub_pat.ty,
                        &mut field_path,
                        &mut params,
                    );
                }
            }
        }
        PatKind::Bind(ident) => {
            let mut field_path = Vec::new();
            let context = ArrowParamExtraction {
                udt_metadata,
                callable_id,
                param_pat_id: input_pat_id,
                param_var: ident.id,
                top_level_param: 0,
                hof_input_is_tuple,
            };
            extract_arrow_params_from_ty(&context, &pat.ty, &mut field_path, &mut params);
        }
        PatKind::Discard => {}
    }

    params
}

/// Carries the invariant metadata needed while extracting callable parameters.
struct ArrowParamExtraction<'a> {
    udt_metadata: &'a UdtMetadata,
    callable_id: StoreItemId,
    param_pat_id: PatId,
    param_var: LocalVarId,
    top_level_param: usize,
    hof_input_is_tuple: bool,
}

/// Recursively descends into the structural layers of a callable parameter
/// type and records arrow leaves and arrays of arrows as `CallableParam`s.
///
/// UDTs are expanded to their pure type so callable fields inside nested
/// newtypes are treated the same way as tuple fields.
///
/// Unguarded UDT recursion; terminates only because the frontend rejects cyclic UDTs.
fn extract_arrow_params_from_ty(
    context: &ArrowParamExtraction<'_>,
    param_ty: &Ty,
    field_path: &mut Vec<usize>,
    params: &mut Vec<CallableParam>,
) {
    match param_ty {
        Ty::Arrow(_) => params.push(CallableParam::new(
            context.callable_id,
            context.param_pat_id,
            context.top_level_param,
            field_path.clone(),
            context.param_var,
            param_ty.clone(),
            context.hof_input_is_tuple,
        )),
        Ty::Tuple(items) => {
            for (index, item_ty) in items.iter().enumerate() {
                field_path.push(index);
                extract_arrow_params_from_ty(context, item_ty, field_path, params);
                field_path.pop();
            }
        }
        Ty::Array(item_ty) if matches!(item_ty.as_ref(), Ty::Arrow(_)) => {
            params.push(CallableParam::new(
                context.callable_id,
                context.param_pat_id,
                context.top_level_param,
                field_path.clone(),
                context.param_var,
                param_ty.clone(),
                context.hof_input_is_tuple,
            ));
        }
        Ty::Udt(Res::Item(item_id)) => {
            let Some(pure) = context.udt_metadata.pure_ty(*item_id) else {
                return;
            };
            extract_arrow_params_from_ty(context, pure, field_path, params);
        }
        _ => {}
    }
}

/// Mutable context threaded through the ordered flow walk so each call site is
/// recorded against the running [`LocalState`] as of its evaluation point.
struct CallRecorder<'a> {
    hof_params: &'a FxHashMap<StoreItemId, Vec<CallableParam>>,
    call_sites: &'a mut Vec<CallSite>,
    direct_call_sites: &'a mut Vec<DirectCallSite>,
    /// Calls with unresolved callees or inadmissible captures, recorded so the
    /// driver can emit a call-site `DynamicCallable` diagnostic.
    unresolved_direct_call_sites: &'a mut Vec<StoreExprId>,
    /// Spans of lambda bodies discarded by the identity-closure peephole,
    /// keyed by the collapsed init-expr node, stamped onto surviving direct
    /// calls so circuit instructions point at the original lambda body.
    collapsed_spans: &'a FxHashMap<ExprId, Span>,
    /// All direct call sites from the prior fixpoint iteration, retained to
    /// recover capture operands for rewritten lifted-lambda calls.
    previous_direct_call_sites: &'a [DirectCallSite],
    /// Whether direct-call analysis accepts all callee expression shapes.
    /// Foreign bodies admit only closure, local, field-projection, and
    /// previously rewritten lifted-lambda callees. Ordinary literal item calls
    /// need no direct-call record in either case.
    record_direct_calls: bool,
    /// Callables outside the package being rewritten that are known
    /// side-effect free and total, used by the argument-position disposition
    /// check in [`record_hof_call_sites`].
    total_foreign: &'a FxHashSet<ItemId>,
}

struct CollectedCallSites {
    call_sites: Vec<CallSite>,
    direct_call_sites: Vec<DirectCallSite>,
    unresolved_direct_call_sites: Vec<StoreExprId>,
    lattice_states: LatticeStates,
}

/// Walks the bodies of all reachable callables across every reachable package
/// and collects call sites where a HOF is invoked with a concrete callable
/// argument. Non-HOF callee expressions are also analyzed for direct rewriting.
/// Foreign bodies restrict that analysis to closure, local, field-projection,
/// and previously rewritten lifted-lambda callees.
#[allow(clippy::too_many_arguments, clippy::too_many_lines)]
fn collect_call_sites(
    udt_metadata: &Rc<UdtMetadata>,
    store: &PackageStore,
    package_id: PackageId,
    reachable: &FxHashSet<StoreItemId>,
    specialized_items: &FxHashSet<StoreItemId>,
    hof_params: &FxHashMap<StoreItemId, Vec<CallableParam>>,
    collapsed_spans: &FxHashMap<ExprId, Span>,
    previous_direct_call_sites: &[DirectCallSite],
    total_foreign: &FxHashSet<ItemId>,
) -> CollectedCallSites {
    let package = store.get(package_id);
    let mut call_sites = Vec::new();
    let mut direct_call_sites = Vec::new();
    let mut unresolved_direct_call_sites = Vec::new();
    let mut lattice_states: LatticeStates = FxHashMap::default();
    let clone_items = Rc::new(specialized_items.clone());
    let foreign_collapsed_spans = FxHashMap::default();

    for &store_id in reachable {
        let body_pkg_id = store_id.package;
        let body_pkg = store.get(body_pkg_id);
        let item = body_pkg.get_item(store_id.item);
        if let ItemKind::Callable(decl) = &item.kind {
            // Foreign bodies restrict callee shapes; entry-package bodies also
            // analyze computed callees such as blocks and conditionals.
            let record_direct_calls = body_pkg_id == package_id;
            // Record call sites inline against the running state produced by the
            // ordered flow walk, so each call resolves against its own program
            // point rather than the callable's final whole-body state.
            let mut recorder = CallRecorder {
                hof_params,
                call_sites: &mut call_sites,
                direct_call_sites: &mut direct_call_sites,
                unresolved_direct_call_sites: &mut unresolved_direct_call_sites,
                collapsed_spans: if body_pkg_id == package_id {
                    collapsed_spans
                } else {
                    &foreign_collapsed_spans
                },
                previous_direct_call_sites,
                record_direct_calls,
                total_foreign,
            };
            let locals = build_callable_flow_state(
                Rc::clone(udt_metadata),
                body_pkg,
                store,
                &decl.implementation,
                decl.input,
                if specialized_items.contains(&store_id) {
                    CaptureScope::CloneScope(store_id.item)
                } else {
                    CaptureScope::Callable(store_id.item)
                },
                Rc::clone(&clone_items),
                body_pkg_id,
                Some(&mut recorder),
            );

            // Capture non-Bottom lattice entries for the entry package only,
            // keyed by LocalItemId. Foreign bodies are not snapshotted to avoid
            // cross-package key collisions in this diagnostic-only map.
            if body_pkg_id == package_id {
                let mut entries: Vec<(LocalVarId, CalleeLattice)> = locals
                    .callable
                    .iter()
                    .filter(|(_, lat)| !matches!(lat, CalleeLattice::Bottom))
                    .map(|(var, lat)| (*var, lat.clone()))
                    .collect();
                entries.sort_by_key(|(var, _)| *var);
                if !entries.is_empty() {
                    lattice_states.insert(store_id.item, entries);
                }
            }
        }
    }

    if let Some(entry_expr_id) = package.entry {
        let mut locals = LocalState {
            udt_metadata: Rc::clone(udt_metadata),
            owner: CaptureScope::Entry,
            clone_items,
            callable: FxHashMap::default(),
            callable_sources: FxHashMap::default(),
            projected_sources: FxHashMap::default(),
            evaluated_callables: FxHashMap::default(),
            evaluated_callable_sources: FxHashMap::default(),
            evaluated_selections: FxHashMap::default(),
            exprs: FxHashMap::default(),
            condition_substitutions: FxHashMap::default(),
            active_returns: Rc::default(),
            visible_bindings: FxHashSet::default(),
            mutable_bindings: FxHashSet::default(),
            closure_capturable_var_types: FxHashMap::default(),
        };
        let mut recorder = CallRecorder {
            hof_params,
            call_sites: &mut call_sites,
            direct_call_sites: &mut direct_call_sites,
            unresolved_direct_call_sites: &mut unresolved_direct_call_sites,
            collapsed_spans,
            previous_direct_call_sites,
            record_direct_calls: true,
            total_foreign,
        };
        analyze_expr_flow(
            package,
            store,
            entry_expr_id,
            &mut locals,
            package_id,
            Some(&mut recorder),
        );
    }

    CollectedCallSites {
        call_sites,
        direct_call_sites,
        unresolved_direct_call_sites,
        lattice_states,
    }
}

/// Returns whether every capture operand a rewrite would splice for `callable`
/// has an admissible owner and stable local bindings at the call site.
///
/// A capture that carries its own initializer expression is materialized from
/// that expression, so only a bare capture variable has to be in scope. The
/// value of a closure can be known interprocedurally, through a parameter of
/// the enclosing callable, while its captured locals stay behind in the caller;
/// splicing them here would emit references no scope binds.
///
/// This checks scope and binding stability, not expression purity or the
/// preservation of evaluation timing.
fn closure_captures_can_be_replayed(
    pkg: &Package,
    callable: &ConcreteCallable,
    locals: &LocalState,
) -> bool {
    let ConcreteCallable::Closure { captures, .. } = callable else {
        return true;
    };
    captures_can_be_replayed(pkg, captures, locals)
}

fn captures_can_be_replayed(pkg: &Package, captures: &[CapturedVar], locals: &LocalState) -> bool {
    if captures.is_empty() {
        return true;
    }
    // A factory snapshots its operands when called. Replaying a mutable caller
    // local at the eventual invocation could observe a different value. Leave
    // those closures intact for downstream evaluation rather than reconstructing
    // their environments from reads that are merely in scope, not stable.
    let stable_bindings: FxHashSet<_> = locals
        .visible_bindings
        .iter()
        .filter(|var| locals.closure_capturable_var_types.contains_key(var))
        .copied()
        .collect();
    captures.iter().all(|capture| {
        if capture.local.scope != locals.owner {
            return false;
        }
        capture.expr.map_or_else(
            || stable_bindings.contains(&capture.local.var),
            |expr| {
                capture_expr_is_in_scope(pkg, expr, &stable_bindings, &capture.caller_substitutions)
            },
        )
    })
}

fn capture_expr_is_in_scope(
    pkg: &Package,
    expr_id: ExprId,
    visible_bindings: &FxHashSet<LocalVarId>,
    substitutions: &[CaptureSubstitution],
) -> bool {
    if substitutions.iter().any(|substitution| {
        !capture_expr_is_in_scope(
            pkg,
            substitution.expr,
            visible_bindings,
            &substitution.substitutions,
        )
    }) {
        return false;
    }
    let mut bound = visible_bindings.clone();
    bound.extend(substitutions.iter().map(|substitution| substitution.local));
    expr_is_in_scope(pkg, expr_id, &bound)
}

fn expr_is_in_scope(pkg: &Package, expr_id: ExprId, bound: &FxHashSet<LocalVarId>) -> bool {
    let mut checker = CaptureExprScopeChecker {
        package: pkg,
        bound: bound.clone(),
        valid: true,
    };
    checker.visit_expr(expr_id);
    checker.valid
}

/// A dispatch guard must remain in scope and safe to evaluate again without
/// duplicating an effect or failure.
fn guards_can_be_replayed(
    pkg: &Package,
    candidates: &[(ConcreteCallable, Vec<ExprId>)],
    locals: &LocalState,
    total_foreign: &FxHashSet<ItemId>,
) -> bool {
    candidates.iter().all(|(_, guards)| {
        guards.iter().all(|&guard| {
            expr_is_in_scope(pkg, guard, &locals.visible_bindings)
                && expr_is_safe_to_discard_with_total_foreign(pkg, pkg.id, guard, total_foreign)
        })
    })
}

struct CaptureExprScopeChecker<'a> {
    package: &'a Package,
    bound: FxHashSet<LocalVarId>,
    valid: bool,
}

impl<'a> Visitor<'a> for CaptureExprScopeChecker<'a> {
    fn visit_block(&mut self, id: BlockId) {
        let outer_bound = self.bound.clone();
        visit::walk_block(self, id);
        self.bound = outer_bound;
    }

    fn visit_stmt(&mut self, id: StmtId) {
        if let StmtKind::Local(_, pat, expr) = self.package.get_stmt(id).kind {
            self.visit_expr(expr);
            collect_pat_local_bindings(self.package, pat, &mut self.bound);
        } else {
            visit::walk_stmt(self, id);
        }
    }

    fn visit_expr(&mut self, id: ExprId) {
        if !self.valid {
            return;
        }
        match &self.package.get_expr(id).kind {
            ExprKind::Var(Res::Local(var), _) if !self.bound.contains(var) => {
                self.valid = false;
                return;
            }
            ExprKind::Closure(captures, _)
                if captures.iter().any(|var| !self.bound.contains(var)) =>
            {
                self.valid = false;
                return;
            }
            _ => {}
        }
        visit::walk_expr(self, id);
    }

    fn get_block(&self, id: BlockId) -> &'a Block {
        self.package.get_block(id)
    }

    fn get_expr(&self, id: ExprId) -> &'a Expr {
        self.package.get_expr(id)
    }

    fn get_pat(&self, id: PatId) -> &'a Pat {
        self.package.get_pat(id)
    }

    fn get_stmt(&self, id: StmtId) -> &'a Stmt {
        self.package.get_stmt(id)
    }
}

/// Inspects a single expression for HOF call-site patterns.
#[allow(clippy::too_many_arguments)]
fn inspect_call_expr(
    store: &PackageStore,
    pkg: &Package,
    expr_id: ExprId,
    expr: &qsc_fir::fir::Expr,
    hof_params: &FxHashMap<StoreItemId, Vec<CallableParam>>,
    locals: &LocalState,
    call_sites: &mut Vec<CallSite>,
    direct_call_sites: &mut Vec<DirectCallSite>,
    unresolved_direct_call_sites: &mut Vec<StoreExprId>,
    package_id: PackageId,
    collapsed_spans: &FxHashMap<ExprId, Span>,
    previous_direct_call_sites: &[DirectCallSite],
    record_direct_calls: bool,
    total_foreign: &FxHashSet<ItemId>,
) {
    let ExprKind::Call(callee_expr_id, args_expr_id) = &expr.kind else {
        return;
    };

    if expr_contains_hole(pkg, *args_expr_id) {
        return;
    }

    if let Some((hof_store_id, hof_functor, hof_callable_params)) =
        resolve_hof_callee(pkg, *callee_expr_id, hof_params)
    {
        record_hof_call_sites(
            store,
            pkg,
            expr_id,
            *args_expr_id,
            locals,
            hof_store_id,
            hof_functor,
            hof_callable_params,
            call_sites,
            package_id,
            total_foreign,
        );

        return;
    }

    // Reaching here means the call is a plain direct call, not a HOF call site
    // (the HOF branch above already returned). Decide whether to record it.
    //
    // `record_direct_calls` is `false` for *foreign* bodies — callables owned
    // by a package other than the entry package. Such bodies are walked only to
    // discover closures they thread into a HOF; their own already-direct calls
    // are deliberately skipped, since recording every one would drag the entire
    // standard-library call graph in as spurious direct call sites (see
    // `CallRecorder::record_direct_calls`).
    //
    // Closure, local, and field-projection callees still need analysis there.
    // Previously rewritten lifted-lambda calls are retained too, because their
    // occurrence-local capture operands must survive subsequent iterations.
    // Peel functor wrappers before applying this shape filter.
    if !record_direct_calls {
        let (base_id, _) = peel_body_functors(pkg, *callee_expr_id);
        if !matches!(
            pkg.get_expr(base_id).kind,
            ExprKind::Closure(_, _) | ExprKind::Var(Res::Local(_), _) | ExprKind::Field(_, _)
        ) && !is_preserved_direct_lifted_lambda_call(
            store,
            pkg,
            expr_id,
            package_id,
            base_id,
            previous_direct_call_sites,
        ) {
            return;
        }
    }

    inspect_direct_call_expr(
        store,
        pkg,
        expr_id,
        *callee_expr_id,
        locals,
        hof_params,
        direct_call_sites,
        unresolved_direct_call_sites,
        package_id,
        collapsed_spans,
        previous_direct_call_sites,
        total_foreign,
    );
}

/// Returns whether `item_id` names a lifted lambda callable.
///
/// An interpreter line that failed validation leaves its callees resolving to
/// items the store never received, so a missing item answers `false` instead of
/// panicking on lookup.
fn is_lifted_lambda_item(store: &PackageStore, item_id: ItemId) -> bool {
    matches!(
        store.get(item_id.package).get_global(item_id.item),
        Some(Global::Callable(decl)) if decl.name.name.starts_with(".lambda")
    )
}

/// Returns whether a previously rewritten closure call is now a literal lifted
/// lambda item. Foreign bodies otherwise skip direct item calls, but this
/// occurrence needs its retained operands reattached.
fn is_preserved_direct_lifted_lambda_call(
    store: &PackageStore,
    pkg: &Package,
    call_expr_id: ExprId,
    package_id: PackageId,
    callee_expr_id: ExprId,
    previous_direct_call_sites: &[DirectCallSite],
) -> bool {
    let ExprKind::Var(Res::Item(item_id), _) = pkg.get_expr(callee_expr_id).kind else {
        return false;
    };
    is_lifted_lambda_item(store, item_id)
        && previous_direct_call_sites.iter().any(|site| {
            if site.call_expr_id != call_expr_id || site.call_pkg_id != package_id {
                return false;
            }
            match &site.callable {
                ConcreteCallable::Closure { target, .. } => *target == item_id.item,
                ConcreteCallable::Global {
                    item_id: prior_item_id,
                    ..
                } => *prior_item_id == item_id,
                ConcreteCallable::Dynamic => false,
            }
        })
}

/// Records a [`CallSite`] for every arrow parameter of a resolved HOF callee.
///
/// For each callable parameter of the HOF, the argument at the parameter's
/// input path is resolved to its reaching-definitions lattice: a single
/// concrete callable yields one unconditional call site, a `Multi` lattice
/// yields one conditioned call site per candidate (the branch-split set), and a
/// dynamic or bottom lattice yields a dynamic call site for downstream
/// capability analysis and partial evaluation.
///
/// Specializing a call site deletes the callable argument expression from the
/// call. The shared argument builder and branch-dispatch builders rely on
/// this admission check when removing callable slots. Otherwise an argument
/// whose evaluation is observable could be dropped silently. The
/// disposition decision in [`super::rewrite::consumed_callable_expr_disposition`]
/// is therefore applied here, once, before the call site is accepted: an
/// argument classified [`EvaluationDisposition::Retained`] is declined to
/// `ConcreteCallable::Dynamic`, the pass's established "cannot specialize"
/// signal, which keeps the original dynamic dispatch for downstream resolution
/// instead of deleting observable evaluation.
#[allow(clippy::too_many_arguments, clippy::too_many_lines)]
fn record_hof_call_sites(
    store: &PackageStore,
    pkg: &Package,
    expr_id: ExprId,
    args_expr_id: ExprId,
    locals: &LocalState,
    hof_store_id: StoreItemId,
    hof_functor: FunctorApp,
    hof_callable_params: &[CallableParam],
    call_sites: &mut Vec<CallSite>,
    package_id: PackageId,
    total_foreign: &FxHashSet<ItemId>,
) {
    let uses_tuple_input = hof_uses_tuple_input_pattern(store, hof_store_id);
    for cp in hof_callable_params {
        let input_path = super::build_param_input_path(uses_tuple_input, cp, hof_functor);
        let resolved_arg_id = extract_arg_at_path(pkg, store, args_expr_id, &input_path);
        let dispatch_source = locals
            .evaluated_callable_sources
            .get(&resolved_arg_id)
            .copied();
        let allow_scoped_capture_exprs = matches!(
            pkg.get_expr(resolved_arg_id).kind,
            ExprKind::Block(_) | ExprKind::If(_, _, _)
        );
        let resolved = if consumed_callable_expr_disposition(
            pkg,
            package_id,
            resolved_arg_id,
            ConsumptionSite::Argument,
            total_foreign,
        ) == EvaluationDisposition::Retained
        {
            // Rewriting would delete this expression outright, and its
            // evaluation is observable with nothing to reproduce it. Decline.
            CalleeLattice::Dynamic
        } else if let Some(evaluated) = locals.evaluated_callables.get(&resolved_arg_id) {
            evaluated.clone()
        } else {
            resolve_callee_at_path(
                pkg,
                store,
                locals,
                args_expr_id,
                &input_path,
                0,
                allow_scoped_capture_exprs,
                &FxHashSet::default(),
                package_id,
            )
        };
        let mut record_dynamic_call_site = || {
            call_sites.push(CallSite {
                call_expr_id: expr_id,
                call_pkg_id: package_id,
                hof_item_id: ItemId {
                    package: hof_store_id.package,
                    item: hof_store_id.item,
                },
                top_level_param: cp.top_level_param,
                field_path: cp.field_path.clone(),
                hof_input_is_tuple: cp.hof_input_is_tuple,
                callable_arg: ConcreteCallable::Dynamic,
                arg_expr_id: resolved_arg_id,
                dispatch_source,
                condition: vec![],
            });
        };
        if !cp.field_path.is_empty()
            && matches!(cp.param_ty, Ty::Array(_))
            && matches!(
                store.get(hof_store_id.package).get_global(hof_store_id.item),
                Some(Global::Callable(decl)) if super::ty_contains_arrow(&decl.output)
            )
        {
            // A captured aggregate needs its whole layout, including fields
            // outside the callable array. Scalar capture substitution cannot
            // erase that aggregate's input slot.
            record_dynamic_call_site();
            continue;
        }
        match resolved {
            CalleeLattice::Single(cc) if closure_captures_can_be_replayed(pkg, &cc, locals) => {
                call_sites.push(CallSite {
                    call_expr_id: expr_id,
                    call_pkg_id: package_id,
                    hof_item_id: ItemId {
                        package: hof_store_id.package,
                        item: hof_store_id.item,
                    },
                    top_level_param: cp.top_level_param,
                    field_path: cp.field_path.clone(),
                    hof_input_is_tuple: cp.hof_input_is_tuple,
                    callable_arg: cc,
                    arg_expr_id: resolved_arg_id,
                    dispatch_source,
                    condition: vec![],
                });
            }
            CalleeLattice::Multi(candidates) => {
                if !guards_can_be_replayed(pkg, &candidates, locals, total_foreign)
                    || candidates
                        .iter()
                        .any(|(cc, _)| !closure_captures_can_be_replayed(pkg, cc, locals))
                {
                    record_dynamic_call_site();
                } else {
                    for (cc, cond) in candidates {
                        call_sites.push(CallSite {
                            call_expr_id: expr_id,
                            call_pkg_id: package_id,
                            hof_item_id: ItemId {
                                package: hof_store_id.package,
                                item: hof_store_id.item,
                            },
                            top_level_param: cp.top_level_param,
                            field_path: cp.field_path.clone(),
                            hof_input_is_tuple: cp.hof_input_is_tuple,
                            callable_arg: cc,
                            arg_expr_id: resolved_arg_id,
                            dispatch_source,
                            condition: cond,
                        });
                    }
                }
            }
            CalleeLattice::Dynamic | CalleeLattice::Bottom | CalleeLattice::Single(_) => {
                record_dynamic_call_site();
            }
        }
    }
}

/// Returns `true` when an expression subtree contains an `ExprKind::Hole`
/// placeholder, which marks partial applications that the pass does not
/// yet specialize.
fn expr_contains_hole(pkg: &Package, expr_id: ExprId) -> bool {
    let mut contains_hole = false;
    crate::walk_utils::for_each_expr(pkg, expr_id, &mut |_expr_id, expr| {
        if matches!(expr.kind, ExprKind::Hole) {
            contains_hole = true;
        }
    });
    contains_hole
}

/// Inspects a direct `Call(callee, args)` expression whose callee resolves
/// to a concrete callable value (global, closure, or functor-applied
/// callable) and, when resolution succeeds, records a [`DirectCallSite`].
#[allow(clippy::too_many_arguments, clippy::too_many_lines)]
fn inspect_direct_call_expr(
    store: &PackageStore,
    pkg: &Package,
    expr_id: ExprId,
    callee_expr_id: ExprId,
    locals: &LocalState,
    hof_params: &FxHashMap<StoreItemId, Vec<CallableParam>>,
    direct_call_sites: &mut Vec<DirectCallSite>,
    unresolved_direct_call_sites: &mut Vec<StoreExprId>,
    package_id: PackageId,
    collapsed_spans: &FxHashMap<ExprId, Span>,
    previous_direct_call_sites: &[DirectCallSite],
    total_foreign: &FxHashSet<ItemId>,
) {
    let callee_expr = pkg.get_expr(callee_expr_id);
    if let ExprKind::Var(Res::Item(item_id), _) = callee_expr.kind {
        record_preserved_direct_lifted_lambda_calls(
            store,
            expr_id,
            package_id,
            item_id,
            previous_direct_call_sites,
            direct_call_sites,
        );
        return;
    }

    let (callee_base_id, _) = peel_body_functors(pkg, callee_expr_id);
    let callee_local_var =
        if let ExprKind::Var(Res::Local(var), _) = pkg.get_expr(callee_base_id).kind {
            Some(var)
        } else {
            None
        };

    let (resolved, def_span) =
        if let Some(evaluated) = locals.evaluated_callables.get(&callee_expr_id) {
            let def_span = callee_local_var
                .and_then(|var| locals.exprs.get(&var))
                .and_then(|initializer| collapsed_spans.get(initializer))
                .copied();
            (evaluated.clone(), def_span)
        } else if let ExprKind::Var(Res::Local(var), _) = callee_expr.kind {
            if let Some(&init_expr_id) = locals.exprs.get(&var) {
                (
                    locals.callable.get(&var).cloned().unwrap_or_else(|| {
                        resolve_callee(
                            pkg,
                            store,
                            locals,
                            init_expr_id,
                            0,
                            true,
                            &FxHashSet::default(),
                            package_id,
                        )
                    }),
                    collapsed_spans.get(&init_expr_id).copied(),
                )
            } else {
                (
                    resolve_callee(
                        pkg,
                        store,
                        locals,
                        callee_expr_id,
                        0,
                        false,
                        &FxHashSet::default(),
                        package_id,
                    ),
                    None,
                )
            }
        } else {
            let allow_scoped_capture_exprs = matches!(
                callee_expr.kind,
                ExprKind::Block(_) | ExprKind::If(_, _, _) | ExprKind::UnOp(_, _)
            );
            (
                resolve_callee(
                    pkg,
                    store,
                    locals,
                    callee_expr_id,
                    0,
                    allow_scoped_capture_exprs,
                    &FxHashSet::default(),
                    package_id,
                ),
                None,
            )
        };

    // Direct indexed dispatch may hoist an effectful index at its original
    // evaluation point. Only the unguarded index-dispatch path provides that
    // proof; guarded element alternatives must not bypass operand preservation.
    let replays_index = matches!(
        callee_expr.kind,
        ExprKind::Index(array, _)
            if expr_is_safe_to_discard_with_total_foreign(pkg, package_id, array, total_foreign)
    ) && match &resolved {
        CalleeLattice::Single(_) => true,
        CalleeLattice::Multi(entries) => entries.iter().all(|(_, guards)| guards.is_empty()),
        _ => false,
    };
    if consumed_callable_expr_disposition(
        pkg,
        package_id,
        callee_expr_id,
        ConsumptionSite::Callee,
        total_foreign,
    ) == EvaluationDisposition::Retained
        && !replays_index
    {
        unresolved_direct_call_sites.push((package_id, expr_id).into());
        return;
    }

    match resolved {
        CalleeLattice::Single(callable) => {
            let Some(captures) = resolve_direct_call_captures(
                pkg,
                store,
                locals,
                callee_expr_id,
                &callable,
                package_id,
            ) else {
                unresolved_direct_call_sites.push((package_id, expr_id).into());
                return;
            };
            direct_call_sites.push(DirectCallSite {
                call_expr_id: expr_id,
                call_pkg_id: package_id,
                callable,
                captures,
                condition: vec![],
                dispatch_source: locals
                    .evaluated_callable_sources
                    .get(&callee_expr_id)
                    .copied(),
                def_span,
            });
        }
        CalleeLattice::Multi(candidates) => {
            if !guards_can_be_replayed(pkg, &candidates, locals, total_foreign) {
                unresolved_direct_call_sites.push((package_id, expr_id).into());
                return;
            }
            let mut resolved_candidates = Vec::with_capacity(candidates.len());
            for (callable, condition) in candidates {
                let Some(captures) = resolve_direct_call_captures(
                    pkg,
                    store,
                    locals,
                    callee_expr_id,
                    &callable,
                    package_id,
                ) else {
                    unresolved_direct_call_sites.push((package_id, expr_id).into());
                    return;
                };
                resolved_candidates.push((callable, captures, condition));
            }
            for (callable, captures, condition) in resolved_candidates {
                direct_call_sites.push(DirectCallSite {
                    call_expr_id: expr_id,
                    call_pkg_id: package_id,
                    callable,
                    captures,
                    condition,
                    dispatch_source: locals
                        .evaluated_callable_sources
                        .get(&callee_expr_id)
                        .copied(),
                    def_span,
                });
            }
        }
        CalleeLattice::Dynamic => {
            // A call whose callee is itself a HOF arrow-typed parameter (e.g.
            // `op(q)` in an un-specialized HOF body) is `Dynamic` only until
            // specialization substitutes the concrete callable. The HOF path
            // never diagnoses these forwarding calls, so neither do we.
            let owner = match locals.owner {
                CaptureScope::Callable(item) | CaptureScope::CloneScope(item) => {
                    Some(StoreItemId::from((package_id, item)))
                }
                CaptureScope::Entry => None,
            };
            let callee_is_hof_param =
                owner
                    .and_then(|owner| hof_params.get(&owner))
                    .is_some_and(|params| {
                        callee_local_var
                            .is_some_and(|var| params.iter().any(|param| param.param_var == var))
                    });
            if !callee_is_hof_param {
                // An over-defined callee the pass cannot lower to direct
                // dispatch. Record the site so the driver emits an actionable
                // `DynamicCallable` (cleared per-pass by the driver's `retain`,
                // so only the converged state surfaces).
                unresolved_direct_call_sites.push((package_id, expr_id).into());
            }
        }
        // `Bottom`: the callee has not yet been observed reaching this point
        // (an intermediate fixpoint iteration). Emitting here would be
        // spurious, so it is a no-op.
        CalleeLattice::Bottom => {}
    }
}

fn resolve_direct_call_captures(
    pkg: &Package,
    store: &PackageStore,
    locals: &LocalState,
    callee_expr_id: ExprId,
    callable: &ConcreteCallable,
    package_id: PackageId,
) -> Option<Vec<CapturedVar>> {
    if !closure_captures_can_be_replayed(pkg, callable, locals) {
        return None;
    }
    let captures = resolve_direct_lifted_lambda_captures(
        pkg,
        store,
        locals,
        callee_expr_id,
        callable,
        package_id,
    )?;
    captures_can_be_replayed(pkg, &captures, locals).then_some(captures)
}

/// Recovers a lifted lambda's partial-application operands before
/// rewrite destroys the local factory-result occurrence.
pub(super) fn resolve_direct_lifted_lambda_captures(
    pkg: &Package,
    store: &PackageStore,
    locals: &LocalState,
    callee_expr_id: ExprId,
    callable: &ConcreteCallable,
    package_id: PackageId,
) -> Option<Vec<CapturedVar>> {
    let ConcreteCallable::Global { item_id, .. } = callable else {
        return Some(Vec::new());
    };
    if !is_lifted_lambda_item(store, *item_id) {
        return Some(Vec::new());
    }

    resolve_lifted_lambda_captures_from_expr(
        pkg,
        store,
        locals,
        callee_expr_id,
        item_id.item,
        package_id,
        0,
    )
}

#[allow(clippy::too_many_arguments)]
fn resolve_lifted_lambda_captures_from_expr(
    pkg: &Package,
    store: &PackageStore,
    locals: &LocalState,
    expr_id: ExprId,
    target: LocalItemId,
    package_id: PackageId,
    depth: usize,
) -> Option<Vec<CapturedVar>> {
    if depth > MAX_RESOLVE_DEPTH {
        return None;
    }

    match pkg.get_expr(expr_id).kind {
        ExprKind::Var(Res::Local(var), _) => locals.exprs.get(&var).and_then(|init_expr_id| {
            resolve_lifted_lambda_captures_from_expr(
                pkg,
                store,
                locals,
                *init_expr_id,
                target,
                package_id,
                depth + 1,
            )
        }),
        ExprKind::Call(..) => match resolve_callee(
            pkg,
            store,
            locals,
            expr_id,
            0,
            true,
            &FxHashSet::default(),
            package_id,
        ) {
            CalleeLattice::Single(ConcreteCallable::Closure {
                target: closure_target,
                captures,
                ..
            }) if closure_target == target => Some(captures),
            _ => None,
        },
        ExprKind::Return(inner) | ExprKind::UnOp(_, inner) => {
            resolve_lifted_lambda_captures_from_expr(
                pkg,
                store,
                locals,
                inner,
                target,
                package_id,
                depth + 1,
            )
        }
        _ => None,
    }
}

/// Rehydrates operands from the previous iteration after rewrite replaced a
/// closure callee occurrence with its lifted lambda item.
fn record_preserved_direct_lifted_lambda_calls(
    store: &PackageStore,
    call_expr_id: ExprId,
    package_id: PackageId,
    item_id: ItemId,
    previous_direct_call_sites: &[DirectCallSite],
    direct_call_sites: &mut Vec<DirectCallSite>,
) {
    if !is_lifted_lambda_item(store, item_id) {
        return;
    }

    for prior_site in previous_direct_call_sites {
        let (target, captures, functor) = match &prior_site.callable {
            ConcreteCallable::Closure {
                target,
                captures,
                functor,
            } => (*target, captures, *functor),
            ConcreteCallable::Global {
                item_id: prior_item_id,
                functor,
            } if *prior_item_id == item_id => (prior_item_id.item, &prior_site.captures, *functor),
            ConcreteCallable::Global { .. } | ConcreteCallable::Dynamic => continue,
        };
        if prior_site.call_expr_id == call_expr_id
            && prior_site.call_pkg_id == package_id
            && (target == item_id.item
                || matches!(
                    &prior_site.callable,
                    ConcreteCallable::Global { item_id: prior_item_id, .. } if *prior_item_id == item_id
                ))
        {
            direct_call_sites.push(DirectCallSite {
                call_expr_id,
                call_pkg_id: package_id,
                callable: ConcreteCallable::Global { item_id, functor },
                captures: captures.clone(),
                condition: prior_site.condition.clone(),
                dispatch_source: prior_site.dispatch_source,
                def_span: prior_site.def_span,
            });
        }
    }
}

/// Given a callee expression, peel functor layers and check whether the base
/// refers to a callable in the `hof_params` map. Returns the `StoreItemId` of
/// the HOF and a reference to its callable-typed parameters.
fn resolve_hof_callee<'a>(
    pkg: &Package,
    callee_expr_id: ExprId,
    hof_params: &'a FxHashMap<StoreItemId, Vec<CallableParam>>,
) -> Option<(StoreItemId, FunctorApp, &'a Vec<CallableParam>)> {
    let (base_id, functor) = peel_body_functors(pkg, callee_expr_id);
    let base_expr = pkg.get_expr(base_id);
    if let ExprKind::Var(Res::Item(item_id), _) = &base_expr.kind {
        let store_id = StoreItemId {
            package: item_id.package,
            item: item_id.item,
        };
        hof_params
            .get(&store_id)
            .map(|params| (store_id, functor, params))
    } else {
        None
    }
}

/// Returns `true` when the HOF input is a `PatKind::Tuple`, rather than a single
/// binding whose type happens to be a tuple. This determines whether argument
/// paths include a top-level parameter slot before the nested field path.
fn hof_uses_tuple_input_pattern(store: &PackageStore, hof_store_id: StoreItemId) -> bool {
    let hof_pkg = store.get(hof_store_id.package);
    let hof_item = hof_pkg.get_item(hof_store_id.item);
    match &hof_item.kind {
        ItemKind::Callable(decl) => matches!(hof_pkg.get_pat(decl.input).kind, PatKind::Tuple(_)),
        ItemKind::Ty(..) => false,
    }
}

/// Extracts the argument expression at the given relative field path from an
/// already-selected outer call argument. Explicit struct fields and type
/// constructors expose the consumed callable independently of retained sibling
/// operands, whose evaluation is preserved by argument reconstruction.
fn extract_arg_at_path(
    pkg: &Package,
    store: &PackageStore,
    args_expr_id: ExprId,
    path: &[usize],
) -> ExprId {
    if path.is_empty() {
        return args_expr_id;
    }
    let args_expr = pkg.get_expr(args_expr_id);
    if let ExprKind::Tuple(elements) = &args_expr.kind {
        // Defensive `.get()` mirrors `resolve_callee_at_path`, which walks the
        // same path over the same argument expression: an out-of-range index
        // falls back to the whole argument rather than panicking, keeping the
        // two path walkers in lockstep instead of one crashing where the other
        // degrades.
        match elements.get(path[0]) {
            Some(&element_id) if path.len() == 1 => element_id,
            Some(&element_id) => extract_arg_at_path(pkg, store, element_id, &path[1..]),
            None => args_expr_id,
        }
    } else if let ExprKind::Struct(_, _, fields) = &args_expr.kind {
        fields
            .iter()
            .find_map(|field| {
                matches!(&field.field, Field::Path(field_path) if field_path.indices == [path[0]])
                    .then_some(field.value)
            })
            .map_or(args_expr_id, |field| {
                extract_arg_at_path(pkg, store, field, &path[1..])
            })
    } else if let ExprKind::Call(callee, args) = args_expr.kind
        && is_type_constructor(pkg, store, callee)
    {
        extract_arg_at_path(pkg, store, args, path)
    } else {
        // Single-parameter callable: the args expression IS the argument.
        args_expr_id
    }
}

/// Resolves a callable argument selected by `path`, following local UDT/tuple
/// initializers when the selected value is nested inside a single argument.
#[allow(clippy::too_many_arguments)]
fn resolve_callee_at_path(
    pkg: &Package,
    store: &PackageStore,
    locals: &LocalState,
    args_expr_id: ExprId,
    path: &[usize],
    depth: usize,
    allow_scoped_capture_exprs: bool,
    scoped_capture_vars: &FxHashSet<LocalVarId>,
    package_id: PackageId,
) -> CalleeLattice {
    if depth > MAX_RESOLVE_DEPTH {
        return CalleeLattice::Dynamic;
    }

    if path.is_empty() {
        if matches!(pkg.get_expr(args_expr_id).ty, Ty::Array(_))
            && let Some(candidates) = resolve_indexed_callable_candidates(
                pkg,
                store,
                locals,
                args_expr_id,
                &[],
                depth + 1,
                allow_scoped_capture_exprs,
                scoped_capture_vars,
                package_id,
            )
        {
            return CalleeLattice::Multi(
                candidates
                    .into_iter()
                    .map(|callable| (callable, vec![]))
                    .collect(),
            );
        }
        return resolve_callee(
            pkg,
            store,
            locals,
            args_expr_id,
            depth + 1,
            allow_scoped_capture_exprs,
            scoped_capture_vars,
            package_id,
        );
    }

    let args_expr = pkg.get_expr(args_expr_id);
    if let ExprKind::Tuple(elements) = &args_expr.kind
        && let Some(&element_id) = elements.get(path[0])
    {
        return resolve_callee_at_path(
            pkg,
            store,
            locals,
            element_id,
            &path[1..],
            depth + 1,
            allow_scoped_capture_exprs,
            scoped_capture_vars,
            package_id,
        );
    }

    let field_path = FieldPath {
        indices: path.to_vec(),
    };
    if let Some(field_value_id) =
        resolve_struct_field(pkg, store, locals, args_expr_id, &field_path, 0)
    {
        if matches!(pkg.get_expr(field_value_id).ty, Ty::Array(_))
            && let Some(candidates) = resolve_indexed_callable_candidates(
                pkg,
                store,
                locals,
                field_value_id,
                &[],
                depth + 1,
                allow_scoped_capture_exprs,
                scoped_capture_vars,
                package_id,
            )
        {
            return CalleeLattice::Multi(
                candidates
                    .into_iter()
                    .map(|callable| (callable, vec![]))
                    .collect(),
            );
        }

        return resolve_callee(
            pkg,
            store,
            locals,
            field_value_id,
            depth + 1,
            allow_scoped_capture_exprs,
            scoped_capture_vars,
            package_id,
        );
    }

    resolve_callee_projection(
        pkg,
        store,
        locals,
        args_expr_id,
        path,
        depth + 1,
        allow_scoped_capture_exprs,
        scoped_capture_vars,
        package_id,
    )
}

/// Resolves a callee expression to its reaching-definitions lattice of concrete
/// callables by peeling functor wrappers, following single-assignment immutable
/// locals and flow-sensitive callable bindings, resolving if-value-expressions,
/// recognizing closures and global item references, and tracing callable returns
/// up to a recursion depth limit.
#[allow(
    clippy::only_used_in_recursion,
    clippy::too_many_lines,
    clippy::too_many_arguments
)]
fn resolve_callee(
    pkg: &Package,
    store: &PackageStore,
    locals: &LocalState,
    expr_id: ExprId,
    depth: usize,
    allow_scoped_capture_exprs: bool,
    scoped_capture_vars: &FxHashSet<LocalVarId>,
    package_id: PackageId,
) -> CalleeLattice {
    if depth > MAX_RESOLVE_DEPTH || !selection_can_be_replayed(locals, expr_id) {
        return CalleeLattice::Dynamic;
    }

    // Composite expressions must use the values of their evaluated children,
    // not resolve those reads again in the state after later operands.
    if let Some(evaluated) = locals.evaluated_callables.get(&expr_id) {
        return evaluated.clone();
    }

    let (base_id, outer_functor) = peel_body_functors(pkg, expr_id);
    let base_expr = pkg.get_expr(base_id);

    let base_resolved = match &base_expr.kind {
        ExprKind::Var(Res::Item(item_id), _) => CalleeLattice::Single(ConcreteCallable::Global {
            item_id: *item_id,
            functor: FunctorApp::default(),
        }),
        ExprKind::Closure(captured_vars, target) => {
            let Some(captures) = resolve_captures(pkg, locals, captured_vars, scoped_capture_vars)
            else {
                return CalleeLattice::Dynamic;
            };
            CalleeLattice::Single(ConcreteCallable::Closure {
                target: *target,
                captures,
                functor: FunctorApp::default(),
            })
        }
        ExprKind::Var(Res::Local(var), _) => {
            // Check flow-sensitive callable lattice first.
            if let Some(lattice) = locals.callable.get(var) {
                lattice.clone()
            } else if let Some(&init_expr_id) = locals.exprs.get(var) {
                // Fallback to immutable ExprId bindings (struct fields, etc.).
                resolve_callee(
                    pkg,
                    store,
                    locals,
                    init_expr_id,
                    depth + 1,
                    allow_scoped_capture_exprs,
                    scoped_capture_vars,
                    package_id,
                )
            } else {
                CalleeLattice::Dynamic
            }
        }
        ExprKind::Return(inner_expr_id) => resolve_callee(
            pkg,
            store,
            locals,
            *inner_expr_id,
            depth + 1,
            allow_scoped_capture_exprs,
            scoped_capture_vars,
            package_id,
        ),
        ExprKind::Call(callee_expr_id, args_expr_id) => {
            let callee_lattice = resolve_callee(
                pkg,
                store,
                locals,
                *callee_expr_id,
                depth + 1,
                allow_scoped_capture_exprs,
                scoped_capture_vars,
                package_id,
            );

            match callee_lattice {
                CalleeLattice::Single(ConcreteCallable::Global { item_id, functor })
                    if functor == FunctorApp::default()
                        && matches!(
                            store.get(item_id.package).get_item(item_id.item).kind,
                            ItemKind::Callable(_)
                        ) =>
                {
                    resolve_callable_return(
                        pkg,
                        store,
                        locals,
                        item_id,
                        expr_id,
                        *args_expr_id,
                        &[],
                        depth + 1,
                        allow_scoped_capture_exprs,
                        scoped_capture_vars,
                        package_id,
                    )
                }
                _ => CalleeLattice::Dynamic,
            }
        }
        // A slice is a sub-array, so the elements of the sliced array are not
        // its candidates: the range decides which of them remain, if any.
        ExprKind::Index(_, index_expr_id) if index_selects_slice(pkg, *index_expr_id) => {
            CalleeLattice::Dynamic
        }
        ExprKind::Index(array_expr_id, index_expr_id) => {
            if let Some(elem_expr_id) = resolve_indexed_array_element(
                pkg,
                store,
                locals,
                *array_expr_id,
                *index_expr_id,
                depth + 1,
            ) {
                resolve_callee(
                    pkg,
                    store,
                    locals,
                    elem_expr_id,
                    depth + 1,
                    allow_scoped_capture_exprs,
                    scoped_capture_vars,
                    package_id,
                )
            } else if let Some(candidates) = resolve_indexed_callable_candidates(
                pkg,
                store,
                locals,
                *array_expr_id,
                &[],
                depth + 1,
                allow_scoped_capture_exprs,
                scoped_capture_vars,
                package_id,
            ) {
                CalleeLattice::Multi(
                    candidates
                        .into_iter()
                        .map(|callable| (callable, vec![]))
                        .collect(),
                )
            } else {
                CalleeLattice::Dynamic
            }
        }
        // For a bare callable result, literal-folding `cond` is safe: the
        // selected branch yields a single concrete callable and the
        // unselected branch contributes no further targets that need
        // specialization. The sibling projection arm in
        // `resolve_callee_projection` deliberately does not fold, because
        // when the callable is projected out of an aggregate (e.g. a UDT
        // ctor whose args carry closure candidates in both branches),
        // dropping the unselected branch would leave its closure target
        // unregistered for specialization and its `ExprKind::Closure` node
        // could not be neutralized during cleanup, breaking convergence.
        ExprKind::If(cond, body, otherwise) => {
            if let Some(condition_value) = resolve_condition_literal(pkg, locals, *cond) {
                let selected_expr_id = if condition_value {
                    Some(*body)
                } else {
                    *otherwise
                };
                if let Some(selected_expr_id) = selected_expr_id {
                    resolve_callee(
                        pkg,
                        store,
                        locals,
                        selected_expr_id,
                        depth + 1,
                        allow_scoped_capture_exprs,
                        scoped_capture_vars,
                        package_id,
                    )
                } else {
                    CalleeLattice::Dynamic
                }
            } else {
                let true_res = resolve_callee(
                    pkg,
                    store,
                    locals,
                    *body,
                    depth + 1,
                    allow_scoped_capture_exprs,
                    scoped_capture_vars,
                    package_id,
                );
                let false_res = if let Some(else_id) = otherwise {
                    resolve_callee(
                        pkg,
                        store,
                        locals,
                        *else_id,
                        depth + 1,
                        allow_scoped_capture_exprs,
                        scoped_capture_vars,
                        package_id,
                    )
                } else {
                    CalleeLattice::Dynamic
                };
                true_res.join_with_condition(false_res, remap_condition_expr(pkg, locals, *cond))
            }
        }
        ExprKind::Block(block_id) => {
            let block = pkg.get_block(*block_id);
            let mut block_state = locals.clone();
            analyze_block_flow(pkg, store, *block_id, &mut block_state, package_id, None);
            let block_scoped_vars = if allow_scoped_capture_exprs {
                let mut vars = scoped_capture_vars.clone();
                collect_block_local_bindings(pkg, *block_id, &mut vars);
                vars
            } else {
                scoped_capture_vars.clone()
            };
            if let Some(&last_stmt_id) = block.stmts.last() {
                let stmt = pkg.get_stmt(last_stmt_id);
                match &stmt.kind {
                    StmtKind::Expr(e) | StmtKind::Semi(e) => resolve_callee(
                        pkg,
                        store,
                        &block_state,
                        *e,
                        depth + 1,
                        allow_scoped_capture_exprs,
                        &block_scoped_vars,
                        package_id,
                    ),
                    _ => CalleeLattice::Dynamic,
                }
            } else {
                CalleeLattice::Dynamic
            }
        }
        ExprKind::Field(inner_expr_id, Field::Path(path)) => {
            if let Some(field_value_id) =
                resolve_struct_field(pkg, store, locals, *inner_expr_id, path, depth + 1)
            {
                resolve_callee(
                    pkg,
                    store,
                    locals,
                    field_value_id,
                    depth + 1,
                    allow_scoped_capture_exprs,
                    scoped_capture_vars,
                    package_id,
                )
            } else {
                resolve_callee_projection(
                    pkg,
                    store,
                    locals,
                    *inner_expr_id,
                    &path.indices,
                    depth + 1,
                    allow_scoped_capture_exprs,
                    scoped_capture_vars,
                    package_id,
                )
            }
        }
        _ => CalleeLattice::Dynamic,
    };

    // Compose the outer functor with the base's functor.
    without_stale_guards(
        locals,
        apply_outer_functor_lattice(base_resolved, outer_functor),
    )
}

/// Resolves a callable nested at `path` inside an aggregate expression.
///
/// Where [`resolve_callee`] resolves an expression that *is* a callable,
/// this function resolves a callable that is *inside* an expression at a
/// tuple/struct field path — e.g. the `.op` field of a UDT, or element `[1]`
/// of a tuple. The distinction matters because the aggregate itself is not
/// callable; only a specific field within it is.
///
/// # Why this exists separately from `resolve_callee`
///
/// A `Field(inner, path)` expression first attempts direct struct-field
/// resolution via [`resolve_struct_field`] (which finds the initializer when
/// the aggregate is a literal construction). When that fast path fails —
/// because the aggregate flows through a local, a block tail, an `if`
/// branch, or a same-package callable return — this function recursively
/// *projects* into the intermediate expression kinds to locate the callable
/// at the requested path. It handles tuples, locals, blocks, `if`/`else`,
/// calls (both callable-returning functions and UDT constructors), struct
/// literals, and nested field accesses.
///
/// # Key semantic difference: `if` branches are never literal-folded
///
/// Unlike `resolve_callee`'s `If` arm (which folds a constant condition to
/// select a single branch), this function always joins both branches into a
/// `CalleeLattice::Multi`. Folding would leave the unselected branch's
/// closure target unregistered for specialization, and
/// `cleanup_consumed_closures` would be unable to neutralize the surviving
/// `ExprKind::Closure` node, breaking fixpoint convergence. The resulting
/// `Multi` is materialized as a constant-conditioned dispatch by the rewrite
/// phase's `branch_split_direct_call_rewrite`.
///
/// # Callers
///
/// - [`resolve_callee`] — when a `Field(inner, Path)` has no direct struct
///   resolution.
/// - [`resolve_callable_return`] — to trace a callable through the return
///   value of a same-package function along an `output_path`.
/// - [`bind_callable_pat_projections`] — to resolve arrow-typed sub-bindings
///   in destructuring patterns by indexing into the initializer along a
///   field path.
#[allow(clippy::too_many_arguments, clippy::too_many_lines)]
fn resolve_callee_projection(
    pkg: &Package,
    store: &PackageStore,
    locals: &LocalState,
    expr_id: ExprId,
    path: &[usize],
    depth: usize,
    allow_scoped_capture_exprs: bool,
    scoped_capture_vars: &FxHashSet<LocalVarId>,
    package_id: PackageId,
) -> CalleeLattice {
    if depth > MAX_RESOLVE_DEPTH || !selection_can_be_replayed(locals, expr_id) {
        return CalleeLattice::Dynamic;
    }

    if path.is_empty() {
        return resolve_callee(
            pkg,
            store,
            locals,
            expr_id,
            depth + 1,
            allow_scoped_capture_exprs,
            scoped_capture_vars,
            package_id,
        );
    }

    let expr = pkg.get_expr(expr_id);
    match &expr.kind {
        ExprKind::Index(array, _) => resolve_indexed_callable_candidates(
            pkg,
            store,
            locals,
            *array,
            path,
            depth + 1,
            allow_scoped_capture_exprs,
            scoped_capture_vars,
            package_id,
        )
        .map_or(CalleeLattice::Dynamic, |candidates| {
            CalleeLattice::Multi(
                candidates
                    .into_iter()
                    .map(|callable| (callable, vec![]))
                    .collect(),
            )
        }),
        ExprKind::Tuple(elements) => {
            let Some((&field_index, rest)) = path.split_first() else {
                return CalleeLattice::Dynamic;
            };
            let Some(&field_expr_id) = elements.get(field_index) else {
                return CalleeLattice::Dynamic;
            };
            resolve_callee_projection(
                pkg,
                store,
                locals,
                field_expr_id,
                rest,
                depth + 1,
                allow_scoped_capture_exprs,
                scoped_capture_vars,
                package_id,
            )
        }
        ExprKind::Var(Res::Local(var), _) => {
            if matches!(locals.callable.get(var), Some(CalleeLattice::Dynamic)) {
                return CalleeLattice::Dynamic;
            }
            if let Some(&init_expr_id) = locals.exprs.get(var) {
                resolve_callee_projection(
                    pkg,
                    store,
                    locals,
                    init_expr_id,
                    path,
                    depth + 1,
                    allow_scoped_capture_exprs,
                    scoped_capture_vars,
                    package_id,
                )
            } else {
                CalleeLattice::Dynamic
            }
        }
        ExprKind::Return(inner_expr_id) | ExprKind::UnOp(UnOp::Unwrap, inner_expr_id) => {
            resolve_callee_projection(
                pkg,
                store,
                locals,
                *inner_expr_id,
                path,
                depth + 1,
                allow_scoped_capture_exprs,
                scoped_capture_vars,
                package_id,
            )
        }
        ExprKind::Block(block_id) => {
            let block = pkg.get_block(*block_id);
            // Keep reads observed before later initializer operands wrote locals.
            let mut block_state = locals.clone();
            analyze_block_flow(pkg, store, *block_id, &mut block_state, package_id, None);
            let block_scoped_vars = if allow_scoped_capture_exprs {
                let mut vars = scoped_capture_vars.clone();
                collect_block_local_bindings(pkg, *block_id, &mut vars);
                vars
            } else {
                scoped_capture_vars.clone()
            };
            if let Some(&last_stmt_id) = block.stmts.last() {
                let stmt = pkg.get_stmt(last_stmt_id);
                match &stmt.kind {
                    StmtKind::Expr(e) | StmtKind::Semi(e) => resolve_callee_projection(
                        pkg,
                        store,
                        &block_state,
                        *e,
                        path,
                        depth + 1,
                        allow_scoped_capture_exprs,
                        &block_scoped_vars,
                        package_id,
                    ),
                    _ => CalleeLattice::Dynamic,
                }
            } else {
                CalleeLattice::Dynamic
            }
        }
        ExprKind::If(cond, body, otherwise) => {
            // Unlike `resolve_callee`'s If arm at the bare-callable site, we
            // deliberately do not literal-fold `cond` here. When projecting a
            // callable out of an aggregate returned from a same-package
            // callable (e.g. a UDT ctor `Call` whose args carry two closure
            // candidates), short-circuiting to one branch would leave the
            // other branch's closure target unregistered for specialization;
            // `cleanup_consumed_closures` would then be unable to neutralize
            // the surviving `ExprKind::Closure` node and convergence would
            // fail. The join below produces a `CalleeLattice::Multi`
            // that `branch_split_direct_call_rewrite` materializes as a
            // constant-conditioned dispatch in the caller.
            let true_res = resolve_callee_projection(
                pkg,
                store,
                locals,
                *body,
                path,
                depth + 1,
                allow_scoped_capture_exprs,
                scoped_capture_vars,
                package_id,
            );
            let false_res = if let Some(else_id) = otherwise {
                resolve_callee_projection(
                    pkg,
                    store,
                    locals,
                    *else_id,
                    path,
                    depth + 1,
                    allow_scoped_capture_exprs,
                    scoped_capture_vars,
                    package_id,
                )
            } else {
                CalleeLattice::Dynamic
            };
            without_stale_guards(
                locals,
                true_res.join_with_condition(false_res, remap_condition_expr(pkg, locals, *cond)),
            )
        }
        ExprKind::Call(callee_expr_id, args_expr_id) => {
            let callee_lattice = resolve_callee(
                pkg,
                store,
                locals,
                *callee_expr_id,
                depth + 1,
                allow_scoped_capture_exprs,
                scoped_capture_vars,
                package_id,
            );

            match callee_lattice {
                CalleeLattice::Single(ConcreteCallable::Global { item_id, functor })
                    if functor == FunctorApp::default() =>
                {
                    let target_item = store.get(item_id.package).get_item(item_id.item);
                    match &target_item.kind {
                        ItemKind::Callable(_) => resolve_callable_return(
                            pkg,
                            store,
                            locals,
                            item_id,
                            expr_id,
                            *args_expr_id,
                            path,
                            depth + 1,
                            allow_scoped_capture_exprs,
                            scoped_capture_vars,
                            package_id,
                        ),
                        // A callable obtained by projecting a UDT field is
                        // only resolved when the UDT lives in the package being
                        // analyzed. For a cross-package UDT-projected callable
                        // we deliberately fall through to `Dynamic` below: the
                        // foreign UDT's field types are not walked here, so no
                        // concrete target can be proven and specializing it
                        // would be unsound. This conservative asymmetry vs the
                        // now-cross-package callable path above is intentional.
                        ItemKind::Ty(_, _) if item_id.package == package_id => {
                            resolve_callee_projection(
                                pkg,
                                store,
                                locals,
                                *args_expr_id,
                                path,
                                depth + 1,
                                allow_scoped_capture_exprs,
                                scoped_capture_vars,
                                package_id,
                            )
                        }
                        ItemKind::Ty(..) => CalleeLattice::Dynamic,
                    }
                }
                _ => CalleeLattice::Dynamic,
            }
        }
        ExprKind::Struct(_, _, fields) => {
            let Some((&field_index, rest)) = path.split_first() else {
                return CalleeLattice::Dynamic;
            };
            let mut found: Option<ExprId> = None;
            for fa in fields {
                if let Field::Path(fa_path) = &fa.field
                    && fa_path.indices.first() == Some(&field_index)
                {
                    found = Some(fa.value);
                    break;
                }
            }
            if let Some(field_expr_id) = found {
                resolve_callee_projection(
                    pkg,
                    store,
                    locals,
                    field_expr_id,
                    rest,
                    depth + 1,
                    allow_scoped_capture_exprs,
                    scoped_capture_vars,
                    package_id,
                )
            } else {
                CalleeLattice::Dynamic
            }
        }
        ExprKind::Field(inner_expr_id, Field::Path(field_path)) => {
            let mut composed: Vec<usize> = field_path.indices.clone();
            composed.extend_from_slice(path);
            resolve_callee_projection(
                pkg,
                store,
                locals,
                *inner_expr_id,
                &composed,
                depth + 1,
                allow_scoped_capture_exprs,
                scoped_capture_vars,
                package_id,
            )
        }
        _ => CalleeLattice::Dynamic,
    }
}

/// Reports whether following `path` into the (possibly nested tuple) type `ty`
/// lands on an arrow type.
///
/// Unguarded UDT recursion; terminates only because the frontend rejects cyclic UDTs.
fn output_path_resolves_to_arrow(store: &PackageStore, ty: &Ty, path: &[usize]) -> bool {
    match ty {
        Ty::Arrow(_) => path.is_empty(),
        Ty::Tuple(items) => {
            let Some((&field_index, rest)) = path.split_first() else {
                return false;
            };
            items
                .get(field_index)
                .is_some_and(|item_ty| output_path_resolves_to_arrow(store, item_ty, rest))
        }
        Ty::Udt(Res::Item(item_id)) => {
            let package = store.get(item_id.package);
            let item = package.get_item(item_id.item);
            let ItemKind::Ty(_, udt) = &item.kind else {
                return false;
            };
            output_path_resolves_to_arrow(store, &udt.get_pure_ty(), path)
        }
        _ => false,
    }
}

/// Resolves the callable value returned by a (possibly cross-package) callable
/// invoked at a call site by analyzing its body and tracing its final expression
/// or explicit return to a concrete callable.
///
/// The callee's body is read from its owning package (`item_id.package`), while
/// the call arguments and caller lattice come from the caller's package
/// (`pkg` / `package_id`). Same-package calls can substitute caller expressions
/// for parameters. Across packages, raw expression IDs are not seeded into the
/// callee's state, and returned closures are declined because their targets and
/// capture expressions are package-local; global callable identities can cross
/// that boundary.
///
/// # The effectful-producer decline
///
/// A returned closure's capture expressions belong to its producer body.
/// Reconstructing them in the caller can duplicate evaluation if the producing
/// call must also remain for its effects or possible failure. `call_expr_id`
/// identifies that call; [`expr_is_safe_to_discard`] proves when replacing it
/// with reconstructed captures is admissible.
///
/// Otherwise the closure remains `CalleeLattice::Dynamic` for downstream
/// analysis. Cleanup separately protects reachable producers; that liveness
/// protection does not make replaying their capture expressions safe. Functions
/// as well as operations can require retention, for example because they log
/// or fail.
///
/// The discard proof sees through the named total intrinsics
/// ([`collect_total_foreign_callables`]) but not through arbitrary foreign
/// bodies, so a producing call that reaches a cross-package non-intrinsic
/// callable is declined rather than proven. That is conservative in the safe
/// direction, and a cross-package producer cannot yield a threadable closure
/// anyway (see [`downgrade_closures_to_dynamic`]).
#[allow(clippy::too_many_arguments, clippy::too_many_lines)]
fn resolve_callable_return(
    pkg: &Package,
    store: &PackageStore,
    caller_locals: &LocalState,
    item_id: ItemId,
    call_expr_id: ExprId,
    args_expr_id: ExprId,
    output_path: &[usize],
    depth: usize,
    allow_scoped_capture_exprs: bool,
    scoped_capture_vars: &FxHashSet<LocalVarId>,
    package_id: PackageId,
) -> CalleeLattice {
    let producer = StoreItemId::from((item_id.package, item_id.item));
    if caller_locals.active_returns.contains(&producer)
        || caller_locals.active_returns.len() >= MAX_RESOLVE_DEPTH
    {
        return CalleeLattice::Dynamic;
    }
    let callee_pkg = store.get(item_id.package);
    let callee_pkg_id = item_id.package;
    let item = callee_pkg.get_item(item_id.item);
    let ItemKind::Callable(decl) = &item.kind else {
        return CalleeLattice::Dynamic;
    };

    if !output_path_resolves_to_arrow(store, &decl.output, output_path) {
        return CalleeLattice::Dynamic;
    }
    if extract_arrow_params(
        &caller_locals.udt_metadata,
        callee_pkg,
        producer,
        decl.input,
    )
    .iter()
    .any(|param| !param.field_path.is_empty() && matches!(param.param_ty, Ty::Array(_)))
    {
        return CalleeLattice::Dynamic;
    }

    let (body_block_id, body_input) = match &decl.implementation {
        CallableImpl::Spec(spec_impl) => (
            spec_impl.body.block,
            spec_impl.body.input.unwrap_or(decl.input),
        ),
        CallableImpl::Intrinsic | CallableImpl::SimulatableIntrinsic(_) => {
            return CalleeLattice::Dynamic;
        }
    };

    let mut state = LocalState {
        udt_metadata: Rc::clone(&caller_locals.udt_metadata),
        owner: if caller_locals
            .clone_items
            .contains(&StoreItemId::from((item_id.package, item_id.item)))
        {
            CaptureScope::CloneScope(item_id.item)
        } else {
            CaptureScope::Callable(item_id.item)
        },
        clone_items: Rc::clone(&caller_locals.clone_items),
        callable: FxHashMap::default(),
        callable_sources: FxHashMap::default(),
        projected_sources: FxHashMap::default(),
        evaluated_callables: FxHashMap::default(),
        evaluated_callable_sources: FxHashMap::default(),
        evaluated_selections: FxHashMap::default(),
        exprs: FxHashMap::default(),
        condition_substitutions: FxHashMap::default(),
        active_returns: {
            let mut active = caller_locals.active_returns.as_ref().clone();
            active.insert(producer);
            Rc::new(active)
        },
        visible_bindings: {
            let mut bindings = FxHashSet::default();
            collect_pat_local_bindings(callee_pkg, body_input, &mut bindings);
            bindings
        },
        mutable_bindings: FxHashSet::default(),
        closure_capturable_var_types: collect_binding_types_from_pat(callee_pkg, body_input),
    };
    seed_param_bindings_from_call(
        pkg,
        callee_pkg,
        store,
        caller_locals,
        &mut state,
        body_input,
        args_expr_id,
        package_id,
        callee_pkg_id,
    );
    // Snapshot caller arguments before analyzing producer-local bindings.
    // Capture resolution must stop at a parameter rather than interpreting
    // the caller's local IDs in the producer's scope.
    let param_substitutions = state.condition_substitutions.clone();
    analyze_block_flow(
        callee_pkg,
        store,
        body_block_id,
        &mut state,
        callee_pkg_id,
        None,
    );

    let block = callee_pkg.get_block(body_block_id);
    let Some(&stmt_id) = block.stmts.last() else {
        return CalleeLattice::Dynamic;
    };
    let stmt = callee_pkg.get_stmt(stmt_id);
    let return_expr_id = match &stmt.kind {
        StmtKind::Expr(return_expr_id) => *return_expr_id,
        StmtKind::Semi(expr_id)
            if matches!(callee_pkg.get_expr(*expr_id).kind, ExprKind::Return(_)) =>
        {
            let ExprKind::Return(inner_expr_id) = callee_pkg.get_expr(*expr_id).kind else {
                unreachable!("guarded above")
            };
            inner_expr_id
        }
        _ => return CalleeLattice::Dynamic,
    };

    let resolved_return = resolve_callee_projection(
        callee_pkg,
        store,
        &state,
        return_expr_id,
        output_path,
        depth + 1,
        allow_scoped_capture_exprs,
        scoped_capture_vars,
        callee_pkg_id,
    );
    if resolved_return.has_unguarded_alternatives() {
        // A producer-local index is not a discriminator in its caller.
        return CalleeLattice::Dynamic;
    }
    let result = materialize_capture_exprs_from_state(
        callee_pkg,
        &state,
        &param_substitutions,
        caller_locals.owner,
        &caller_locals.mutable_bindings,
        resolved_return,
    );
    if callee_pkg_id == package_id {
        if matches!(&result, CalleeLattice::Multi(entries)
            if entries.iter().flat_map(|(_, guards)| guards).any(|&guard|
                !expr_is_safe_to_discard(pkg, package_id, guard)
                    || expr_reads_mutable_local(pkg, guard, &[], &caller_locals.mutable_bindings)
                    || !expr_is_in_scope(pkg, guard, &caller_locals.visible_bindings)))
        {
            // A pure mutable read is not a snapshot of the producer's argument.
            // Block-local guards also cannot escape to the later invocation.
            return CalleeLattice::Dynamic;
        }
        if return_guards_reference_producer_locals(
            callee_pkg,
            body_block_id,
            &param_substitutions,
            &result,
        ) {
            return CalleeLattice::Dynamic;
        }
        return decline_effectful_producer_closure(pkg, store, package_id, call_expr_id, result);
    }

    if matches!(&result, CalleeLattice::Multi(entries) if entries.iter().any(|(_, guards)| !guards.is_empty()))
    {
        // Guards carry package-local expression IDs; unlike global callable
        // identities, they cannot be consumed in the foreign caller's package.
        return CalleeLattice::Dynamic;
    }

    // A callable returned from a foreign body is consumed at the caller's call
    // site. A `Global` callee carries its own package, so it threads correctly
    // across packages. A `Closure`, however, is keyed only by a package-local
    // target id, so a closure produced in a foreign body cannot be threaded at
    // the caller's call site. Downgrade any such cross-package closure to
    // `Dynamic` (a clean diagnostic) rather than emitting a dangling target.
    downgrade_closures_to_dynamic(result)
}

/// Rebinding captures does not rebind return-unification guards. A guard that
/// still names producer locals cannot be evaluated in the caller, even if its
/// numeric local IDs happen to match caller bindings.
fn return_guards_reference_producer_locals(
    package: &Package,
    body: BlockId,
    param_substitutions: &FxHashMap<LocalVarId, ExprId>,
    result: &CalleeLattice,
) -> bool {
    let CalleeLattice::Multi(entries) = result else {
        return false;
    };
    let mut producer_exprs = FxHashSet::default();
    crate::walk_utils::for_each_expr_in_block(package, body, &mut |id, _| {
        producer_exprs.insert(id);
    });
    entries.iter().any(|(_, guards)| {
        guards.iter().any(|guard| {
            producer_exprs.contains(guard)
                && !param_substitutions.values().any(|expr| expr == guard)
                && expr_references_local(package, *guard)
        })
    })
}

/// Declines a producer-returned closure whose producing call cannot be deleted.
///
/// See the "effectful-producer decline" section on [`resolve_callable_return`]
/// for why this is the deciding question. Lattices carrying no `Closure` pass
/// through untouched: a `Global` entry names an item that already exists
/// independently of the producer, so dispatch can name it without rebuilding a
/// producer-owned capture environment. The original call's effects are still
/// governed by the consumption-site disposition checks.
///
/// The total-intrinsic set is collected here rather than threaded in from the
/// pass driver because every function between `analyze` and this point would
/// otherwise gain a parameter it does not use. The collection walks item
/// headers only — [`crate::walk_utils::extend_with_discardable_foreign_callables`], which walks
/// foreign bodies, is deliberately not run — and it runs only for a lattice
/// that actually carries a producer-returned closure, which is a rare shape.
fn decline_effectful_producer_closure(
    pkg: &Package,
    store: &PackageStore,
    package_id: PackageId,
    call_expr_id: ExprId,
    resolved: CalleeLattice,
) -> CalleeLattice {
    if !lattice_has_closure(&resolved) {
        return resolved;
    }
    if expr_is_safe_to_discard(pkg, package_id, call_expr_id) {
        return resolved;
    }
    let total_foreign = collect_total_foreign_callables(store);
    if expr_is_safe_to_discard_with_total_foreign(pkg, package_id, call_expr_id, &total_foreign) {
        return resolved;
    }
    CalleeLattice::Dynamic
}

/// Reports whether a lattice element carries at least one closure candidate.
fn lattice_has_closure(lattice: &CalleeLattice) -> bool {
    let is_closure = |cc: &ConcreteCallable| matches!(cc, ConcreteCallable::Closure { .. });
    match lattice {
        CalleeLattice::Single(cc) => is_closure(cc),
        CalleeLattice::Multi(entries) => entries.iter().any(|(cc, _)| is_closure(cc)),
        CalleeLattice::Dynamic | CalleeLattice::Bottom => false,
    }
}

/// Maps any `Closure` entries in a lattice element to `Dynamic`, leaving
/// `Global` entries intact. Used to drop cross-package closures that cannot be
/// threaded at a foreign caller's call site.
fn downgrade_closures_to_dynamic(lattice: CalleeLattice) -> CalleeLattice {
    let is_closure = |cc: &ConcreteCallable| matches!(cc, ConcreteCallable::Closure { .. });
    match lattice {
        CalleeLattice::Single(cc) if is_closure(&cc) => CalleeLattice::Dynamic,
        CalleeLattice::Multi(entries) if entries.iter().any(|(cc, _)| is_closure(cc)) => {
            CalleeLattice::Dynamic
        }
        other => other,
    }
}

/// Resolves a branch-guard variable to a constant boolean, if analysis recorded
/// a literal argument. Argument-local IDs belong to the caller and must not be
/// followed through the producer's local definitions or substitutions.
fn resolve_condition_literal(pkg: &Package, locals: &LocalState, expr_id: ExprId) -> Option<bool> {
    let ExprKind::Var(Res::Local(var), _) = &pkg.get_expr(expr_id).kind else {
        return None;
    };
    let argument = locals.condition_substitutions.get(var)?;
    match &pkg.get_expr(*argument).kind {
        ExprKind::Lit(Lit::Bool(value)) => Some(*value),
        _ => None,
    }
}

/// Rewrites a guard expression to its recorded substitution so a guard captured
/// in one scope is expressed with values available at the dispatch site.
/// Returns the original id when no substitution applies.
fn remap_condition_expr(pkg: &Package, locals: &LocalState, expr_id: ExprId) -> ExprId {
    let expr = pkg.get_expr(expr_id);
    if let ExprKind::Var(Res::Local(var), _) = &expr.kind
        && let Some(&replacement_expr_id) = locals.condition_substitutions.get(var)
    {
        replacement_expr_id
    } else {
        expr_id
    }
}

/// Materializes `CapturedVar::expr` fields for each capture appearing in a
/// `CalleeLattice` by resolving the capture's defining expression in the
/// callee's analyzed `LocalState`, substituting producing-function parameters
/// with the caller-scope argument expressions in `param_substitutions`, so
/// rewrite can re-emit the captures as caller-scope arguments.
/// An unresolved capture makes the entire lattice dynamic. Keeping an unknown
/// inside `Single` or `Multi` would let specialization discard that choice and
/// incorrectly retain only a known target from another branch.
fn materialize_capture_exprs_from_state(
    pkg: &Package,
    state: &LocalState,
    param_substitutions: &FxHashMap<LocalVarId, ExprId>,
    caller_owner: CaptureScope,
    caller_mutable_bindings: &FxHashSet<LocalVarId>,
    resolved: CalleeLattice,
) -> CalleeLattice {
    let materialize = |concrete| {
        materialize_capture_exprs_in_callable(
            pkg,
            state,
            param_substitutions,
            caller_owner,
            caller_mutable_bindings,
            concrete,
        )
    };
    match resolved {
        CalleeLattice::Single(concrete) => CalleeLattice::from_concrete(materialize(concrete)),
        CalleeLattice::Multi(entries) => {
            let mut materialized = Vec::with_capacity(entries.len());
            for (concrete, condition) in entries {
                let concrete = materialize(concrete);
                if matches!(concrete, ConcreteCallable::Dynamic) {
                    return CalleeLattice::Dynamic;
                }
                // Return analysis has already substituted producer guards.
                // A second substitution could reinterpret caller-local IDs.
                materialized.push((concrete, condition));
            }
            CalleeLattice::Multi(materialized)
        }
        other => other,
    }
}

fn expr_reads_mutable_local(
    pkg: &Package,
    expr_id: ExprId,
    substitutions: &[CaptureSubstitution],
    caller_mutable_bindings: &FxHashSet<LocalVarId>,
) -> bool {
    caller_mutable_bindings
        .iter()
        .any(|&local| capture_expr_reads_local(pkg, expr_id, substitutions, local))
}

/// Resolves each closure capture to a caller-scope expression. For a
/// partial-application closure returned across a function boundary, the
/// capture references a producing-function parameter; this walks the callee
/// `state` from the capture var, stops at the first producing-function
/// parameter, and substitutes the caller-scope argument bound to it.
fn materialize_capture_exprs_in_callable(
    pkg: &Package,
    state: &LocalState,
    param_substitutions: &FxHashMap<LocalVarId, ExprId>,
    caller_owner: CaptureScope,
    caller_mutable_bindings: &FxHashSet<LocalVarId>,
    concrete: ConcreteCallable,
) -> ConcreteCallable {
    match concrete {
        ConcreteCallable::Closure {
            target,
            mut captures,
            functor,
        } => {
            for capture in &mut captures {
                if capture.local.scope != state.owner {
                    continue;
                }
                if let Some(expr) = capture.expr {
                    if !rebind_capture_expression(
                        pkg,
                        state,
                        param_substitutions,
                        expr,
                        &mut capture.caller_substitutions,
                    ) {
                        return ConcreteCallable::Dynamic;
                    }
                } else {
                    let Some(resolved) = resolve_capture_to_caller(
                        pkg,
                        state,
                        param_substitutions,
                        capture.local.var,
                    ) else {
                        continue;
                    };
                    match resolved {
                        ResolvedCaptureExpr::Caller(expr) => {
                            if capture_expr_contains_operation_call(pkg, expr) {
                                return ConcreteCallable::Dynamic;
                            }
                            capture.expr = Some(expr);
                        }
                        ResolvedCaptureExpr::Producer(expr) => {
                            if !rebind_capture_expression(
                                pkg,
                                state,
                                param_substitutions,
                                expr,
                                &mut capture.caller_substitutions,
                            ) {
                                return ConcreteCallable::Dynamic;
                            }
                            capture.expr = Some(expr);
                        }
                    }
                }
                if capture.expr.is_some_and(|expr| {
                    expr_reads_mutable_local(
                        pkg,
                        expr,
                        &capture.caller_substitutions,
                        caller_mutable_bindings,
                    )
                }) {
                    return ConcreteCallable::Dynamic;
                }
                capture.local.scope = caller_owner;
            }

            ConcreteCallable::Closure {
                target,
                captures,
                functor,
            }
        }
        other => other,
    }
}

/// Extends only the current caller's leaves. The original expression and earlier
/// substitutions still belong to their own scopes, even if local IDs coincide.
fn rebind_capture_expression(
    pkg: &Package,
    state: &LocalState,
    param_substitutions: &FxHashMap<LocalVarId, ExprId>,
    expr: ExprId,
    substitutions: &mut Vec<CaptureSubstitution>,
) -> bool {
    if substitutions.is_empty() {
        let rebound = collect_compound_capture_substitutions(pkg, state, param_substitutions, expr);
        if compound_literal_has_residual_leak(pkg, &rebound, expr) {
            return false;
        }
        *substitutions = rebound;
        true
    } else {
        substitutions.iter_mut().all(|substitution| {
            rebind_capture_expression(
                pkg,
                state,
                param_substitutions,
                substitution.expr,
                &mut substitution.substitutions,
            )
        })
    }
}

enum ResolvedCaptureExpr {
    /// A parameter's argument is already in caller scope; do not resolve its
    /// numeric local IDs through the producer's bindings.
    Caller(ExprId),
    /// An initializer still owned by the producer needs substitution first.
    Producer(ExprId),
}

fn capture_expr_contains_operation_call(pkg: &Package, expr: ExprId) -> bool {
    let mut found = false;
    crate::walk_utils::for_each_expr(pkg, expr, &mut |_, expr| {
        if let ExprKind::Call(callee, _) = expr.kind
            && !call_callee_is_pure_function(pkg, callee)
        {
            found = true;
        }
    });
    found
}

/// Resolves a closure capture variable to an expression, retaining whether that
/// expression belongs to the caller or still needs producer-local substitution.
///
/// Walks `Var(Local)` indirection through the callee's analyzed `state`
/// starting from `var`. When the walk reaches a producing-function parameter
/// it returns the caller-scope argument expression bound to that parameter at
/// the call site. Checking `param_substitutions` first is essential: the
/// callee body's local bindings can collide with caller-scope `LocalVarId`s,
/// so following the merged `state.exprs` past a parameter would misinterpret
/// a caller-scope id as a callee-scope one. Returns the terminal expression
/// when the walk ends at a non-variable, or `None` when nothing is resolvable.
fn resolve_capture_to_caller(
    pkg: &Package,
    state: &LocalState,
    param_substitutions: &FxHashMap<LocalVarId, ExprId>,
    var: LocalVarId,
) -> Option<ResolvedCaptureExpr> {
    let mut current = var;
    for _ in 0..MAX_RESOLVE_DEPTH {
        if let Some(&arg_expr_id) = param_substitutions.get(&current) {
            return Some(ResolvedCaptureExpr::Caller(arg_expr_id));
        }
        let &expr_id = state.exprs.get(&current)?;
        let expr = pkg.get_expr(expr_id);
        if let ExprKind::Var(Res::Local(next), _) = &expr.kind
            && *next != current
        {
            current = *next;
            continue;
        }
        return Some(ResolvedCaptureExpr::Producer(expr_id));
    }
    None
}

/// Collects the caller-scope substitutions needed to reconstruct a
/// producer-scope compound-literal capture in the caller.
///
/// Recurses through the expression kinds supported by capture reconstruction
/// (compound containers, function calls, binary/unary operators, field and index
/// accessors, index/field updates, and ranges) and, for each inner
/// `Var(Res::Local(var))` leaf, resolves `var` to its caller-scope argument
/// expression via [`resolve_capture_to_caller`]. A producer-local initializer
/// receives its own nested substitutions before it can replace the reference.
/// Entries are deduplicated by producer-local `LocalVarId`. Leaves that do not
/// resolve to a distinct caller-scope expression are left untouched. Kinds
/// outside that set are not recursed, so any producer leaf reachable only
/// through them is left for [`compound_literal_has_residual_leak`] to detect.
fn collect_compound_capture_substitutions(
    pkg: &Package,
    state: &LocalState,
    param_substitutions: &FxHashMap<LocalVarId, ExprId>,
    expr_id: ExprId,
) -> Vec<CaptureSubstitution> {
    let mut substitutions = Vec::new();
    collect_compound_capture_substitutions_into(
        pkg,
        state,
        param_substitutions,
        expr_id,
        &mut substitutions,
    );
    substitutions
}

/// Recursive worker for [`collect_compound_capture_substitutions`] that walks
/// `expr_id` and appends scoped replacement expressions to `substitutions`.
///
/// Records each producer local at most once. Function calls pass the
/// callable-kind gate; operation calls are left for
/// [`compound_literal_has_residual_leak`] to reject. This is substitution
/// discovery, not a proof that evaluating a function has no observable effects.
#[allow(clippy::too_many_lines)]
fn collect_compound_capture_substitutions_into(
    pkg: &Package,
    state: &LocalState,
    param_substitutions: &FxHashMap<LocalVarId, ExprId>,
    expr_id: ExprId,
    substitutions: &mut Vec<CaptureSubstitution>,
) {
    let expr = pkg.get_expr(expr_id);
    match &expr.kind {
        ExprKind::Var(Res::Local(var), _) => {
            if substitutions
                .iter()
                .any(|substitution| substitution.local == *var)
            {
                return;
            }
            if let Some(resolved) = resolve_capture_to_caller(pkg, state, param_substitutions, *var)
            {
                let (expr, nested) = match resolved {
                    ResolvedCaptureExpr::Caller(expr) => {
                        if capture_expr_contains_operation_call(pkg, expr) {
                            return;
                        }
                        (expr, Vec::new())
                    }
                    ResolvedCaptureExpr::Producer(expr) if expr != expr_id => {
                        let mut nested = Vec::new();
                        if !rebind_capture_expression(
                            pkg,
                            state,
                            param_substitutions,
                            expr,
                            &mut nested,
                        ) {
                            return;
                        }
                        (expr, nested)
                    }
                    ResolvedCaptureExpr::Producer(_) => return,
                };
                substitutions.push(CaptureSubstitution {
                    local: *var,
                    expr,
                    substitutions: nested,
                });
            }
        }
        ExprKind::Tuple(elements) | ExprKind::Array(elements) | ExprKind::ArrayLit(elements) => {
            for &elem in elements {
                collect_compound_capture_substitutions_into(
                    pkg,
                    state,
                    param_substitutions,
                    elem,
                    substitutions,
                );
            }
        }
        ExprKind::ArrayRepeat(value, size) => {
            collect_compound_capture_substitutions_into(
                pkg,
                state,
                param_substitutions,
                *value,
                substitutions,
            );
            collect_compound_capture_substitutions_into(
                pkg,
                state,
                param_substitutions,
                *size,
                substitutions,
            );
        }
        ExprKind::Struct(_, copy, fields) => {
            if let Some(copy_id) = copy {
                collect_compound_capture_substitutions_into(
                    pkg,
                    state,
                    param_substitutions,
                    *copy_id,
                    substitutions,
                );
            }
            for field in fields {
                collect_compound_capture_substitutions_into(
                    pkg,
                    state,
                    param_substitutions,
                    field.value,
                    substitutions,
                );
            }
        }
        // Only function calls pass this structural gate. Operation calls are
        // rejected by the residual-leak check, even without producer locals.
        ExprKind::Call(callee, arg) if call_callee_is_pure_function(pkg, *callee) => {
            collect_compound_capture_substitutions_into(
                pkg,
                state,
                param_substitutions,
                *callee,
                substitutions,
            );
            collect_compound_capture_substitutions_into(
                pkg,
                state,
                param_substitutions,
                *arg,
                substitutions,
            );
        }
        ExprKind::BinOp(_, lhs, rhs) => {
            collect_compound_capture_substitutions_into(
                pkg,
                state,
                param_substitutions,
                *lhs,
                substitutions,
            );
            collect_compound_capture_substitutions_into(
                pkg,
                state,
                param_substitutions,
                *rhs,
                substitutions,
            );
        }
        ExprKind::UnOp(_, operand) => {
            collect_compound_capture_substitutions_into(
                pkg,
                state,
                param_substitutions,
                *operand,
                substitutions,
            );
        }
        ExprKind::Field(base, _) => {
            collect_compound_capture_substitutions_into(
                pkg,
                state,
                param_substitutions,
                *base,
                substitutions,
            );
        }
        ExprKind::Index(base, index) => {
            collect_compound_capture_substitutions_into(
                pkg,
                state,
                param_substitutions,
                *base,
                substitutions,
            );
            collect_compound_capture_substitutions_into(
                pkg,
                state,
                param_substitutions,
                *index,
                substitutions,
            );
        }
        ExprKind::UpdateIndex(container, index, value) => {
            collect_compound_capture_substitutions_into(
                pkg,
                state,
                param_substitutions,
                *container,
                substitutions,
            );
            collect_compound_capture_substitutions_into(
                pkg,
                state,
                param_substitutions,
                *index,
                substitutions,
            );
            collect_compound_capture_substitutions_into(
                pkg,
                state,
                param_substitutions,
                *value,
                substitutions,
            );
        }
        ExprKind::UpdateField(record, _, value) => {
            collect_compound_capture_substitutions_into(
                pkg,
                state,
                param_substitutions,
                *record,
                substitutions,
            );
            collect_compound_capture_substitutions_into(
                pkg,
                state,
                param_substitutions,
                *value,
                substitutions,
            );
        }
        ExprKind::Range(start, step, end) => {
            for &part in [start, step, end].into_iter().flatten() {
                collect_compound_capture_substitutions_into(
                    pkg,
                    state,
                    param_substitutions,
                    part,
                    substitutions,
                );
            }
        }
        ExprKind::Parallel(limit, body) => {
            if let Some(limit_id) = limit {
                collect_compound_capture_substitutions_into(
                    pkg,
                    state,
                    param_substitutions,
                    *limit_id,
                    substitutions,
                );
            }
            collect_compound_capture_substitutions_into(
                pkg,
                state,
                param_substitutions,
                *body,
                substitutions,
            );
        }
        ExprKind::Assign(..)
        | ExprKind::AssignOp(..)
        | ExprKind::AssignField(..)
        | ExprKind::AssignIndex(..)
        | ExprKind::Block(..)
        | ExprKind::Call(..)
        | ExprKind::Closure(..)
        | ExprKind::Fail(..)
        | ExprKind::Hole
        | ExprKind::If(..)
        | ExprKind::Lit(..)
        | ExprKind::Return(..)
        | ExprKind::String(..)
        | ExprKind::Var(..)
        | ExprKind::While(..) => {}
    }
}

/// Checks only whether the callee's arrow type has function kind.
///
/// Despite the name, this does not inspect the body or prove purity: Q#
/// functions cannot perform quantum operations, but can log with `Message`
/// or fail. A `true` result alone does not justify moving or duplicating a call.
fn call_callee_is_pure_function(pkg: &Package, callee: ExprId) -> bool {
    matches!(
        &pkg.get_expr(callee).ty,
        Ty::Arrow(arrow) if arrow.kind == CallableKind::Function
    )
}

/// Reports whether rebuilding a captured compound literal in the caller would
/// leave an unresolved producer local behind.
///
/// Supported compound forms are checked recursively, including calls whose
/// callee has function kind. A `Var(Res::Local(var))` leaf is a leak when `var` has no
/// recorded substitution. Any leaf inside a kind the clone keeps verbatim — a
/// block, closure, assignment, or control-flow expression — counts as a leak
/// whenever it references a producer local. Operation calls are rejected even
/// when they contain no such reference.
///
/// The recursion must stay compatible with substitution collection and cloning.
/// Recursing fewer kinds would wrongly decline captures that can be rebuilt;
/// recursing more would accept a residue that cannot be represented in caller
/// scope.
fn compound_literal_has_residual_leak(
    pkg: &Package,
    substitutions: &[CaptureSubstitution],
    expr_id: ExprId,
) -> bool {
    match &pkg.get_expr(expr_id).kind {
        ExprKind::Var(Res::Local(var), _) => !substitutions
            .iter()
            .any(|substitution| substitution.local == *var),
        ExprKind::Tuple(elems) | ExprKind::Array(elems) | ExprKind::ArrayLit(elems) => elems
            .iter()
            .any(|&elem| compound_literal_has_residual_leak(pkg, substitutions, elem)),
        ExprKind::ArrayRepeat(value, size) => {
            compound_literal_has_residual_leak(pkg, substitutions, *value)
                || compound_literal_has_residual_leak(pkg, substitutions, *size)
        }
        ExprKind::Struct(_, copy, fields) => {
            copy.is_some_and(|copy| compound_literal_has_residual_leak(pkg, substitutions, copy))
                || fields.iter().any(|field| {
                    compound_literal_has_residual_leak(pkg, substitutions, field.value)
                })
        }
        ExprKind::Call(callee, arg) if call_callee_is_pure_function(pkg, *callee) => {
            compound_literal_has_residual_leak(pkg, substitutions, *callee)
                || compound_literal_has_residual_leak(pkg, substitutions, *arg)
        }
        // Non-pure calls cannot be relocated while rebuilding a captured
        // compound literal in the caller, even when the call has no producer
        // locals to leak. Decline the closure instead of duplicating or moving
        // operation effects.
        ExprKind::Call(..) => true,
        ExprKind::BinOp(_, lhs, rhs) => {
            compound_literal_has_residual_leak(pkg, substitutions, *lhs)
                || compound_literal_has_residual_leak(pkg, substitutions, *rhs)
        }
        ExprKind::UnOp(_, operand) => {
            compound_literal_has_residual_leak(pkg, substitutions, *operand)
        }
        ExprKind::Field(base, _) => compound_literal_has_residual_leak(pkg, substitutions, *base),
        ExprKind::Index(base, index) => {
            compound_literal_has_residual_leak(pkg, substitutions, *base)
                || compound_literal_has_residual_leak(pkg, substitutions, *index)
        }
        ExprKind::UpdateIndex(container, index, value) => {
            compound_literal_has_residual_leak(pkg, substitutions, *container)
                || compound_literal_has_residual_leak(pkg, substitutions, *index)
                || compound_literal_has_residual_leak(pkg, substitutions, *value)
        }
        ExprKind::UpdateField(record, _, value) => {
            compound_literal_has_residual_leak(pkg, substitutions, *record)
                || compound_literal_has_residual_leak(pkg, substitutions, *value)
        }
        ExprKind::Range(start, step, end) => [start, step, end]
            .into_iter()
            .flatten()
            .any(|&part| compound_literal_has_residual_leak(pkg, substitutions, part)),
        ExprKind::Parallel(limit, body) => {
            limit.is_some_and(|limit| compound_literal_has_residual_leak(pkg, substitutions, limit))
                || compound_literal_has_residual_leak(pkg, substitutions, *body)
        }
        // These kinds are kept verbatim by the clone, so an embedded producer
        // local cannot be rebound by the reconstruction.
        ExprKind::Assign(..)
        | ExprKind::AssignOp(..)
        | ExprKind::AssignField(..)
        | ExprKind::AssignIndex(..)
        | ExprKind::Block(..)
        | ExprKind::Closure(..)
        | ExprKind::Fail(..)
        | ExprKind::Hole
        | ExprKind::If(..)
        | ExprKind::Lit(..)
        | ExprKind::Return(..)
        | ExprKind::String(..)
        | ExprKind::Var(..)
        | ExprKind::While(..) => expr_references_local(pkg, expr_id),
    }
}

/// Reports whether `expr_id` transitively reads a local or captures one in a closure.
///
/// A sound deep scan over every expression kind (via the FIR `Visitor`), used
/// by [`compound_literal_has_residual_leak`] on the verbatim-cloned leaves so
/// no producer local can slip past the decline guard.
fn expr_references_local(pkg: &Package, expr_id: ExprId) -> bool {
    let mut finder = LocalVarFinder {
        package: pkg,
        found: false,
    };
    finder.visit_expr(expr_id);
    finder.found
}

/// FIR `Visitor` that short-circuits on the first local read or nonempty closure
/// capture list reached from a starting expression.
struct LocalVarFinder<'a> {
    package: &'a Package,
    found: bool,
}

impl<'a> Visitor<'a> for LocalVarFinder<'a> {
    fn visit_expr(&mut self, expr: ExprId) {
        if self.found {
            return;
        }
        let kind = &self.package.get_expr(expr).kind;
        if matches!(kind, ExprKind::Var(Res::Local(_), _))
            || matches!(kind, ExprKind::Closure(captures, _) if !captures.is_empty())
        {
            self.found = true;
            return;
        }
        visit::walk_expr(self, expr);
    }

    fn get_block(&self, id: BlockId) -> &'a Block {
        self.package.get_block(id)
    }

    fn get_expr(&self, id: ExprId) -> &'a Expr {
        self.package.get_expr(id)
    }

    fn get_pat(&self, id: PatId) -> &'a Pat {
        self.package.get_pat(id)
    }

    fn get_stmt(&self, id: StmtId) -> &'a Stmt {
        self.package.get_stmt(id)
    }
}

/// Seeds the callable-flow lattice for a HOF with the concrete callables
/// bound to its arrow parameters at a specific call site, enabling
/// reaching-def analysis to track parameter-forwarding chains.
#[allow(clippy::too_many_arguments)]
fn seed_param_bindings_from_call(
    caller_package: &Package,
    hof_package: &Package,
    store: &PackageStore,
    caller_locals: &LocalState,
    state: &mut LocalState,
    pat_id: PatId,
    arg_expr_id: ExprId,
    caller_package_id: PackageId,
    hof_package_id: PackageId,
) {
    let pat = hof_package.get_pat(pat_id);
    match &pat.kind {
        PatKind::Bind(ident) => {
            // Caller expressions are not producer-local initializers: overlapping
            // local IDs must be resolved only through the substitution map.
            // Foreign expression IDs must never enter this package-local map.
            if caller_package_id == hof_package_id {
                state.condition_substitutions.insert(ident.id, arg_expr_id);
            }
            if matches!(pat.ty, Ty::Arrow(_)) {
                let lattice = resolve_callee(
                    caller_package,
                    store,
                    caller_locals,
                    arg_expr_id,
                    0,
                    true,
                    &FxHashSet::default(),
                    caller_package_id,
                );
                let lattice = if caller_package_id == hof_package_id
                    || matches!(
                        lattice,
                        CalleeLattice::Single(ConcreteCallable::Global { .. })
                    ) {
                    lattice
                } else {
                    // Closures and branch guards carry package-local IDs.
                    CalleeLattice::Dynamic
                };
                state.callable.insert(
                    ident.id,
                    local_callable_value(store, caller_package, caller_package_id, lattice),
                );
                if caller_package_id == hof_package_id {
                    state.callable_sources.insert(ident.id, arg_expr_id);
                }
            }
        }
        PatKind::Tuple(sub_pats) => {
            let arg_expr = caller_package.get_expr(arg_expr_id);
            if let ExprKind::Tuple(arg_elems) = &arg_expr.kind
                && sub_pats.len() == arg_elems.len()
            {
                for (&sub_pat_id, &arg_elem_id) in sub_pats.iter().zip(arg_elems.iter()) {
                    seed_param_bindings_from_call(
                        caller_package,
                        hof_package,
                        store,
                        caller_locals,
                        state,
                        sub_pat_id,
                        arg_elem_id,
                        caller_package_id,
                        hof_package_id,
                    );
                }
            }
        }
        PatKind::Discard => {}
    }
}

/// Applies an outer functor application to a resolved callable.
fn apply_outer_functor_cc(resolved: ConcreteCallable, outer: FunctorApp) -> ConcreteCallable {
    match resolved {
        ConcreteCallable::Global { item_id, functor } => ConcreteCallable::Global {
            item_id,
            functor: compose_functors(&outer, &functor),
        },
        ConcreteCallable::Closure {
            target,
            captures,
            functor,
        } => ConcreteCallable::Closure {
            target,
            captures,
            functor: compose_functors(&outer, &functor),
        },
        ConcreteCallable::Dynamic => ConcreteCallable::Dynamic,
    }
}

/// Applies an outer functor application to all entries in a lattice element.
fn apply_outer_functor_lattice(resolved: CalleeLattice, outer: FunctorApp) -> CalleeLattice {
    if outer == FunctorApp::default() {
        return resolved;
    }
    match resolved {
        CalleeLattice::Single(cc) => CalleeLattice::Single(apply_outer_functor_cc(cc, outer)),
        CalleeLattice::Multi(entries) => CalleeLattice::Multi(
            entries
                .into_iter()
                .map(|(cc, cond)| (apply_outer_functor_cc(cc, outer), cond))
                .collect(),
        ),
        other => other,
    }
}

/// Resolves a field access expression to the initialiser `ExprId` of that
/// field within a struct construction. Traces through immutable locals and
/// nested field accesses to locate the struct construction site.
fn resolve_struct_field(
    pkg: &Package,
    store: &PackageStore,
    locals: &LocalState,
    inner_expr_id: ExprId,
    path: &FieldPath,
    depth: usize,
) -> Option<ExprId> {
    if depth > MAX_RESOLVE_DEPTH || !selection_can_be_replayed(locals, inner_expr_id) {
        return None;
    }
    let inner_expr = pkg.get_expr(inner_expr_id);
    match &inner_expr.kind {
        ExprKind::Tuple(elements) => {
            let (&field_index, rest) = path.indices.split_first()?;
            let &field_expr_id = elements.get(field_index)?;
            if rest.is_empty() {
                Some(field_expr_id)
            } else {
                resolve_struct_field(
                    pkg,
                    store,
                    locals,
                    field_expr_id,
                    &FieldPath {
                        indices: rest.to_vec(),
                    },
                    depth + 1,
                )
            }
        }
        ExprKind::Struct(_, _, fields) => extract_field_value(fields, path),
        ExprKind::Call(callee_id, args_id) if is_type_constructor(pkg, store, *callee_id) => {
            resolve_struct_field(pkg, store, locals, *args_id, path, depth + 1)
        }
        ExprKind::Var(Res::Local(var), _) => {
            if matches!(locals.callable.get(var), Some(CalleeLattice::Dynamic)) {
                return None;
            }
            let &init_id = locals.exprs.get(var)?;
            resolve_struct_field(pkg, store, locals, init_id, path, depth + 1)
        }
        ExprKind::Field(nested_inner_id, Field::Path(nested_path)) => {
            // Two-level field access: resolve the outer field to get the inner
            // struct expression, then resolve the target field within that.
            let intermediate_id =
                resolve_struct_field(pkg, store, locals, *nested_inner_id, nested_path, depth + 1)?;
            resolve_struct_field(pkg, store, locals, intermediate_id, path, depth + 1)
        }
        _ => None,
    }
}

fn is_type_constructor(pkg: &Package, store: &PackageStore, expr_id: ExprId) -> bool {
    let ExprKind::Var(Res::Item(item_id), _) = pkg.get_expr(expr_id).kind else {
        return false;
    };
    matches!(
        store.get(item_id.package).get_item(item_id.item).kind,
        ItemKind::Ty(..)
    )
}

/// Returns whether an index expression is a range, which makes the enclosing
/// `Index(array, index)` a slice of the array rather than one of its elements.
fn index_selects_slice(pkg: &Package, index_expr_id: ExprId) -> bool {
    matches!(
        pkg.get_expr(index_expr_id).ty,
        Ty::Prim(Prim::Range | Prim::RangeFrom | Prim::RangeTo | Prim::RangeFull)
    )
}

/// Resolves a single `Index(array, index)` expression to the concrete
/// callable at the indexed position when both the array and index are
/// statically known.
fn resolve_indexed_array_element(
    pkg: &Package,
    store: &PackageStore,
    locals: &LocalState,
    array_expr_id: ExprId,
    index_expr_id: ExprId,
    depth: usize,
) -> Option<ExprId> {
    if depth > MAX_RESOLVE_DEPTH {
        return None;
    }

    let index = resolve_static_int_expr(pkg, locals, index_expr_id, depth + 1)?;
    let length = resolve_array_elements(pkg, store, locals, array_expr_id, depth + 1)?.len();
    let index = normalize_index(length, index)?;
    resolve_array_element_at_index(pkg, store, locals, array_expr_id, index, depth + 1)
}

/// Resolves an `Index(array, index)` where the array is known but the
/// index may vary, returning the concrete candidates in element order.
/// Each element must resolve to exactly one callable. Alternatives for one
/// slot are not additional array elements. Unresolved elements, an empty array,
/// or exceeding `MULTI_CAP` cause this helper to return `None`.
#[allow(clippy::too_many_arguments)]
fn resolve_indexed_callable_candidates(
    pkg: &Package,
    store: &PackageStore,
    locals: &LocalState,
    array_expr_id: ExprId,
    path: &[usize],
    depth: usize,
    allow_scoped_capture_exprs: bool,
    scoped_capture_vars: &FxHashSet<LocalVarId>,
    package_id: PackageId,
) -> Option<Vec<ConcreteCallable>> {
    let element_expr_ids = resolve_array_elements(pkg, store, locals, array_expr_id, depth + 1)?;
    let mut candidates = Vec::new();

    for elem_expr_id in element_expr_ids {
        let elem_allow_scoped_capture_exprs = allow_scoped_capture_exprs
            || matches!(
                pkg.get_expr(elem_expr_id).kind,
                ExprKind::Block(_) | ExprKind::If(_, _, _)
            );
        let resolved = resolve_callee_projection(
            pkg,
            store,
            locals,
            elem_expr_id,
            path,
            depth + 1,
            elem_allow_scoped_capture_exprs,
            scoped_capture_vars,
            package_id,
        );

        match resolved {
            CalleeLattice::Single(callable) => {
                candidates.push(callable);
            }
            CalleeLattice::Multi(_) | CalleeLattice::Bottom | CalleeLattice::Dynamic => {
                return None;
            }
        }

        if candidates.len() > super::types::MULTI_CAP {
            return None;
        }
    }

    (!candidates.is_empty()).then_some(candidates)
}

/// Finds the element expression IDs of a literal array or tuple through
/// supported local, block, return, and struct-field wrappers. This does not
/// resolve the callable values of the elements.
fn resolve_array_elements(
    pkg: &Package,
    store: &PackageStore,
    locals: &LocalState,
    expr_id: ExprId,
    depth: usize,
) -> Option<Vec<ExprId>> {
    if depth > MAX_RESOLVE_DEPTH {
        return None;
    }

    let expr = pkg.get_expr(expr_id);
    match &expr.kind {
        ExprKind::Array(elements) | ExprKind::ArrayLit(elements) | ExprKind::Tuple(elements) => {
            Some(elements.clone())
        }
        ExprKind::Var(Res::Local(var), _) => locals.exprs.get(var).and_then(|&init_expr_id| {
            resolve_array_elements(pkg, store, locals, init_expr_id, depth + 1)
        }),
        ExprKind::Block(block_id) => {
            let block = pkg.get_block(*block_id);
            let stmt_id = *block.stmts.last()?;
            let stmt = pkg.get_stmt(stmt_id);
            let tail_expr_id = match &stmt.kind {
                StmtKind::Expr(expr_id) | StmtKind::Semi(expr_id) => *expr_id,
                _ => return None,
            };
            resolve_array_elements(pkg, store, locals, tail_expr_id, depth + 1)
        }
        ExprKind::Return(inner_expr_id) => {
            resolve_array_elements(pkg, store, locals, *inner_expr_id, depth + 1)
        }
        ExprKind::Field(inner_expr_id, Field::Path(path)) => {
            let field_value_id =
                resolve_struct_field(pkg, store, locals, *inner_expr_id, path, depth + 1)?;
            resolve_array_elements(pkg, store, locals, field_value_id, depth + 1)
        }
        _ => None,
    }
}

/// Resolves the element at a specific static index within an array-literal
/// expression through supported wrappers.
fn resolve_array_element_at_index(
    pkg: &Package,
    store: &PackageStore,
    locals: &LocalState,
    expr_id: ExprId,
    index: usize,
    depth: usize,
) -> Option<ExprId> {
    if depth > MAX_RESOLVE_DEPTH {
        return None;
    }

    let expr = pkg.get_expr(expr_id);
    match &expr.kind {
        ExprKind::Array(elements) | ExprKind::ArrayLit(elements) | ExprKind::Tuple(elements) => {
            elements.get(index).copied()
        }
        ExprKind::Var(Res::Local(var), _) => locals.exprs.get(var).and_then(|&init_expr_id| {
            resolve_array_element_at_index(pkg, store, locals, init_expr_id, index, depth + 1)
        }),
        ExprKind::Block(block_id) => {
            let block = pkg.get_block(*block_id);
            let stmt_id = *block.stmts.last()?;
            let stmt = pkg.get_stmt(stmt_id);
            let tail_expr_id = match &stmt.kind {
                StmtKind::Expr(expr_id) | StmtKind::Semi(expr_id) => *expr_id,
                _ => return None,
            };
            resolve_array_element_at_index(pkg, store, locals, tail_expr_id, index, depth + 1)
        }
        ExprKind::Return(inner_expr_id) => {
            resolve_array_element_at_index(pkg, store, locals, *inner_expr_id, index, depth + 1)
        }
        ExprKind::Field(inner_expr_id, Field::Path(path)) => {
            let field_value_id =
                resolve_struct_field(pkg, store, locals, *inner_expr_id, path, depth + 1)?;
            resolve_array_element_at_index(pkg, store, locals, field_value_id, index, depth + 1)
        }
        _ => None,
    }
}

/// Attempts to reduce an expression to a compile-time integer value so that
/// indexed lookups can locate their source element statically.
fn resolve_static_int_expr(
    pkg: &Package,
    locals: &LocalState,
    expr_id: ExprId,
    depth: usize,
) -> Option<i64> {
    if depth > MAX_RESOLVE_DEPTH {
        return None;
    }

    let expr = pkg.get_expr(expr_id);
    match &expr.kind {
        ExprKind::Lit(Lit::Int(value)) => Some(*value),
        ExprKind::Var(Res::Local(var), _) => locals.exprs.get(var).and_then(|&init_expr_id| {
            resolve_static_int_expr(pkg, locals, init_expr_id, depth + 1)
        }),
        ExprKind::Block(block_id) => {
            let block = pkg.get_block(*block_id);
            let stmt_id = *block.stmts.last()?;
            let stmt = pkg.get_stmt(stmt_id);
            let tail_expr_id = match &stmt.kind {
                StmtKind::Expr(expr_id) | StmtKind::Semi(expr_id) => *expr_id,
                _ => return None,
            };
            resolve_static_int_expr(pkg, locals, tail_expr_id, depth + 1)
        }
        ExprKind::Return(inner_expr_id) => {
            resolve_static_int_expr(pkg, locals, *inner_expr_id, depth + 1)
        }
        ExprKind::UnOp(UnOp::Neg, inner_expr_id) => {
            resolve_static_int_expr(pkg, locals, *inner_expr_id, depth + 1).map(i64::wrapping_neg)
        }
        _ => None,
    }
}

/// Extracts the value `ExprId` for a field from a struct construction's field
/// assignments by matching on the first index of the access path.
fn extract_field_value(fields: &[FieldAssign], path: &FieldPath) -> Option<ExprId> {
    let target_index = path.indices.first()?;
    for fa in fields {
        if let Field::Path(fa_path) = &fa.field
            && fa_path.indices.first() == Some(target_index)
        {
            return Some(fa.value);
        }
    }
    None
}

/// Resolves the types of captured variables in a closure expression.
pub(super) fn resolve_captures(
    pkg: &Package,
    locals: &LocalState,
    captured_vars: &[LocalVarId],
    scoped_capture_vars: &FxHashSet<LocalVarId>,
) -> Option<Vec<CapturedVar>> {
    captured_vars
        .iter()
        .map(|&var| {
            let ty = find_local_var_type(pkg, locals, var)?;
            let expr = resolve_known_callable_capture_expr(pkg, locals, var)
                .or_else(|| resolve_scoped_capture_expr(pkg, locals, var, scoped_capture_vars));
            let static_callable = match (&ty, locals.callable.get(&var)) {
                (
                    Ty::Arrow(arrow),
                    Some(CalleeLattice::Single(ConcreteCallable::Global { item_id, functor })),
                ) if !locals.udt_metadata.contains_arrow(&arrow.input)
                    && expr.is_none_or(|expr| expr_is_safe_to_discard(pkg, pkg.id, expr)) =>
                {
                    Some((*item_id, *functor))
                }
                _ => None,
            };
            Some(CapturedVar {
                local: ScopedLocal::new(var, locals.owner),
                ty,
                static_callable,
                expr,
                caller_substitutions: Vec::new(),
            })
        })
        .collect()
}

/// Returns the initializer expression bound to `var` when it resolves to a
/// statically-known callable value (see [`is_known_callable_capture_expr`]),
/// retained as an expression operand. Embedding eligibility is recorded
/// separately in `CapturedVar::static_callable`.
fn resolve_known_callable_capture_expr(
    pkg: &Package,
    locals: &LocalState,
    var: LocalVarId,
) -> Option<ExprId> {
    let expr_id = *locals.exprs.get(&var)?;
    is_known_callable_capture_expr(pkg, locals, expr_id, 0).then_some(expr_id)
}

/// Tests whether an expression is a statically-known callable value: a
/// non-generic item reference, a capture-free closure, or a local that forwards
/// (through `LocalState`) to one of those.
///
/// Recursion is bounded by `MAX_RESOLVE_DEPTH` and guards against a local that
/// refers back to itself, so a forwarding chain cannot loop.
fn is_known_callable_capture_expr(
    pkg: &Package,
    locals: &LocalState,
    expr_id: ExprId,
    depth: usize,
) -> bool {
    if depth > MAX_RESOLVE_DEPTH {
        return false;
    }
    let (base_id, _) = peel_body_functors(pkg, expr_id);
    match &pkg.get_expr(base_id).kind {
        ExprKind::Var(Res::Item(_), generic_args) => generic_args.is_empty(),
        ExprKind::Closure(captures, _) => captures.is_empty(),
        ExprKind::Var(Res::Local(next), _) => locals.exprs.get(next).is_some_and(|&next_expr| {
            next_expr != expr_id
                && is_known_callable_capture_expr(pkg, locals, next_expr, depth + 1)
        }),
        _ => false,
    }
}

/// Follows initializer bindings within `scoped_capture_vars`, stopping at the
/// first expression that no longer aliases a local in that set. The defining
/// bindings must already be present in `LocalState.exprs`.
fn resolve_scoped_capture_expr(
    pkg: &Package,
    locals: &LocalState,
    var: LocalVarId,
    scoped_capture_vars: &FxHashSet<LocalVarId>,
) -> Option<ExprId> {
    if !scoped_capture_vars.contains(&var) {
        return None;
    }

    let mut current = var;
    for _ in 0..MAX_RESOLVE_DEPTH {
        let &expr_id = locals.exprs.get(&current)?;
        let expr = pkg.get_expr(expr_id);
        if let ExprKind::Var(Res::Local(next_var), _) = &expr.kind
            && *next_var != current
            && scoped_capture_vars.contains(next_var)
        {
            current = *next_var;
            continue;
        }

        return Some(expr_id);
    }

    None
}

/// Collects locals declared directly in a block, recursing through their
/// patterns but not into nested blocks, to scope capture resolution.
fn collect_block_local_bindings(
    pkg: &Package,
    block_id: BlockId,
    bound: &mut FxHashSet<LocalVarId>,
) {
    let block = pkg.get_block(block_id);
    for stmt_id in &block.stmts {
        let stmt = pkg.get_stmt(*stmt_id);
        if let StmtKind::Local(_, pat_id, _) = stmt.kind {
            collect_pat_local_bindings(pkg, pat_id, bound);
        }
    }
}

/// Collects every local-variable binding introduced by a pattern into
/// `bound`, recursing into tuple patterns.
fn collect_pat_local_bindings(pkg: &Package, pat_id: PatId, bound: &mut FxHashSet<LocalVarId>) {
    let pat = pkg.get_pat(pat_id);
    match &pat.kind {
        PatKind::Bind(ident) => {
            bound.insert(ident.id);
        }
        PatKind::Discard => {}
        PatKind::Tuple(pats) => {
            for &sub_pat_id in pats {
                collect_pat_local_bindings(pkg, sub_pat_id, bound);
            }
        }
    }
}

/// Finds the type of a local variable.
///
/// Resolution order: the immutable-locals initialiser map (`exprs`), then the
/// per-callable `closure_capturable_var_types` map (covering parameters and
/// immutable `let` bindings). Missing scoped evidence returns `None` because
/// `LocalVarId`s collide across callables.
fn find_local_var_type(pkg: &Package, locals: &LocalState, var: LocalVarId) -> Option<Ty> {
    if let Some(&init_expr_id) = locals.exprs.get(&var) {
        Some(pkg.get_expr(init_expr_id).ty.clone())
    } else {
        // Enclosing-callable parameter or immutable `let` binding. Resolve
        // against the per-callable variable map; `LocalVarId`s collide across
        // callables, so a package-wide pattern scan would return an unrelated
        // binding.
        locals.closure_capturable_var_types.get(&var).cloned()
    }
}

/// Collects the types of a callable's parameter bindings into a per-callable
/// map keyed by `LocalVarId`, walking the body specialization input pattern
/// (falling back to the declaration input) and any functored specializations.
fn collect_callable_param_types(
    pkg: &Package,
    callable_impl: &CallableImpl,
    fallback_input: qsc_fir::fir::PatId,
) -> FxHashMap<LocalVarId, Ty> {
    let mut map = FxHashMap::default();
    match callable_impl {
        CallableImpl::Intrinsic | CallableImpl::SimulatableIntrinsic(_) => {
            collect_binding_types_from_pat_into(pkg, fallback_input, &mut map);
        }
        CallableImpl::Spec(spec_impl) => {
            collect_binding_types_from_pat_into(
                pkg,
                spec_impl.body.input.unwrap_or(fallback_input),
                &mut map,
            );
            for spec in functored_specs(spec_impl) {
                collect_binding_types_from_pat_into(
                    pkg,
                    spec.input.unwrap_or(fallback_input),
                    &mut map,
                );
            }
        }
    }
    map
}

/// Returns a fresh per-callable variable-type map built from a single input
/// pattern.
fn collect_binding_types_from_pat(
    pkg: &Package,
    pat_id: qsc_fir::fir::PatId,
) -> FxHashMap<LocalVarId, Ty> {
    let mut map = FxHashMap::default();
    collect_binding_types_from_pat_into(pkg, pat_id, &mut map);
    map
}

/// Recursively records `LocalVarId` => `Ty` for every binding in a pattern.
fn collect_binding_types_from_pat_into(
    pkg: &Package,
    pat_id: qsc_fir::fir::PatId,
    map: &mut FxHashMap<LocalVarId, Ty>,
) {
    let pat = pkg.get_pat(pat_id);
    match &pat.kind {
        PatKind::Bind(ident) => {
            map.insert(ident.id, pat.ty.clone());
        }
        PatKind::Tuple(sub_pats) => {
            for &sub_pat_id in sub_pats {
                collect_binding_types_from_pat_into(pkg, sub_pat_id, map);
            }
        }
        PatKind::Discard => {}
    }
}

/// Builds flow-sensitive local variable state by performing a single forward
/// pass over the callable's body.
///
/// For callable-typed locals, the analysis tracks reaching definitions through
/// `set` assignments, forks state at `if`/`else` branches, and conservatively
/// marks mutable callable vars assigned inside `while` loops as `Dynamic`.
///
/// For all immutable locals, the raw `ExprId` binding is also recorded for
/// struct field resolution and type look-ups.
#[allow(clippy::too_many_arguments)]
fn build_callable_flow_state(
    udt_metadata: Rc<UdtMetadata>,
    pkg: &Package,
    store: &PackageStore,
    callable_impl: &CallableImpl,
    input_pat: qsc_fir::fir::PatId,
    owner: CaptureScope,
    clone_items: Rc<FxHashSet<StoreItemId>>,
    package_id: PackageId,
    recorder: Option<&mut CallRecorder>,
) -> LocalState {
    let mut state = LocalState {
        udt_metadata,
        owner,
        clone_items,
        callable: FxHashMap::default(),
        callable_sources: FxHashMap::default(),
        projected_sources: FxHashMap::default(),
        evaluated_callables: FxHashMap::default(),
        evaluated_callable_sources: FxHashMap::default(),
        evaluated_selections: FxHashMap::default(),
        exprs: FxHashMap::default(),
        condition_substitutions: FxHashMap::default(),
        active_returns: Rc::default(),
        visible_bindings: FxHashSet::default(),
        mutable_bindings: FxHashSet::default(),
        closure_capturable_var_types: collect_callable_param_types(pkg, callable_impl, input_pat),
    };
    match callable_impl {
        CallableImpl::Intrinsic | CallableImpl::SimulatableIntrinsic(_) => {}
        CallableImpl::Spec(spec_impl) => {
            analyze_spec_flow(
                pkg, store, spec_impl, input_pat, &mut state, package_id, recorder,
            );
        }
    }
    state
}

/// Analyzes the body and functored specializations in order using the supplied
/// flow state, resetting visible input bindings for each specialization.
fn analyze_spec_flow(
    pkg: &Package,
    store: &PackageStore,
    spec_impl: &SpecImpl,
    input_pat: PatId,
    state: &mut LocalState,
    package_id: PackageId,
    mut recorder: Option<&mut CallRecorder>,
) {
    set_visible_spec_input_bindings(
        pkg,
        input_pat,
        spec_impl.body.input,
        &mut state.visible_bindings,
    );
    analyze_block_flow(
        pkg,
        store,
        spec_impl.body.block,
        state,
        package_id,
        recorder.as_deref_mut(),
    );
    for spec in functored_specs(spec_impl) {
        set_visible_spec_input_bindings(pkg, input_pat, spec.input, &mut state.visible_bindings);
        analyze_block_flow(
            pkg,
            store,
            spec.block,
            state,
            package_id,
            recorder.as_deref_mut(),
        );
    }
}

fn set_visible_spec_input_bindings(
    pkg: &Package,
    callable_input: PatId,
    spec_input: Option<PatId>,
    visible_bindings: &mut FxHashSet<LocalVarId>,
) {
    visible_bindings.clear();
    collect_pat_local_bindings(pkg, callable_input, visible_bindings);
    if let Some(spec_input) = spec_input
        && spec_input != callable_input
    {
        collect_pat_local_bindings(pkg, spec_input, visible_bindings);
    }
}

/// Walks a block's statements, propagating callable-flow lattice updates
/// top-down so conditional joins preserve per-branch condition tags.
fn analyze_block_flow(
    pkg: &Package,
    store: &PackageStore,
    block_id: BlockId,
    state: &mut LocalState,
    package_id: PackageId,
    mut recorder: Option<&mut CallRecorder>,
) {
    let outer_visible_bindings = state.visible_bindings.clone();
    let outer_mutable_bindings = state.mutable_bindings.clone();
    let block = pkg.get_block(block_id);
    for &stmt_id in &block.stmts {
        let stmt = pkg.get_stmt(stmt_id);
        analyze_stmt_flow(
            pkg,
            store,
            &stmt.kind,
            state,
            package_id,
            recorder.as_deref_mut(),
        );
    }
    state.visible_bindings = outer_visible_bindings;
    state.mutable_bindings = outer_mutable_bindings;
}

/// Updates the callable-flow lattice for a single statement (local
/// bindings, assignments, and expression statements) before recursing into
/// nested blocks.
fn analyze_stmt_flow(
    pkg: &Package,
    store: &PackageStore,
    kind: &StmtKind,
    state: &mut LocalState,
    package_id: PackageId,
    recorder: Option<&mut CallRecorder>,
) {
    match kind {
        StmtKind::Local(Mutability::Immutable, pat_id, init_expr_id) => {
            analyze_expr_flow(pkg, store, *init_expr_id, state, package_id, recorder);
            // Record ExprId bindings for all immutable locals.
            collect_bindings_from_pat(pkg, *pat_id, *init_expr_id, &mut state.exprs);
            // Record binding types so captured locals resolve against this
            // per-callable map instead of a collision-prone package-wide scan.
            // Only immutable bindings need recording: the frontend forbids
            // closures from capturing mutable variables so a mutable binding can never
            // appear as a capture whose type needs resolving here.
            collect_binding_types_from_pat_into(
                pkg,
                *pat_id,
                &mut state.closure_capturable_var_types,
            );
            // For callable-typed bindings, resolve and store in lattice.
            bind_callable_pat(pkg, store, state, *pat_id, *init_expr_id, package_id);
            collect_pat_local_bindings(pkg, *pat_id, &mut state.visible_bindings);
        }
        StmtKind::Local(Mutability::Mutable, pat_id, init_expr_id) => {
            analyze_expr_flow(pkg, store, *init_expr_id, state, package_id, recorder);
            bind_callable_pat(pkg, store, state, *pat_id, *init_expr_id, package_id);
            collect_pat_local_bindings(pkg, *pat_id, &mut state.visible_bindings);
            collect_pat_local_bindings(pkg, *pat_id, &mut state.mutable_bindings);
        }
        StmtKind::Expr(e) | StmtKind::Semi(e) => {
            analyze_expr_flow(pkg, store, *e, state, package_id, recorder);
        }
        StmtKind::Item(_) => {}
    }
}

/// Binds callable-typed variables from a pattern to their resolved
/// `CalleeLattice` values.
fn bind_callable_pat(
    pkg: &Package,
    store: &PackageStore,
    state: &mut LocalState,
    pat_id: qsc_fir::fir::PatId,
    init_expr_id: ExprId,
    package_id: PackageId,
) {
    let pat = pkg.get_pat(pat_id);
    match &pat.kind {
        PatKind::Bind(ident) => {
            if matches!(pat.ty, Ty::Arrow(_)) {
                let lattice = resolve_callee(
                    pkg,
                    store,
                    state,
                    init_expr_id,
                    0,
                    true,
                    &FxHashSet::default(),
                    package_id,
                );
                state.callable.insert(
                    ident.id,
                    local_callable_value(store, pkg, package_id, lattice),
                );
                let source = reaching_callable_source(pkg, state, init_expr_id);
                state.callable_sources.insert(ident.id, source);
            }
        }
        PatKind::Tuple(sub_pats) => {
            let init_expr = pkg.get_expr(init_expr_id);
            if let ExprKind::Tuple(init_elems) = &init_expr.kind
                && sub_pats.len() == init_elems.len()
            {
                for (&sub_pat_id, &elem_expr_id) in sub_pats.iter().zip(init_elems.iter()) {
                    bind_callable_pat(pkg, store, state, sub_pat_id, elem_expr_id, package_id);
                }
            } else {
                // Non-tuple init (e.g., ExprKind::Index from for-loop desugaring).
                // Resolve the init through variable indirection first.
                let resolved_init_id = resolve_through_vars(pkg, state, init_expr_id);
                let resolved_init = pkg.get_expr(resolved_init_id);

                if let ExprKind::Tuple(init_elems) = &resolved_init.kind
                    && sub_pats.len() == init_elems.len()
                {
                    // Resolved to a literal tuple — recurse element-wise.
                    for (&sub_pat_id, &elem_expr_id) in sub_pats.iter().zip(init_elems.iter()) {
                        bind_callable_pat(pkg, store, state, sub_pat_id, elem_expr_id, package_id);
                    }
                } else {
                    let mut path = Vec::new();
                    bind_callable_pat_projections(
                        pkg,
                        store,
                        state,
                        pat_id,
                        init_expr_id,
                        &mut path,
                        package_id,
                    );
                }
            }
        }
        PatKind::Discard => {}
    }
}

/// Walks a binding pattern and records, in the analysis state, the reaching
/// callables for each arrow-typed sub-binding by indexing into the initializer
/// along the accumulated field `path`.
fn bind_callable_pat_projections(
    pkg: &Package,
    store: &PackageStore,
    state: &mut LocalState,
    pat_id: PatId,
    init_expr_id: ExprId,
    path: &mut Vec<usize>,
    package_id: PackageId,
) {
    let pat = pkg.get_pat(pat_id);
    match &pat.kind {
        PatKind::Bind(ident) => {
            if matches!(pat.ty, Ty::Arrow(_)) {
                let lattice = resolve_callee_projection(
                    pkg,
                    store,
                    state,
                    init_expr_id,
                    path,
                    0,
                    true,
                    &FxHashSet::default(),
                    package_id,
                );
                if !matches!(lattice, CalleeLattice::Bottom | CalleeLattice::Dynamic)
                    || state.callable.contains_key(&ident.id)
                    || matches!(
                        pkg.get_expr(resolve_through_vars(pkg, state, init_expr_id))
                            .kind,
                        ExprKind::Index(..)
                    )
                {
                    state.callable.insert(
                        ident.id,
                        local_callable_value(store, pkg, package_id, lattice),
                    );
                    if path.is_empty() {
                        let source = reaching_callable_source(pkg, state, init_expr_id);
                        state.callable_sources.insert(ident.id, source);
                    } else {
                        // The binding pattern retains the row projection needed by dispatch.
                        state.callable_sources.remove(&ident.id);
                        state.projected_sources.insert(ident.id, init_expr_id);
                    }
                }
            }
        }
        PatKind::Tuple(sub_pats) => {
            for (index, &sub_pat_id) in sub_pats.iter().enumerate() {
                path.push(index);
                bind_callable_pat_projections(
                    pkg,
                    store,
                    state,
                    sub_pat_id,
                    init_expr_id,
                    path,
                    package_id,
                );
                path.pop();
            }
        }
        PatKind::Discard => {}
    }
}

/// Follows `ExprKind::Var(Res::Local(var))` through `state.exprs` to find
/// the underlying expression, stopping when no further indirection exists.
fn resolve_through_vars(pkg: &Package, state: &LocalState, expr_id: ExprId) -> ExprId {
    let expr = pkg.get_expr(expr_id);
    if let ExprKind::Var(Res::Local(var), _) = &expr.kind
        && let Some(&init_id) = state.exprs.get(var)
    {
        return resolve_through_vars(pkg, state, init_id);
    }
    expr_id
}

fn resolve_assignment_lhs(
    pkg: &Package,
    store: &PackageStore,
    state: &LocalState,
    lhs_id: ExprId,
    rhs_id: ExprId,
    path: &mut Vec<usize>,
    package_id: PackageId,
) -> Vec<(LocalVarId, Option<CalleeLattice>, Option<ExprId>)> {
    let lhs = pkg.get_expr(lhs_id);
    match &lhs.kind {
        ExprKind::Tuple(elements) => {
            let mut values = Vec::new();
            for (index, &element) in elements.iter().enumerate() {
                path.push(index);
                values.extend(resolve_assignment_lhs(
                    pkg, store, state, element, rhs_id, path, package_id,
                ));
                path.pop();
            }
            values
        }
        ExprKind::Var(Res::Local(var), _) => {
            let callable = matches!(lhs.ty, Ty::Arrow(_)).then(|| {
                resolve_callee_projection(
                    pkg,
                    store,
                    state,
                    rhs_id,
                    path,
                    0,
                    true,
                    &FxHashSet::default(),
                    package_id,
                )
            });
            vec![(*var, callable, path.is_empty().then_some(rhs_id))]
        }
        _ => assign_lhs_base_local(pkg, lhs_id)
            .map(|var| vec![(var, None, None)])
            .unwrap_or_default(),
    }
}

fn analyze_assignment_values(
    pkg: &Package,
    store: &PackageStore,
    state: &mut LocalState,
    lhs_id: ExprId,
    rhs_id: ExprId,
    package_id: PackageId,
    mut recorder: Option<&mut CallRecorder>,
) -> Vec<(LocalVarId, Option<CalleeLattice>, Option<ExprId>)> {
    if let (ExprKind::Tuple(targets), ExprKind::Tuple(values)) =
        (&pkg.get_expr(lhs_id).kind, &pkg.get_expr(rhs_id).kind)
    {
        assert_eq!(
            targets.len(),
            values.len(),
            "assignment tuple arity must match"
        );
        let mut assignments = Vec::new();
        for (&target, &value) in targets.iter().zip(values) {
            assignments.extend(analyze_assignment_values(
                pkg,
                store,
                state,
                target,
                value,
                package_id,
                recorder.as_deref_mut(),
            ));
        }
        assignments
    } else {
        analyze_expr_flow(pkg, store, rhs_id, state, package_id, recorder);
        resolve_assignment_lhs(
            pkg,
            store,
            state,
            lhs_id,
            rhs_id,
            &mut Vec::new(),
            package_id,
        )
    }
}

/// Walks an expression for control-flow structures that affect reaching
/// definitions: assignments, blocks, conditionals, and loops.
#[allow(clippy::too_many_lines)]
fn analyze_expr_flow(
    pkg: &Package,
    store: &PackageStore,
    expr_id: ExprId,
    state: &mut LocalState,
    package_id: PackageId,
    mut recorder: Option<&mut CallRecorder>,
) {
    let expr = pkg.get_expr(expr_id);
    match &expr.kind {
        ExprKind::Assign(lhs_id, rhs_id) => {
            let values = analyze_assignment_values(
                pkg,
                store,
                state,
                *lhs_id,
                *rhs_id,
                package_id,
                recorder.as_deref_mut(),
            );
            for (written, _, _) in &values {
                invalidate_replayed_expression_dependents(pkg, state, *written);
            }
            for (written, callable, source) in values {
                state.projected_sources.remove(&written);
                if let Some(callable) = callable {
                    let callable = without_stale_guards(state, callable);
                    state.callable.insert(
                        written,
                        local_callable_value(store, pkg, package_id, callable),
                    );
                    if let Some(source) = source {
                        let source = reaching_callable_source(pkg, state, source);
                        state.callable_sources.insert(written, source);
                    } else {
                        state.callable_sources.remove(&written);
                        state.callable.insert(written, CalleeLattice::Dynamic);
                    }
                }
            }
        }
        ExprKind::Block(block_id) => {
            analyze_block_flow(
                pkg,
                store,
                *block_id,
                state,
                package_id,
                recorder.as_deref_mut(),
            );
        }
        ExprKind::If(cond, body, otherwise) => {
            analyze_expr_flow(
                pkg,
                store,
                *cond,
                state,
                package_id,
                recorder.as_deref_mut(),
            );
            // Fork: save callable and reaching-source state before branches.
            state.evaluated_selections.entry(*cond).or_insert(true);
            let pre_if = state.callable.clone();
            let pre_sources = state.callable_sources.clone();
            analyze_expr_flow(
                pkg,
                store,
                *body,
                state,
                package_id,
                recorder.as_deref_mut(),
            );
            let true_state = state.callable.clone();
            let true_sources = state.callable_sources.clone();
            // Restore pre-if state and analyze false branch.
            state.callable = pre_if;
            state.callable_sources = pre_sources;
            if let Some(else_expr) = otherwise {
                analyze_expr_flow(
                    pkg,
                    store,
                    *else_expr,
                    state,
                    package_id,
                    recorder.as_deref_mut(),
                );
            }
            // Join: merge true and false branch states per variable, tagging
            // entries with the condition for branch splitting. Route through
            // `remap_condition_expr` (matching the immutable path) so a
            // HOF-parameter-substituted boolean survives cleanup; a no-op for
            // ordinary runtime conditions.
            let false_state = std::mem::take(&mut state.callable);
            let remapped_cond = remap_condition_expr(pkg, state, *cond);
            state.callable =
                join_callable_states_with_condition(&true_state, &false_state, remapped_cond);
            join_callable_sources(state, &true_sources, &true_state, &false_state);
        }
        ExprKind::While(cond, block_id) => {
            let mut written = collect_written_vars_in_block(pkg, *block_id);
            collect_written_vars_expr(pkg, *cond, &mut written);
            for &var in &written {
                invalidate_replayed_expression_dependents(pkg, state, var);
                if state.callable.contains_key(&var) {
                    state.callable.insert(var, CalleeLattice::Dynamic);
                }
            }

            analyze_expr_flow(
                pkg,
                store,
                *cond,
                state,
                package_id,
                recorder.as_deref_mut(),
            );

            // Analyze the body for nested let bindings. Restore pre-existing
            // callable entries to their pre-loop values, but keep new entries
            // added by loop-body analysis (loop-local immutable bindings).
            let loop_summary = state.callable.clone();
            let loop_sources = state.callable_sources.clone();
            analyze_block_flow(
                pkg,
                store,
                *block_id,
                state,
                package_id,
                recorder.as_deref_mut(),
            );
            for (var, lattice) in loop_summary {
                state.callable.insert(var, lattice);
                if let Some(&source) = loop_sources.get(&var) {
                    state.callable_sources.insert(var, source);
                } else {
                    state.callable_sources.remove(&var);
                }
            }
        }
        // Operand-position variants: recurse into every nested expression in
        // evaluation order (mirroring `walk_utils::walk_children`) so that a
        // `set` hidden in an operand block updates `state.callable` before any
        // later statement or call is analyzed.
        ExprKind::Array(exprs) | ExprKind::ArrayLit(exprs) | ExprKind::Tuple(exprs) => {
            for &e in exprs {
                analyze_expr_flow(pkg, store, e, state, package_id, recorder.as_deref_mut());
            }
        }
        // Short-circuit logical operators (`and`/`or`, including the compound
        // `and=`/`or=` forms): the RHS executes only when the LHS does not
        // short-circuit, so a `set` hidden in the RHS must be applied
        // conditionally. Mirror the If-arm fork/join: recurse the LHS (always
        // evaluated), fork the lattice, recurse the RHS on the running state,
        // then join the after-RHS and pre-RHS states tagged with the LHS
        // condition so branch-split dispatch can reconstruct the runtime choice.
        ExprKind::BinOp(BinOp::AndL, cond, rhs) | ExprKind::AssignOp(BinOp::AndL, cond, rhs) => {
            analyze_expr_flow(
                pkg,
                store,
                *cond,
                state,
                package_id,
                recorder.as_deref_mut(),
            );
            state.evaluated_selections.entry(*cond).or_insert(true);
            let written = assignment_written_local(pkg, expr);
            let guard_dependents = written
                .map(|written| guard_dependent_callables(pkg, state, written))
                .unwrap_or_default();
            let pre_rhs = state.callable.clone();
            let pre_sources = state.callable_sources.clone();
            analyze_expr_flow(pkg, store, *rhs, state, package_id, recorder.as_deref_mut());
            let after_rhs = std::mem::take(&mut state.callable);
            // `and`: RHS runs when the condition is true.
            let remapped_cond = remap_condition_expr(pkg, state, *cond);
            state.callable =
                join_callable_states_with_condition(&after_rhs, &pre_rhs, remapped_cond);
            join_callable_sources(state, &pre_sources, &pre_rhs, &after_rhs);
            if let Some(written) = written {
                invalidate_callable_value_dependents(pkg, state, written);
                invalidate_named_callables(state, &guard_dependents);
            }
        }
        ExprKind::BinOp(BinOp::OrL, cond, rhs) | ExprKind::AssignOp(BinOp::OrL, cond, rhs) => {
            analyze_expr_flow(
                pkg,
                store,
                *cond,
                state,
                package_id,
                recorder.as_deref_mut(),
            );
            state.evaluated_selections.entry(*cond).or_insert(true);
            let written = assignment_written_local(pkg, expr);
            let guard_dependents = written
                .map(|written| guard_dependent_callables(pkg, state, written))
                .unwrap_or_default();
            let pre_rhs = state.callable.clone();
            let pre_sources = state.callable_sources.clone();
            analyze_expr_flow(pkg, store, *rhs, state, package_id, recorder.as_deref_mut());
            let after_rhs = std::mem::take(&mut state.callable);
            // `or`: RHS runs when the condition is false. Swap branches so the
            // reused condition `ExprId` dispatches as `if cond { orig } else { rhs }`.
            let remapped_cond = remap_condition_expr(pkg, state, *cond);
            state.callable =
                join_callable_states_with_condition(&pre_rhs, &after_rhs, remapped_cond);
            join_callable_sources(state, &pre_sources, &pre_rhs, &after_rhs);
            if let Some(written) = written {
                invalidate_callable_value_dependents(pkg, state, written);
                invalidate_named_callables(state, &guard_dependents);
            }
        }
        // Replace-then-record variants: runtime evaluates the replace operand
        // before the record/container operand (mirroring `rebuild_expr`'s
        // `AssignField`/`UpdateField`).
        ExprKind::AssignField(record, _, replace) | ExprKind::UpdateField(record, _, replace) => {
            analyze_expr_flow(
                pkg,
                store,
                *replace,
                state,
                package_id,
                recorder.as_deref_mut(),
            );
            analyze_expr_flow(
                pkg,
                store,
                *record,
                state,
                package_id,
                recorder.as_deref_mut(),
            );
            if matches!(expr.kind, ExprKind::AssignField(..))
                && let Some(written) = assignment_written_local(pkg, expr)
            {
                invalidate_replayed_expression_dependents(pkg, state, written);
            }
        }
        // Indexed assignment variants: runtime evaluates index, then replace,
        // then the container last (mirroring `rebuild_expr`'s
        // `AssignIndex`/`UpdateIndex`). The container is a store target; it is
        // recursed last for nested call discovery without mutating the lattice
        // before the index/replace operands.
        ExprKind::AssignIndex(container, index, replace)
        | ExprKind::UpdateIndex(container, index, replace) => {
            analyze_expr_flow(
                pkg,
                store,
                *index,
                state,
                package_id,
                recorder.as_deref_mut(),
            );
            analyze_expr_flow(
                pkg,
                store,
                *replace,
                state,
                package_id,
                recorder.as_deref_mut(),
            );
            analyze_expr_flow(
                pkg,
                store,
                *container,
                state,
                package_id,
                recorder.as_deref_mut(),
            );
            if matches!(expr.kind, ExprKind::AssignIndex(..))
                && let Some(written) = assignment_written_local(pkg, expr)
            {
                invalidate_replayed_expression_dependents(pkg, state, written);
            }
        }
        ExprKind::ArrayRepeat(a, b)
        | ExprKind::BinOp(_, a, b)
        | ExprKind::Call(a, b)
        | ExprKind::Index(a, b) => {
            analyze_expr_flow(pkg, store, *a, state, package_id, recorder.as_deref_mut());
            analyze_expr_flow(pkg, store, *b, state, package_id, recorder.as_deref_mut());
        }
        ExprKind::AssignOp(_, lhs, rhs) => {
            analyze_expr_flow(pkg, store, *lhs, state, package_id, recorder.as_deref_mut());
            analyze_expr_flow(pkg, store, *rhs, state, package_id, recorder.as_deref_mut());
            if let Some(written) = assignment_written_local(pkg, expr) {
                invalidate_replayed_expression_dependents(pkg, state, written);
            }
        }
        ExprKind::Fail(e) | ExprKind::Field(e, _) | ExprKind::Return(e) | ExprKind::UnOp(_, e) => {
            analyze_expr_flow(pkg, store, *e, state, package_id, recorder.as_deref_mut());
        }
        ExprKind::Range(start, step, end) => {
            for e in [start, step, end].into_iter().flatten() {
                analyze_expr_flow(pkg, store, *e, state, package_id, recorder.as_deref_mut());
            }
        }
        ExprKind::Struct(_, copy, fields) => {
            if let Some(c) = copy {
                analyze_expr_flow(pkg, store, *c, state, package_id, recorder.as_deref_mut());
            }
            for fa in fields {
                analyze_expr_flow(
                    pkg,
                    store,
                    fa.value,
                    state,
                    package_id,
                    recorder.as_deref_mut(),
                );
            }
        }
        ExprKind::String(components) => {
            for component in components {
                if let StringComponent::Expr(e) = component {
                    analyze_expr_flow(pkg, store, *e, state, package_id, recorder.as_deref_mut());
                }
            }
        }
        ExprKind::Parallel(limit, expr) => {
            if let Some(l) = limit {
                analyze_expr_flow(pkg, store, *l, state, package_id, recorder.as_deref_mut());
            }
            analyze_expr_flow(
                pkg,
                store,
                *expr,
                state,
                package_id,
                recorder.as_deref_mut(),
            );
        }
        // Leaves: no nested expressions to analyze.
        ExprKind::Closure(_, _) | ExprKind::Hole | ExprKind::Lit(_) | ExprKind::Var(_, _) => {}
    }

    // Retain evaluated reads in producer analysis too, without eagerly resolving calls.
    let (base_id, functor) = peel_body_functors(pkg, expr_id);
    if matches!(expr.kind, ExprKind::Index(..)) {
        state.evaluated_selections.entry(expr_id).or_insert(true);
    }
    if let ExprKind::Var(Res::Local(local), _) = pkg.get_expr(base_id).kind
        && let Some(evaluated) = state.callable.get(&local)
    {
        if !matches!(
            evaluated,
            CalleeLattice::Single(ConcreteCallable::Global { .. })
        ) {
            state.evaluated_selections.entry(expr_id).or_insert(true);
        }
        state
            .evaluated_callables
            .entry(expr_id)
            .or_insert_with(|| apply_outer_functor_lattice(evaluated.clone(), functor));
        if let Some(source) = state.callable_sources.get(&local) {
            state
                .evaluated_callable_sources
                .entry(expr_id)
                .or_insert(*source);
        }
    }

    // Call operands have finished, but their callable values were observed
    // before any writes in later operands.
    if let Some(rec) = recorder {
        inspect_call_expr(
            store,
            pkg,
            expr_id,
            expr,
            rec.hof_params,
            state,
            rec.call_sites,
            rec.direct_call_sites,
            rec.unresolved_direct_call_sites,
            package_id,
            rec.collapsed_spans,
            rec.previous_direct_call_sites,
            rec.record_direct_calls,
            rec.total_foreign,
        );
    }
}

/// Joins two callable-state maps by performing per-variable lattice join
/// with an associated condition from an if/else branch.
fn join_callable_states_with_condition(
    true_state: &FxHashMap<LocalVarId, CalleeLattice>,
    false_state: &FxHashMap<LocalVarId, CalleeLattice>,
    condition: ExprId,
) -> FxHashMap<LocalVarId, CalleeLattice> {
    let mut result = FxHashMap::default();
    let all_vars: FxHashSet<LocalVarId> = true_state
        .keys()
        .chain(false_state.keys())
        .copied()
        .collect();
    for var in all_vars {
        let a_val = true_state
            .get(&var)
            .cloned()
            .unwrap_or(CalleeLattice::Bottom);
        let b_val = false_state
            .get(&var)
            .cloned()
            .unwrap_or(CalleeLattice::Bottom);
        result.insert(var, a_val.join_with_condition(b_val, condition));
    }
    result
}

/// Reading a stored callable must not repeat its capture initialization.
/// A capture expression is an adequate replacement only if replay is unobservable;
/// otherwise the stored value is `Dynamic`. The package-local check runs first,
/// and the store-wide set of total intrinsics (such as `Length`) is collected
/// only when that check fails.
fn local_callable_value(
    store: &PackageStore,
    pkg: &Package,
    package_id: PackageId,
    value: CalleeLattice,
) -> CalleeLattice {
    fn substitution_is_safe(
        pkg: &Package,
        package_id: PackageId,
        value: &CaptureSubstitution,
        total_foreign: &FxHashSet<ItemId>,
    ) -> bool {
        expr_is_safe_to_discard_with_total_foreign(pkg, package_id, value.expr, total_foreign)
            && value
                .substitutions
                .iter()
                .all(|value| substitution_is_safe(pkg, package_id, value, total_foreign))
    }
    let is_safe = |total_foreign: &FxHashSet<ItemId>| {
        let callable_is_safe = |callable: &ConcreteCallable| match callable {
            ConcreteCallable::Closure { captures, .. } => captures.iter().all(|capture| {
                capture.expr.is_none_or(|expr| {
                    expr_is_safe_to_discard_with_total_foreign(pkg, package_id, expr, total_foreign)
                }) && capture
                    .caller_substitutions
                    .iter()
                    .all(|value| substitution_is_safe(pkg, package_id, value, total_foreign))
            }),
            _ => true,
        };
        match &value {
            CalleeLattice::Single(callable) => callable_is_safe(callable),
            CalleeLattice::Multi(entries) => entries
                .iter()
                .all(|(callable, _)| callable_is_safe(callable)),
            _ => true,
        }
    };
    if is_safe(&FxHashSet::default()) || is_safe(&collect_total_foreign_callables(store)) {
        value
    } else {
        CalleeLattice::Dynamic
    }
}

fn reaching_callable_source(pkg: &Package, state: &LocalState, expr: ExprId) -> ExprId {
    if let Some(&source) = state.evaluated_callable_sources.get(&expr) {
        return source;
    }
    let (base, _) = peel_body_functors(pkg, expr);
    if let ExprKind::Var(Res::Local(local), _) = pkg.get_expr(base).kind {
        state.callable_sources.get(&local).copied().unwrap_or(expr)
    } else {
        expr
    }
}

/// A join can retain guarded scalar candidates, but unguarded array alternatives
/// require one index source. Leave divergent indexed selections to evaluation.
fn join_callable_sources(
    state: &mut LocalState,
    other_sources: &FxHashMap<LocalVarId, ExprId>,
    left: &FxHashMap<LocalVarId, CalleeLattice>,
    right: &FxHashMap<LocalVarId, CalleeLattice>,
) {
    for (&local, lattice) in &mut state.callable {
        if state.callable_sources.get(&local) != other_sources.get(&local) {
            state.callable_sources.remove(&local);
            if [left.get(&local), right.get(&local)]
                .into_iter()
                .flatten()
                .any(CalleeLattice::has_unguarded_alternatives)
            {
                *lattice = CalleeLattice::Dynamic;
            }
        }
    }
}

/// Collects all `LocalVarId`s that are targets of `Assign` expressions
/// within a block (recursively including nested blocks and control flow).
fn collect_written_vars_in_block(pkg: &Package, block_id: BlockId) -> Vec<LocalVarId> {
    let mut vars = Vec::new();
    collect_written_vars_block(pkg, block_id, &mut vars);
    vars
}

/// Collects every `LocalVarId` assigned within a block (mutable update or
/// `Assign`), accumulating into `vars` so branch joins can invalidate
/// stale lattice entries.
fn collect_written_vars_block(pkg: &Package, block_id: BlockId, vars: &mut Vec<LocalVarId>) {
    let block = pkg.get_block(block_id);
    for &stmt_id in &block.stmts {
        let stmt = pkg.get_stmt(stmt_id);
        match &stmt.kind {
            StmtKind::Expr(e) | StmtKind::Semi(e) | StmtKind::Local(_, _, e) => {
                collect_written_vars_expr(pkg, *e, vars);
            }
            StmtKind::Item(_) => {}
        }
    }
}

/// Collects every `LocalVarId` assigned within an expression subtree,
/// recursing through every nested expression via the exhaustive
/// [`crate::walk_utils::for_each_expr`] walker so that `set` statements
/// hidden in operand-position blocks are observed.
fn collect_written_vars_expr(pkg: &Package, expr_id: ExprId, vars: &mut Vec<LocalVarId>) {
    crate::walk_utils::for_each_expr(pkg, expr_id, &mut |_id, expr| {
        vars.extend(assignment_written_locals(pkg, expr));
    });
}

/// Collects every written base local, including nested tuple destinations.
pub(super) fn assignment_written_locals(pkg: &Package, expr: &Expr) -> Vec<LocalVarId> {
    let (ExprKind::Assign(lhs, _)
    | ExprKind::AssignOp(_, lhs, _)
    | ExprKind::AssignField(lhs, _, _)
    | ExprKind::AssignIndex(lhs, _, _)) = expr.kind
    else {
        return Vec::new();
    };
    let mut pending = vec![lhs];
    let mut locals = Vec::new();
    while let Some(target) = pending.pop() {
        match &pkg.get_expr(target).kind {
            ExprKind::Tuple(elements) => pending.extend(elements),
            ExprKind::Field(base, _) | ExprKind::Index(base, _) => pending.push(*base),
            ExprKind::Var(Res::Local(local), _) => locals.push(*local),
            _ => {}
        }
    }
    locals
}

/// Resolves the base local of an assignment left-hand side, descending through
/// field and index projections (`x::field = ...`, `arr[i] = ...`) to the
/// underlying `Var(Local)`. Returns `None` when the target is not rooted in a
/// local.
fn assign_lhs_base_local(pkg: &Package, lhs_id: ExprId) -> Option<LocalVarId> {
    match &pkg.get_expr(lhs_id).kind {
        ExprKind::Var(Res::Local(var), _) => Some(*var),
        ExprKind::Field(base, _) | ExprKind::Index(base, _) => assign_lhs_base_local(pkg, *base),
        _ => None,
    }
}

/// Reports whether `expr` transitively reads the local `var`.
fn expr_reads_local(pkg: &Package, expr_id: ExprId, var: LocalVarId) -> bool {
    let mut found = false;
    crate::walk_utils::for_each_expr(pkg, expr_id, &mut |_id, expr| {
        if let ExprKind::Var(Res::Local(v), _) = &expr.kind
            && *v == var
        {
            found = true;
        }
    });
    found
}

/// Degrades callable entries to `Dynamic` when their replayed guard,
/// initializer, or capture depends on `written`. Called after the assignment's
/// operands have been analyzed, when the store takes effect.
///
/// Rewrite reconstructs a conditional callable's dispatch by re-evaluating its
/// guards at the *apply* site, not the *binding* site. Once a guard variable is
/// reassigned after the callable's guarded value was formed, the guard read at
/// the apply site would observe the new value and select the wrong branch (see
/// the `reaching_def_conditional_callable_reassigned_guard_dynamic` regression).
/// Marking such callables `Dynamic` leaves their dispatch to downstream analysis
/// instead of reconstructing it from a changed value. Guards formed
/// *after* this write are unaffected, so a normalization accumulator assigned
/// before the branch decision (e.g. `cond_normalize`'s `__cond`) stays
/// resolvable.
fn invalidate_replayed_expression_dependents(
    pkg: &Package,
    state: &mut LocalState,
    written: LocalVarId,
) {
    let guard_dependents = guard_dependent_callables(pkg, state, written);
    invalidate_callable_value_dependents(pkg, state, written);
    invalidate_named_callables(state, &guard_dependents);
}

fn invalidate_callable_value_dependents(
    pkg: &Package,
    state: &mut LocalState,
    written: LocalVarId,
) {
    let mut dependents = FxHashSet::from_iter([written]);
    loop {
        let before = dependents.len();
        for (&var, &expr) in state
            .exprs
            .iter()
            .chain(&state.callable_sources)
            .chain(&state.projected_sources)
        {
            if state.udt_metadata.contains_arrow(&pkg.get_expr(expr).ty)
                && dependents
                    .iter()
                    .any(|&local| initializer_replays_local(pkg, state, expr, local))
            {
                dependents.insert(var);
            }
        }
        for (&var, lattice) in &state.callable {
            if dependents
                .iter()
                .any(|&local| callable_replays_local(pkg, state, lattice, local))
            {
                dependents.insert(var);
            }
        }
        if dependents.len() == before {
            break;
        }
    }
    let invalidated: Vec<_> = state
        .evaluated_selections
        .keys()
        .copied()
        .filter(|&expr| {
            dependents
                .iter()
                .any(|&local| initializer_replays_local(pkg, state, expr, local))
        })
        .collect();
    for expr in invalidated {
        state.evaluated_selections.insert(expr, false);
    }
    for var in dependents {
        if state.exprs.contains_key(&var) || state.callable.contains_key(&var) {
            state.callable.insert(var, CalleeLattice::Dynamic);
        }
    }
}

fn selection_can_be_replayed(state: &LocalState, expr: ExprId) -> bool {
    state.evaluated_selections.get(&expr) != Some(&false)
}

fn without_stale_guards(state: &LocalState, lattice: CalleeLattice) -> CalleeLattice {
    if matches!(&lattice, CalleeLattice::Multi(entries) if entries.iter().any(|(_, guards)|
        guards.iter().any(|&guard| !selection_can_be_replayed(state, guard))))
    {
        CalleeLattice::Dynamic
    } else {
        lattice
    }
}

fn initializer_replays_local(
    pkg: &Package,
    state: &LocalState,
    expr_id: ExprId,
    var: LocalVarId,
) -> bool {
    let mut found = false;
    crate::walk_utils::for_each_expr(pkg, expr_id, &mut |id, expr| {
        if matches!(expr.kind, ExprKind::Var(Res::Local(local), _) if local == var)
            && !matches!(
                state.evaluated_callables.get(&id),
                Some(CalleeLattice::Single(ConcreteCallable::Global { .. }))
            )
        {
            found = true;
        }
    });
    found
}

fn callable_replays_local(
    pkg: &Package,
    state: &LocalState,
    lattice: &CalleeLattice,
    local: LocalVarId,
) -> bool {
    match lattice {
        CalleeLattice::Single(callable) => concrete_callable_reads_local(pkg, callable, local),
        CalleeLattice::Multi(entries) => entries.iter().any(|(callable, guards)| {
            concrete_callable_reads_local(pkg, callable, local)
                || guards
                    .iter()
                    .any(|&guard| initializer_replays_local(pkg, state, guard, local))
        }),
        CalleeLattice::Bottom | CalleeLattice::Dynamic => false,
    }
}

fn guard_dependent_callables(
    pkg: &Package,
    state: &LocalState,
    written: LocalVarId,
) -> FxHashSet<LocalVarId> {
    state
        .callable
        .iter()
        .filter_map(|(callable_var, lattice)| {
            let CalleeLattice::Multi(entries) = lattice else {
                return None;
            };
            entries
                .iter()
                .any(|(_, guards)| {
                    guards
                        .iter()
                        .any(|&guard| expr_reads_local(pkg, guard, written))
                })
                .then_some(*callable_var)
        })
        .collect()
}

fn invalidate_named_callables(state: &mut LocalState, callables: &FxHashSet<LocalVarId>) {
    for callable in callables {
        if let Some(lattice) = state.callable.get_mut(callable) {
            *lattice = CalleeLattice::Dynamic;
        }
    }
}

fn concrete_callable_reads_local(
    pkg: &Package,
    callable: &ConcreteCallable,
    local: LocalVarId,
) -> bool {
    let ConcreteCallable::Closure { captures, .. } = callable else {
        return false;
    };
    captures.iter().any(|capture| {
        capture.expr.map_or_else(
            || capture.local.var == local,
            |expr| capture_expr_reads_local(pkg, expr, &capture.caller_substitutions, local),
        )
    })
}

/// Reads in substituted expressions belong to their own environments. A
/// replaced producer local must not be mistaken for a same-numbered caller local.
fn capture_expr_reads_local(
    pkg: &Package,
    expr: ExprId,
    substitutions: &[CaptureSubstitution],
    local: LocalVarId,
) -> bool {
    substitutions.iter().any(|substitution| {
        capture_expr_reads_local(pkg, substitution.expr, &substitution.substitutions, local)
    }) || (!substitutions
        .iter()
        .any(|substitution| substitution.local == local)
        && expr_reads_local(pkg, expr, local))
}

/// Resolves the base local written by an assignment expression, descending
/// through field and index projections (`x::field = ...`, `arr[i] = ...`) to
/// the underlying `Var(Local)`. Returns `None` when the expression is not an
/// assignment rooted in a local.
fn assignment_written_local(pkg: &Package, expr: &Expr) -> Option<LocalVarId> {
    let lhs_id = match &expr.kind {
        ExprKind::Assign(lhs, _)
        | ExprKind::AssignOp(_, lhs, _)
        | ExprKind::AssignField(lhs, _, _)
        | ExprKind::AssignIndex(lhs, _, _) => *lhs,
        _ => return None,
    };
    assign_lhs_base_local(pkg, lhs_id)
}

/// Records initializer expressions for bound locals. Tuple patterns are
/// traversed only when the initializer is a tuple literal of matching arity.
fn collect_bindings_from_pat(
    pkg: &Package,
    pat_id: qsc_fir::fir::PatId,
    init_expr_id: ExprId,
    map: &mut FxHashMap<LocalVarId, ExprId>,
) {
    let pat = pkg.get_pat(pat_id);
    match &pat.kind {
        PatKind::Bind(ident) => {
            map.insert(ident.id, init_expr_id);
        }
        PatKind::Tuple(sub_pats) => {
            // If the init is also a tuple expression, match element-wise.
            let init_expr = pkg.get_expr(init_expr_id);
            if let ExprKind::Tuple(init_elems) = &init_expr.kind
                && sub_pats.len() == init_elems.len()
            {
                for (&sub_pat_id, &elem_expr_id) in sub_pats.iter().zip(init_elems.iter()) {
                    collect_bindings_from_pat(pkg, sub_pat_id, elem_expr_id, map);
                }
            }
        }
        PatKind::Discard => {}
    }
}
