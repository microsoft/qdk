//! An adapter whose calls take the steps a test scripts: sent below, left
//! pending, or refused, before or after its call below.
//!
//! An adapter's call may take several steps, some below and some its own,
//! as a decoder's does: it sends a round of syndrome extraction, then
//! waits on its own decoding. The adapter-on-an-executor tests, and the
//! associativity test scenarios, take it through each outcome:
//! - a step left pending, its call continued at the next `adapt`;
//! - a step refused before or after its call below, which the composition
//!   reports as a refusal or a failure;
//! - a call after a refused pending call, which is a new call.
//!
//! Also here: [`FakeAdaptStep`], one scripted step.

use std::collections::VecDeque;
use std::task::{Context, Poll};

use crate::fakes::FakeGateSet;
use crate::{Adapter, Batch, Executor, ProtocolError, Replies, Retry, Seed};

/// What a [`FakeScriptedStepsAdapter`] does at one `adapt`.
#[derive(Clone, Copy, Debug)]
pub enum FakeAdaptStep {
    /// Sends the call below, and replies as the executor below does.
    Forward,
    /// Sends the call below, then leaves the call pending, as an adapter
    /// waiting on its own next step: the next `adapt` continues the call.
    ForwardThenWait,
    /// Sends the call below, then finds its own next step busy.
    ForwardThenRefuse,
    /// Finds its first step busy, sending nothing below.
    Refuse,
    /// Leaves the call pending before sending anything below, as an adapter
    /// waiting on its own first step: the next `adapt` continues the call.
    Wait,
    /// Completes the call, sending nothing more below, as an adapter whose
    /// call below already ran.
    Complete,
}

/// Takes each `adapt` as its next step says, as an adapter whose calls
/// take several steps, some below and some its own.
pub struct FakeScriptedStepsAdapter(VecDeque<FakeAdaptStep>);

impl FakeScriptedStepsAdapter {
    /// Takes `steps` in order, one for each `adapt` that ends a step.
    pub fn new(steps: impl IntoIterator<Item = FakeAdaptStep>) -> Self {
        Self(steps.into_iter().collect())
    }
}

impl Adapter for FakeScriptedStepsAdapter {
    type Above = FakeGateSet;
    type Below = FakeGateSet;

    fn accepted_set(&self, below: &FakeGateSet) -> FakeGateSet {
        below.clone()
    }

    fn sent_set(&self, received: &FakeGateSet) -> FakeGateSet {
        received.clone()
    }

    /// Takes the next step; a step whose call below is pending is taken
    /// again at the next `adapt`.
    fn adapt(
        &mut self,
        cx: &mut Context<'_>,
        call: &[Batch<'_, FakeGateSet>],
        seed: Seed,
        replies: &mut Replies<FakeGateSet>,
        below: &mut impl Executor<Set = FakeGateSet>,
    ) -> Poll<Result<(), ProtocolError>> {
        let step = *self
            .0
            .front()
            .expect("the script has a step for each adapt");
        if let FakeAdaptStep::Wait = step {
            self.0.pop_front();
            cx.waker().wake_by_ref();
            return Poll::Pending;
        }
        let sent = match step {
            FakeAdaptStep::Refuse | FakeAdaptStep::Complete => Ok(()),
            _ => match below.execute(cx, call, seed, replies) {
                Poll::Pending => return Poll::Pending,
                Poll::Ready(sent) => sent,
            },
        };
        self.0.pop_front();
        sent?;
        match step {
            FakeAdaptStep::Forward | FakeAdaptStep::Complete => Poll::Ready(Ok(())),
            FakeAdaptStep::ForwardThenWait | FakeAdaptStep::Wait => {
                cx.waker().wake_by_ref();
                Poll::Pending
            }
            FakeAdaptStep::ForwardThenRefuse | FakeAdaptStep::Refuse => Poll::Ready(Err(
                ProtocolError::refused(Retry::Later, "the next step is busy"),
            )),
        }
    }
}
