// Copyright (c) Microsoft Corporation.
// Licensed under the MIT License.

use qsc_data_structures::functors::FunctorApp;
use qsc_eval::{
    Env, Variable,
    val::{Result, Value},
};
use qsc_fir::fir::{LocalItemId, LocalVarId, PackageId};
use qsc_rca::{ComputeKind, RuntimeFeatureFlags, ValueKind};
use qsc_rir::rir::{BlockId, Literal, VariableId};
use rustc_hash::{FxHashMap, FxHashSet};
use std::{collections::hash_map::Entry, rc::Rc};

use crate::{ScopeDbgContext, is_static_value, map_rir_literal_to_eval_value};

/// Struct that keeps track of the active RIR blocks (where RIR instructions are added) and the active scopes (which
/// correspond to the Q#'s program call stack).
pub struct EvaluationContext {
    active_blocks: Vec<BlockNode>,
    scopes: Vec<Scope>,
}

impl EvaluationContext {
    /// Creates a new evaluation context.
    pub fn new(package_id: PackageId, initial_block: BlockId) -> Self {
        let entry_callable_scope =
            Scope::new(package_id, None, Vec::new(), None, false, Vec::new());
        Self {
            active_blocks: vec![BlockNode {
                id: initial_block,
                successor: None,
            }],
            scopes: vec![entry_callable_scope],
        }
    }

    /// Gets the ID of the current RIR block.
    pub fn get_current_block_id(&self) -> BlockId {
        self.active_blocks.last().expect("no active blocks").id
    }

    /// Gets an immutable reference to the current (call) scope.
    pub fn get_current_scope(&self) -> &Scope {
        self.scopes
            .last()
            .expect("the evaluation context does not have a current scope")
    }

    /// Gets an immutable reference to the caller (call) scope.
    pub fn get_caller_scope(&self) -> Option<&Scope> {
        self.scopes.iter().rev().nth(1)
    }

    /// Gets a mutable reference to the current (call) scope.
    pub fn get_current_scope_mut(&mut self) -> &mut Scope {
        self.scopes
            .last_mut()
            .expect("the evaluation context does not have a current scope")
    }

    /// Pops the currently active block.
    pub fn pop_block_node(&mut self) -> BlockNode {
        self.get_current_scope_mut().active_block_count -= 1;
        self.active_blocks
            .pop()
            .expect("there are no active blocks in the evaluation context")
    }

    /// Pops the currently active (call) scope.
    pub fn pop_scope(&mut self) -> Scope {
        self.scopes
            .pop()
            .expect("there are no scopes in the evaluation context")
    }

    /// Pushes a new active block.
    pub fn push_block_node(&mut self, b: BlockNode) {
        self.active_blocks.push(b);
        self.get_current_scope_mut().active_block_count += 1;
    }

    /// Pushes a new (call) scope.
    pub fn push_scope(&mut self, s: Scope) -> usize {
        self.scopes.push(s);
        self.scopes.len()
    }

    /// Determines whether we are currently in a dynamic branch context for any scope.
    pub fn is_currently_evaluating_any_branch(&self) -> bool {
        self.scopes
            .iter()
            .any(Scope::is_currently_evaluating_branch)
    }
}

/// Struct that represents a block node when we interpret an RIR program as a graph.
pub struct BlockNode {
    /// The ID of the block.
    pub id: BlockId,
    /// The block to jump to (if any) once all instructions to the block have been added.
    pub successor: Option<BlockId>,
}

/// A call scope.
/// In this context, a "scope" is a single invocation of a callable (which might also be called a "frame").
/// It's distinct from the eval `Scope` objects within `env`, which corresponds to a name scope.
pub struct Scope {
    /// The package ID of the callable.
    pub package_id: PackageId,
    /// The ID and functor information of the callable.
    pub callable: Option<(LocalItemId, FunctorApp)>,
    /// The compute kind of the arguments passed to the callable.
    pub args_compute_kind: Vec<ComputeKind>,
    /// Whether the callable is being invoked from inside a parallel expression.
    pub in_parallel: bool,
    /// The classical environment of the callable, which holds values corresponding to local variables.
    pub env: Env,
    /// Map that holds the values of local variables.
    hybrid_vars: FxHashMap<LocalVarId, Value>,
    /// Maps variable IDs to static literal values, if any.
    static_vars: FxHashMap<VariableId, Literal>,
    /// Set of mutable local variables in this scope. Used to decide which variables are tracked across
    /// the partial eval <-> eval boundary (hybrid map <-> classical env).
    mutable_vars: FxHashSet<LocalVarId>,
    // Outer mutable bindings protected while evaluating an unexpected runtime branch.
    pub(super) conditional_writes: Option<(qsc_eval::PackageSpan, FxHashSet<LocalVarId>)>,
    /// Number of currently active blocks (starting from where this scope was created).
    active_block_count: usize,
    /// Debug context, used for generating debug metadata.
    pub(crate) dbg_context: ScopeDbgContext,
    /// Any locally constant arrays associated with this scope, along with the variable ID
    /// they are assigned (which happens after the scope is created).
    pub(crate) arrays: Vec<(Rc<Vec<Value>>, Option<VariableId>)>,
}

impl Scope {
    /// Creates a new call scope.
    pub fn new(
        package_id: PackageId,
        callable: Option<(LocalItemId, FunctorApp)>,
        args: Vec<Arg>,
        ctls_arg: Option<Arg>,
        in_parallel: bool,
        arrays: Vec<Rc<Vec<Value>>>,
    ) -> Self {
        // Create the environment for the classical evaluator.
        // A default classical evaluator environment is created with one scope. However, we need to push an additional
        // scope to the environment to be able to detect whether the classical evaluator has returned from the call
        // scope.
        const CLASSICAL_EVALUATOR_CALL_SCOPE_ID: usize = 1;
        let mut env = Env::default();
        env.push_scope(CLASSICAL_EVALUATOR_CALL_SCOPE_ID);

        // Determine the compute kind of the arguments, assuming empty feature flags.
        let args_compute_kind: Vec<ComputeKind> = args
            .iter()
            .map(|arg| {
                let value = match arg {
                    Arg::Discard(value) => value,
                    Arg::Var(_, var) => &var.value,
                };
                if is_static_value(value) {
                    // When values are statically known, treat them as such so the new scope's
                    // application generator set is seeded properly.
                    ComputeKind::Static
                } else {
                    ComputeKind::Dynamic {
                        runtime_features: RuntimeFeatureFlags::empty(),
                        value_kind: map_eval_value_to_value_kind(value),
                    }
                }
            })
            .collect();

        let mut hybrid_vars = FxHashMap::default();

        // Bind the control qubits to both the hybrid and classical maps.
        if let Some(Arg::Var(local_var_id, var)) = ctls_arg {
            hybrid_vars.insert(local_var_id, var.value.clone());
            env.bind_variable_in_top_frame(local_var_id, var);
        }

        // Add the values to both environments.
        for arg in args {
            let Arg::Var(local_var_id, var) = arg else {
                continue;
            };
            hybrid_vars.insert(local_var_id, var.value.clone());
            env.bind_variable_in_top_frame(local_var_id, var);
        }

        // Add the dynamic values to the hybrid variables
        Self {
            package_id,
            callable,
            args_compute_kind,
            in_parallel,
            env,
            active_block_count: 1,
            hybrid_vars,
            static_vars: FxHashMap::default(),
            mutable_vars: FxHashSet::default(),
            conditional_writes: None,
            dbg_context: ScopeDbgContext::default(),
            arrays: arrays.into_iter().map(|array| (array, None)).collect(),
        }
    }

    /// Gets the static literal value for the given variable.
    pub fn get_static_value(&self, var_id: VariableId) -> Option<&Literal> {
        self.static_vars.get(&var_id)
    }

    /// Removes the static literal value for the given variable.
    pub fn remove_static_value(&mut self, var_id: VariableId) {
        self.static_vars.remove(&var_id);
    }

    /// Clones the static literal value mappings, which allows callers to cache the mappings across branches.
    pub fn clone_static_var_mappings(&self) -> FxHashMap<VariableId, Literal> {
        self.static_vars.clone()
    }

    /// Sets the static literal value mappings to the given mapping, overwriting any existing mappings.
    pub fn set_static_var_mappings(&mut self, static_vars: FxHashMap<VariableId, Literal>) {
        self.static_vars = static_vars;
    }

    /// Keeps only identical static literal values present in both mappings.
    pub fn keep_matching_static_var_mappings(
        &mut self,
        other_mappings: &FxHashMap<VariableId, Literal>,
    ) {
        // Literal's approximate Double equality is not safe for constant propagation.
        self.static_vars
            .retain(|var_id, lit| match (&*lit, other_mappings.get(var_id)) {
                (Literal::Double(left), Some(Literal::Double(right))) => {
                    left.to_bits() == right.to_bits()
                }
                (left, right) => Some(left) == right,
            });
    }

    /// Gets the value of a hybrid local variable.
    pub fn get_classical_local_value(&self, local_var_id: LocalVarId) -> &Value {
        &self
            .env
            .get(local_var_id)
            .expect("local classcial variable value does not exist")
            .value
    }

    /// Takes an array out of both bindings for mutation; the caller must rebind it before further evaluation.
    pub fn take_local_array(&mut self, local_var_id: LocalVarId) -> Rc<Vec<Value>> {
        if self.is_currently_evaluating_branch() {
            // Classical bindings must retain their pre-branch values.
            return self
                .get_classical_local_value(local_var_id)
                .clone()
                .unwrap_array();
        }

        self.update_hybrid_local_value(local_var_id, Value::unit());
        let variable = self
            .env
            .get_mut(local_var_id)
            .expect("local classical variable value does not exist");
        std::mem::replace(&mut variable.value, Value::unit()).unwrap_array()
    }

    /// Updates the classical local variable values based on the current hybrid local variable values.
    pub fn update_classical_locals_from_hybrid_locals(&mut self) {
        for local_var_id in &self.mutable_vars {
            if self.env.get(*local_var_id).is_none() {
                continue;
            }
            let hybrid_value = self
                .hybrid_vars
                .get(local_var_id)
                .expect("hybrid value should exist");
            let update_value = match hybrid_value {
                Value::Var(hybrid_var) => {
                    // Check to see if there is a static literal value currently tracked for this variable,
                    // and if so, use it to update the classical local variable value instead.
                    if let Some(literal) = self.get_static_value(hybrid_var.id.into())
                        && let Some(literal_val) =
                            map_rir_literal_to_eval_value(*literal, hybrid_var.ty)
                    {
                        literal_val
                    } else {
                        hybrid_value.clone()
                    }
                }
                _ => hybrid_value.clone(),
            };
            if let Some(classical_var) = self.env.get_mut(*local_var_id) {
                classical_var.value = update_value;
            }
        }
    }

    /// Collects the local variable values that have been updated based on the current hybrid local variable values,
    /// allowing callers to choose how to update those in tracked mapping themselves.
    pub fn collect_updated_local_values(&mut self) -> Vec<(LocalVarId, Value)> {
        let mut updated_values = Vec::new();
        for local_var_id in &self.mutable_vars {
            let hybrid_value = self
                .hybrid_vars
                .get(local_var_id)
                .expect("hybrid value should exist");
            if let Value::Var(hybrid_var) = hybrid_value
                && let Some(literal) = self.get_static_value(hybrid_var.id.into())
                && let Some(literal_val) = map_rir_literal_to_eval_value(*literal, hybrid_var.ty)
            {
                // If there is a tracked static literal value for this hybrid variable, use that to check for changes
                // against the classical local variable value instead of the variable itself.
                if let Some(classical_value) = self.env.get(*local_var_id).map(|var| &var.value)
                    && classical_value != &literal_val
                {
                    updated_values.push((*local_var_id, classical_value.clone()));
                }
            } else if let Some(classical_value) = self.env.get(*local_var_id).map(|var| &var.value)
                // Shared arrays cannot have changed independently under copy-on-write.
                && !matches!((classical_value, hybrid_value),
                    (Value::Array(classical), Value::Array(hybrid)) if Rc::ptr_eq(classical, hybrid))
                && classical_value != hybrid_value
            {
                updated_values.push((*local_var_id, classical_value.clone()));
            }
        }
        updated_values
    }

    /// Gets the value of a hybrid local variable.
    pub fn get_hybrid_local_value(&self, local_var_id: LocalVarId) -> &Value {
        self.hybrid_vars
            .get(&local_var_id)
            .expect("local hybrid variable value does not exist")
    }

    // Inserts a value in the hybrid vars map.
    pub fn insert_hybrid_local_value(&mut self, local_var_id: LocalVarId, value: Value) {
        self.hybrid_vars.insert(local_var_id, value);
    }

    // Insert a variable into the mutable variables map.
    pub fn insert_static_var_mapping(&mut self, var_id: VariableId, literal: Literal) {
        self.static_vars.insert(var_id, literal);
    }

    // Inserts a local variable into the set of mutable variables so it will be tracked
    // for updates across evaluation boundaries.
    pub fn insert_mutable_var(&mut self, local_var_id: LocalVarId) {
        self.mutable_vars.insert(local_var_id);
    }

    pub(super) fn protect_outer_locals(
        &mut self,
        span: qsc_eval::PackageSpan,
    ) -> Option<(qsc_eval::PackageSpan, FxHashSet<LocalVarId>)> {
        self.conditional_writes
            .replace((span, self.mutable_vars.clone()))
    }

    /// Determines whether we are currently evaluating a branch within the scope.
    pub fn is_currently_evaluating_branch(&self) -> bool {
        self.active_block_count > 1
    }

    /// Determines whether the classical evaluator has returned from the call scope.
    /// This relies on the fact that the classical evaluator pops the scope when it encounters a return, so when this
    /// happens the number of scopes in the environment will be exactly one.
    pub fn has_classical_evaluator_returned(&self) -> bool {
        self.env.len() == 1
    }

    /// Updates the value of a hybrid local variable.
    pub fn update_hybrid_local_value(&mut self, local_var_id: LocalVarId, value: Value) {
        let Entry::Occupied(mut occupied) = self.hybrid_vars.entry(local_var_id) else {
            panic!("local variable to update does not exist");
        };
        occupied.insert(value);
    }
}

/// A call argument.
pub enum Arg {
    Discard(Value),
    Var(LocalVarId, Variable),
}

impl Arg {
    pub(super) fn is_scalar_literal(&self) -> bool {
        let value = match self {
            Self::Discard(value) => value,
            Self::Var(_, var) => &var.value,
        };
        matches!(value, Value::Int(_) | Value::Double(_) | Value::Bool(_))
    }

    /// Converts the argument into its underlying value.
    pub fn into_value(self) -> Value {
        match self {
            Self::Discard(value) => value,
            Self::Var(_, var) => var.value,
        }
    }
}

/// Represents the possible control flow options that an evaluation can have.
///
/// Note: The `Return` variant is vestigial for the production pipeline.
/// The `return_unify` FIR transform pass eliminates all `ExprKind::Return`
/// nodes before partial evaluation runs. However, partial eval unit tests
/// bypass FIR transforms and evaluate raw FIR, so the `Return` variant
/// and its handling code remain for test compatibility.
pub enum EvalControlFlow {
    Continue(Value),
    Return(Value),
}

impl EvalControlFlow {
    /// Consumes the evaluation control flow and returns its value.
    pub fn into_value(self) -> Value {
        match self {
            EvalControlFlow::Continue(value) | EvalControlFlow::Return(value) => value,
        }
    }

    /// Whether this evaluation control flow is a return.
    pub fn is_return(&self) -> bool {
        match self {
            Self::Continue(_) => false,
            Self::Return(_) => true,
        }
    }

    pub fn map_value<F>(self, f: F) -> Self
    where
        F: FnOnce(Value) -> Value,
    {
        match self {
            Self::Continue(value) => Self::Continue(f(value)),
            Self::Return(value) => Self::Return(f(value)),
        }
    }
}

fn map_eval_value_to_value_kind(value: &Value) -> ValueKind {
    match value {
        Value::Array(elements) => {
            for element in elements.iter() {
                let element_runtime_kind = map_eval_value_to_value_kind(element);
                if element_runtime_kind == ValueKind::Variable {
                    return ValueKind::Variable;
                }
            }

            ValueKind::Constant
        }
        Value::Tuple(elements, _) => {
            for element in elements.iter() {
                let element_runtime_kind = map_eval_value_to_value_kind(element);
                if element_runtime_kind == ValueKind::Variable {
                    return ValueKind::Variable;
                }
            }
            ValueKind::Constant
        }
        Value::Result(Result::Loss) | Value::Var(_) => ValueKind::Variable,
        Value::BigInt(_)
        | Value::Bool(_)
        | Value::Closure(_)
        | Value::Double(_)
        | Value::Global(..)
        | Value::GlobalWithArgs(..)
        | Value::Int(_)
        | Value::Pauli(_)
        | Value::Qubit(_)
        | Value::Range(_)
        | Value::Result(Result::Val(_) | Result::Id(_))
        | Value::String(_) => ValueKind::Constant,
    }
}

#[cfg(test)]
mod tests {
    use super::{Arg, Scope};
    use qsc_eval::{Variable, val::Value};
    use qsc_fir::fir::PackageId;
    use std::rc::Rc;

    /// Creates the paired classical and hybrid bindings used by partial evaluation.
    fn scope_with_array() -> Scope {
        let mut values = Vec::with_capacity(4);
        values.push(Value::Int(1));
        Scope::new(
            PackageId::CORE,
            None,
            vec![Arg::Var(
                0_usize.into(),
                Variable {
                    name: "values".into(),
                    value: Value::Array(Rc::new(values)),
                    span: Default::default(),
                },
            )],
            None,
            false,
            Vec::new(),
        )
    }

    #[test]
    /// Verifies that internal bindings do not force a copy or discard spare vector capacity.
    fn taking_unaliased_array_reuses_storage() {
        let mut scope = scope_with_array();
        let original = scope
            .get_classical_local_value(0_usize.into())
            .clone()
            .unwrap_array()
            .as_ptr();
        let mut values = scope.take_local_array(0_usize.into());
        assert_eq!(Rc::strong_count(&values), 1);
        Rc::make_mut(&mut values).push(Value::Int(2));
        assert_eq!(values.as_ptr(), original);
    }

    #[test]
    /// Verifies that a real Q# alias still triggers copy-on-write.
    fn taking_aliased_array_preserves_alias() {
        let mut scope = scope_with_array();
        let alias = scope
            .get_classical_local_value(0_usize.into())
            .clone()
            .unwrap_array();
        let mut values = scope.take_local_array(0_usize.into());
        Rc::make_mut(&mut values).push(Value::Int(2));
        assert_eq!(&*alias, &[Value::Int(1)]);
        assert_eq!(&*values, &[Value::Int(1), Value::Int(2)]);
    }

    #[test]
    /// Verifies that branch-local mutation preserves the classical and hybrid snapshots.
    fn taking_array_in_dynamic_branch_preserves_bindings() {
        let mut scope = scope_with_array();
        scope.active_block_count += 1;
        let mut values = scope.take_local_array(0_usize.into());
        Rc::make_mut(&mut values).push(Value::Int(2));
        for binding in [
            scope.get_classical_local_value(0_usize.into()),
            scope.get_hybrid_local_value(0_usize.into()),
        ] {
            assert_eq!(binding, &Value::Array(vec![Value::Int(1)].into()));
        }
    }

    #[test]
    /// Shared arrays are unchanged even when their elements do not compare equal to themselves.
    fn collecting_updates_skips_identical_array_storage() {
        let mut scope = scope_with_array();
        let value = Value::Array(vec![Value::Double(f64::NAN)].into());
        scope.update_hybrid_local_value(0_usize.into(), value.clone());
        scope
            .env
            .update_variable_in_top_frame(0_usize.into(), value);
        scope.insert_mutable_var(0_usize.into());
        assert_eq!(
            scope.collect_updated_local_values(),
            [] as [(qsc::fir::LocalVarId, qsc::interpret::Value); 0]
        );
    }

    #[test]
    /// Arrays updated by the classical evaluator still propagate to the hybrid binding.
    fn collecting_updates_detects_replaced_array_storage() {
        let mut scope = scope_with_array();
        let value = Value::Array(vec![Value::Int(2)].into());
        scope
            .env
            .update_variable_in_top_frame(0_usize.into(), value.clone());
        scope.insert_mutable_var(0_usize.into());
        assert_eq!(
            scope.collect_updated_local_values(),
            vec![(0_usize.into(), value)]
        );
    }
}
