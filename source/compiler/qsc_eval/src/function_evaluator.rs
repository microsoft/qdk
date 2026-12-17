// Copyright (c) Microsoft Corporation.
// Licensed under the MIT License.

use crate::backend::{Backend, TracingBackend};
use crate::output::GenericReceiver;
use crate::val::Value;
use crate::{Env, ErrorBehavior, State, StepAction, StepResult};
use qsc_fir::fir::{
    CallableImpl, CallableKind, ExecGraph, ExecGraphConfig, ExecGraphExpr, ExecGraphNode, ExprKind,
    Global, Lit, PackageId, PackageStoreLookup, Res,
};

/// A zero-sized backend used only to evaluate classical arithmetic functions.
struct ClassicalBackend;

impl Backend for ClassicalBackend {}

/// Try to fold a classical function body with its arguments already bound.
/// Stop before operations and intrinsics, and bound the work even for a
/// nonterminating function. A failed attempt leaves the runtime call intact.
pub fn try_fold(
    globals: &impl PackageStoreLookup,
    package: PackageId,
    graph: ExecGraph,
    mut env: Env,
) -> Option<Value> {
    // Count graph nodes, including jumps and nested calls. A function
    // with constant inputs need not terminate.
    const STEP_LIMIT: usize = 65_536;
    let mut state = State::new(
        package,
        graph,
        ExecGraphConfig::NoDebug,
        None,
        ErrorBehavior::FailOnError,
    );
    let mut steps = STEP_LIMIT;
    let result = state
        .eval_while(
            globals,
            &mut env,
            &mut TracingBackend::no_tracer(&mut ClassicalBackend),
            &mut GenericReceiver::new(&mut std::io::sink()),
            &[],
            StepAction::Continue,
            |state, node| {
                if steps == 0 {
                    return false;
                }
                steps -= 1;
                can_fold_step(globals, state, node)
            },
        )
        .ok()?;
    match result {
        StepResult::Return(value) => Some(value),
        _ => None,
    }
}

// Only speculate on scalar arithmetic. A step bound alone cannot limit
// allocation by array expressions. Check each callee before entering it.
fn can_fold_step(globals: &impl PackageStoreLookup, state: &State, node: &ExecGraphNode) -> bool {
    let ExecGraphNode::Expr(expr, _) = node else {
        return !matches!(node, ExecGraphNode::ParStart(_) | ExecGraphNode::ParEnd);
    };
    match expr {
        ExecGraphExpr::Expr(id) => matches!(
            globals.get_expr((state.package, *id).into()).kind,
            ExprKind::Lit(Lit::Int(_) | Lit::Double(_) | Lit::Bool(_))
                | ExprKind::Var(Res::Item(_), _)
        ),
        ExecGraphExpr::Call { .. } => {
            // The argument is in the value register and the callee is on the stack.
            let id = match state.val_stack.last().and_then(|frame| frame.last()) {
                Some(Value::Global(id, _)) => *id,
                Some(Value::GlobalWithArgs(callable)) => callable.id,
                _ => return false,
            };
            matches!(
                globals.get_global(id),
                Some(Global::Callable(c)) if c.kind == CallableKind::Function
                    && matches!(c.implementation, CallableImpl::Spec(_))
            )
        }
        ExecGraphExpr::Var(_)
        | ExecGraphExpr::BinOp { .. }
        | ExecGraphExpr::UnOp(_)
        | ExecGraphExpr::Tuple(_) => true,
        _ => false,
    }
}

/// Helper to evaluate Q# functions.
pub(crate) struct FunctionEvaluator {
    /// Evaluation environment.
    env: Env,
    /// Function to evaluate.
    function_val: Value,
    /// Package containing the function.
    package: qsc_fir::fir::PackageId,
}

impl FunctionEvaluator {
    pub(crate) fn new(function_val: Value) -> Result<Self, String> {
        let package = match &function_val {
            Value::Closure(closure) => closure.id.package,
            Value::Global(id, _) => id.package,
            Value::GlobalWithArgs(global) => global.id.package,
            _ => return Err("classical arithmetic function must be callable".to_string()),
        };

        Ok(Self {
            env: Env::default(),
            function_val,
            package,
        })
    }

    /// Evaluates Q# function on the given input.
    pub(crate) fn evaluate(
        &mut self,
        globals: &impl PackageStoreLookup,
        input: Value,
    ) -> Result<Value, String> {
        let mut scratch = ClassicalBackend;
        let mut backend = TracingBackend::no_tracer(&mut scratch);
        let mut sink = std::io::sink();
        let mut receiver = GenericReceiver::new(&mut sink);
        crate::invoke(
            self.package,
            None,
            globals,
            ExecGraphConfig::NoDebug,
            &mut self.env,
            &mut backend,
            &mut receiver,
            self.function_val.clone(),
            input,
        )
        .map_err(|(err, _)| err.to_string())
    }
}
