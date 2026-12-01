//! The protocol's checks on the calls entering one part, run around the
//! part's work. They cover a checked call, one that holds a checked batch
//! ([`Batch::checked`]), from its first `execute` until it is ready:
//! - before the work, a new call's instructions are checked against the
//!   set the part accepts, and a call made after `Pending` must be the
//!   pending one;
//! - after the work, once the call is ready, its reply must hold the
//!   readouts and statuses the call gives.
//!
//! For instance, a driver under development marks its batches checked: an
//! instruction a part does not accept is refused, naming that part, and a
//! reply missing a readout fails the call rather than shifting every later
//! readout. What the checks give and cost, for a user choosing them, is on
//! [`Batch::checked`].
//!
//! The composition runs them around the work of each part that receives
//! calls, the executor and each adapter on it:
//!
//! ```text
//! if checks.cover(call) { checks.before(set, call, replies)? }
//! let poll = <the work>;
//! if checks.cover(call) { poll = checks.after(call, replies, poll) }
//! ```

use std::task::Poll;

use super::pending_call::PendingCall;
use super::per_call::expected_readouts;
use super::per_reply::check_reply_counts;
use super::reply_at::ReplyAt;
use crate::{Batch, InstructionSet, ProtocolError, Replies};

/// The checks of the calls entering one part.
#[derive(Default)]
pub(crate) struct CallChecks {
    /// The checked call in progress, from its first `execute` until it is
    /// ready.
    call: Option<CheckedCall>,
}

/// What the checks keep of a checked call until it is ready.
#[derive(Clone, Copy)]
struct CheckedCall {
    /// Where its reply starts in the caller's replies.
    reply_at: ReplyAt,
    /// The readouts it gives, which its reply must hold.
    readouts: usize,
    /// Set once it is left `Pending`: a call called next must be it.
    pending: Option<PendingCall>,
}

impl CallChecks {
    /// Whether the checks cover `call`: it holds a checked batch, or a
    /// checked call is in progress.
    #[inline]
    pub(crate) fn cover<S: InstructionSet>(&self, call: &[Batch<'_, S>]) -> bool {
        self.call.is_some() || call.iter().any(Batch::is_checked)
    }

    /// Checks `call` before the work: a new call's checked batches against
    /// `set`, the set the part accepts; a call after `Pending`, that it is
    /// the pending one.
    ///
    /// Fails as [`expected_readouts`] or [`PendingCall::resumed_by`] does;
    /// a pending call then stays pending.
    #[inline]
    pub(crate) fn before<S: InstructionSet>(
        &mut self,
        set: &S,
        call: &[Batch<'_, S>],
        replies: &Replies<S>,
    ) -> Result<(), ProtocolError> {
        if let Some(CheckedCall {
            pending: Some(pending),
            ..
        }) = &self.call
        {
            return pending.resumed_by(call, replies);
        }
        self.call = Some(CheckedCall {
            reply_at: ReplyAt::end_of(replies),
            readouts: expected_readouts(set, call)?,
            pending: None,
        });
        Ok(())
    }

    /// Checks `poll`, the work's result on `call`: once it is done, the
    /// reply has the call's counts ([`check_reply_counts`]). A `Pending`
    /// call is kept; a ready one is forgotten.
    #[inline]
    pub(crate) fn after<S: InstructionSet>(
        &mut self,
        call: &[Batch<'_, S>],
        replies: &Replies<S>,
        poll: Poll<Result<(), ProtocolError>>,
    ) -> Poll<Result<(), ProtocolError>> {
        match poll {
            Poll::Pending => {
                if let Some(checked) = &mut self.call {
                    checked.pending = Some(PendingCall::left(call, replies));
                }
                Poll::Pending
            }
            Poll::Ready(Ok(())) => match self.call.take() {
                Some(checked) => Poll::Ready(check_reply_counts(
                    call,
                    checked.reply_at,
                    checked.readouts,
                    replies,
                )),
                None => Poll::Ready(Ok(())),
            },
            Poll::Ready(Err(error)) => {
                self.call = None;
                Poll::Ready(Err(error))
            }
        }
    }

    /// Forgets the call in progress, for a part's `finish`.
    pub(crate) fn forget(&mut self) {
        self.call = None;
    }
}

#[cfg(test)]
mod tests;
