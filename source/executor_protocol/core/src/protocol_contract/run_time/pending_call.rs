//! A call left pending, and the check that the call made again is the same
//! one.
//!
//! An executor returns `Pending` when it cannot reply at once: a device
//! takes time per call, and meanwhile the caller's thread prepares the next
//! call ([`Executor`](crate::Executor)). The executor goes on with the call
//! when it is called again, appending its reply after what it appended
//! before. If the caller sent another call instead, or replies that lost
//! what they held, readouts would land on the wrong shots. The protocol's
//! call checks
//! ([`CallChecks`](crate::protocol_contract::run_time::CallChecks)) make it
//! for every checked call.

use super::reply_at::ReplyAt;
use crate::call::shots_in;
use crate::protocol_contract::ProtocolContract;
use crate::{Batch, InstructionSet, ProtocolError, Replies, Retry};

/// A call left `Pending`: its shape, and where the replies ended when it
/// was left.
#[derive(Clone, Copy)]
pub(crate) struct PendingCall {
    /// The call's shape, which the call made again must have.
    shape: CallShape,
    /// Where the replies ended when the call was left pending. The executor
    /// may have appended part of its reply by then.
    left_at: ReplyAt,
}

impl PendingCall {
    /// `call`, left pending on `replies` as they are now.
    #[inline]
    pub(crate) fn left<S: InstructionSet>(call: &[Batch<'_, S>], replies: &Replies<S>) -> Self {
        Self {
            shape: CallShape::of(call),
            left_at: ReplyAt::end_of(replies),
        }
    }

    /// Checks that `call`, made again, is the call left pending, and that
    /// `replies` still hold all they held then. Replies that hold less have
    /// lost what the executor, or the parts before it, appended, and no part
    /// can rebuild it.
    ///
    /// Kept out of line, since only a call made again runs it.
    ///
    /// # Errors
    ///
    /// Each names [`OneCallAtATime`](ProtocolContract::OneCallAtATime):
    /// - a refusal, for a call of another shape;
    /// - a failure, for replies that shrank.
    #[inline(never)]
    pub(crate) fn resumed_by<S: InstructionSet>(
        &self,
        call: &[Batch<'_, S>],
        replies: &Replies<S>,
    ) -> Result<(), ProtocolError> {
        if CallShape::of(call) != self.shape {
            return Err(another_call_pending());
        }
        if replies.readouts.len() < self.left_at.readouts
            || replies.statuses.len() < self.left_at.statuses
        {
            return Err(replies_shrunk());
        }
        Ok(())
    }
}

/// A call's counts of batches and of shots. A call left `Pending` must be
/// made again unchanged, so a call of another shape is another call.
///
/// Only the counts are compared, the cheapest check on a call's hot path. A
/// call with the same counts but other shots or instructions passes, and
/// what follows is unspecified
/// ([`Executor::execute`](crate::Executor::execute)).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct CallShape {
    /// How many batches the call holds.
    batches: usize,
    /// How many shots the call holds, over all its batches.
    shots: usize,
}

impl CallShape {
    /// The shape of `call`.
    fn of<S: InstructionSet>(call: &[Batch<'_, S>]) -> Self {
        Self {
            batches: call.len(),
            shots: shots_in(call),
        }
    }
}

/// The refusal of a call sent while another is pending. The pending call
/// must be made again, unchanged, until it is `Ready`.
#[cold]
fn another_call_pending() -> ProtocolError {
    ProtocolError::refused(
        Retry::Never,
        ProtocolContract::OneCallAtATime.message(
            "the caller sent another call while one was pending: call the pending call again, unchanged, until it is ready",
        ),
    )
}

/// The failure of a pending call made again on replies that hold less than
/// when it was left. Cold and out of line, so that a successful call's code
/// stays small.
#[cold]
#[inline(never)]
fn replies_shrunk() -> ProtocolError {
    ProtocolError::failed(ProtocolContract::OneCallAtATime.message(
        "the call left pending was called again on replies that hold less than when it was \
         left pending: what they held is lost",
    ))
}

#[cfg(test)]
mod tests;
