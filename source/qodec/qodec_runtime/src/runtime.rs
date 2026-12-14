// Copyright (c) Microsoft Corporation.
// Licensed under the MIT License.

//! [`Runtime`]: a qodec layer, or a chain of them, over a bottom executor,
//! seen as one executor for batches of top-ISA calls.

use super::{
    executor::Executor,
    isa::Isa,
    protocol::{BasicReadout, Call, Fault, FaultKind, QodecLayer, QodecLayers, Reply},
};
use std::{fmt, sync::Arc};

/// What a [`Runtime`] asks of the executor at the bottom: it appends one
/// result per bottom-ISA call that has observe outcomes or flags, in call
/// order, or fails with `E`, which loses the shot. Recoverable conditions go
/// in each result's [`Status`](crate::Status) instead.
pub trait BatchExecutor<E>:
    Executor<Input = Vec<Call>, Output = Vec<BasicReadout>, ReturnTy = Result<(), E>>
{
}

impl<E, X> BatchExecutor<E> for X where
    X: Executor<Input = Vec<Call>, Output = Vec<BasicReadout>, ReturnTy = Result<(), E>> + ?Sized
{
}

/// The runtime of one shot of a qodec: every layer chained over a bottom
/// executor that fails with `E`.
pub type QodecRuntime<'a, E> = Runtime<QodecLayers, Box<dyn BatchExecutor<E> + 'a>, E>;

/// A qodec layer `L` over a bottom executor `B` that fails with `E`.
///
/// ```text
///   │ Vec<Call>   top ISA                  ▲ Vec<BasicReadout>   Result<(), QodecRuntimeError<E>>
///  ┌▼──────────────────────────────────────┴───────────────────────────────────┐
///  │ Runtime   checks each call against the top ISA; any other error loses the │
///  │           shot                                                            │
///  │ ┌───────────────────────────────────────────────────────────────────────┐ │
///  │ │ layer: L                                                              │ │
///  │ └───────────────────────────────────────────────────────────────────────┘ │
///  └┬──────────────────────────────────────▲───────────────────────────────────┘
///   │ Vec<Call>   bottom ISA               │ Vec<BasicReadout>   Result<(), E>
/// ```
///
/// It answers like the [`BatchExecutor`] it drives: one result per call that
/// has observe outcomes or flags, in call order, appended to the caller's
/// buffer.
///
/// It checks only that each call is well formed. A call on a block that is not
/// live, or of the wrong type, fails in the layers and loses the shot; compose a
/// [`TypeChecker`](crate::TypeChecker) on top to reject such a batch instead.
pub struct Runtime<L, B, E> {
    layer: L,
    bottom: Bottom<B, E>,
    top: Arc<Isa>,
    poisoned: bool,
    /// The layer's replies to the batch being run, reused across batches.
    replies: Vec<Reply>,
}

/// The bottom executor, seen by the layers.
struct Bottom<B, E> {
    executor: B,
    isa: Arc<Isa>,
    /// The executor's error, while a [`FaultKind::Bottom`] fault carries the
    /// news up the layers.
    error: Option<E>,
    /// The executor's results for the batch being run, reused across batches.
    readouts: Vec<BasicReadout>,
}

impl<B: BatchExecutor<E>, E> Executor for Bottom<B, E> {
    type Input = Vec<Call>;
    type Output = Vec<Reply>;
    type ReturnTy = Result<(), Fault>;

    fn execute(&mut self, calls: Vec<Call>, output: &mut Vec<Reply>) -> Result<(), Fault> {
        let shapes: Vec<(usize, usize)> = calls
            .iter()
            .filter_map(|c| self.isa.shape(c.instruction_id))
            .collect();
        self.readouts.clear();
        if let Err(e) = self.executor.execute(calls, &mut self.readouts) {
            self.error = Some(e);
            return Err(Fault::new(FaultKind::Bottom, ""));
        }
        if self.readouts.len() != shapes.len() {
            return Err(Fault::protocol(format!(
                "the executor returned {} results for {} calls that have results",
                self.readouts.len(),
                shapes.len()
            )));
        }
        if self
            .readouts
            .iter()
            .zip(&shapes)
            .any(|(r, &(outcomes, flags))| r.outcomes.len() != outcomes || r.flags.len() != flags)
        {
            return Err(Fault::protocol(
                "the executor returned a result of the wrong shape",
            ));
        }
        output.extend(self.readouts.drain(..).map(Reply::Ready));
        Ok(())
    }
}

impl<L, B, E> Runtime<L, B, E> {
    /// Runs `layer` from the `top` ISA down to `executor`, which runs the
    /// `bottom` ISA.
    pub fn new(layer: L, executor: B, top: &Arc<Isa>, bottom: &Arc<Isa>) -> Self {
        Self {
            layer,
            bottom: Bottom {
                executor,
                isa: Arc::clone(bottom),
                error: None,
                readouts: Vec::new(),
            },
            top: Arc::clone(top),
            poisoned: false,
            replies: Vec::new(),
        }
    }

    /// The layer.
    pub fn layer(&self) -> &L {
        &self.layer
    }

    /// The layer, mutably.
    pub fn layer_mut(&mut self) -> &mut L {
        &mut self.layer
    }

    /// The bottom executor.
    pub fn executor(&self) -> &B {
        &self.bottom.executor
    }

    /// The bottom executor, mutably.
    pub fn executor_mut(&mut self) -> &mut B {
        &mut self.bottom.executor
    }

    /// Ends the shot and returns the bottom executor.
    pub fn into_executor(self) -> B {
        self.bottom.executor
    }

    /// Whether the shot is lost: every further batch fails.
    pub fn is_poisoned(&self) -> bool {
        self.poisoned
    }

    /// Rejects the batch, without effect, if a call is malformed.
    fn check(&self, calls: &[Call]) -> Result<(), QodecRuntimeError<E>> {
        if self.poisoned {
            return Err(QodecRuntimeError::Poisoned);
        }
        for call in calls {
            self.top
                .parse_call(call.instruction_id, &call.parameters)
                .map_err(|e| QodecRuntimeError::Rejected(Fault::invalid(e).at_layer(0)))?;
        }
        Ok(())
    }
}

impl<L: QodecLayer, B: BatchExecutor<E>, E> Executor for Runtime<L, B, E> {
    type Input = Vec<Call>;
    type Output = Vec<BasicReadout>;
    type ReturnTy = Result<(), QodecRuntimeError<E>>;

    fn execute(
        &mut self,
        calls: Vec<Call>,
        output: &mut Vec<BasicReadout>,
    ) -> Result<(), QodecRuntimeError<E>> {
        self.check(&calls)?;
        let expected = calls
            .iter()
            .filter(|c| self.top.shape(c.instruction_id).is_some())
            .count();
        // Any error past the checks loses the shot.
        self.replies.clear();
        let result = self.layer.adapt(calls, &mut self.replies, &mut self.bottom);
        if let Err(fault) = result {
            self.poisoned = true;
            return Err(match self.bottom.error.take() {
                Some(e) if fault.kind == FaultKind::Bottom => QodecRuntimeError::Bottom(e),
                _ => QodecRuntimeError::Fault(fault),
            });
        }
        if self.replies.len() != expected {
            self.poisoned = true;
            return Err(QodecRuntimeError::Fault(Fault::protocol(format!(
                "{} results for {expected} calls that have results",
                self.replies.len()
            ))));
        }
        output.extend(self.replies.drain(..).map(Reply::into_ready));
        Ok(())
    }
}

/// An error of a [`Runtime`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum QodecRuntimeError<E> {
    /// The bottom executor returned `Err`. The shot is lost.
    Bottom(E),
    /// A call of the batch is malformed (an unknown instruction or a bad
    /// argument) or, with a [`TypeChecker`](crate::TypeChecker) on top,
    /// ill-typed (an operand that is not a live block of the declared type).
    /// Nothing in the batch ran; the shot goes on.
    Rejected(Fault),
    /// A layer failed. The shot is lost.
    Fault(Fault),
    /// An earlier error lost the shot; start a new one.
    Poisoned,
}

impl<E: fmt::Display> fmt::Display for QodecRuntimeError<E> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            QodecRuntimeError::Bottom(e) => write!(f, "bottom executor error: {e}"),
            QodecRuntimeError::Rejected(fault) | QodecRuntimeError::Fault(fault) => {
                write!(f, "{fault}")
            }
            QodecRuntimeError::Poisoned => write!(f, "the shot is lost; start a new one"),
        }
    }
}

impl<E: fmt::Debug + fmt::Display> std::error::Error for QodecRuntimeError<E> {}
