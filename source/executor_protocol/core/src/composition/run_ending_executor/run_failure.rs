//! The failure that ended a run, kept so that every later call of the run
//! fails with it, without reaching the executor below.
//!
//! It exists because a failure leaves the shots' state unknown: the
//! executor below may hold part of a call's work. A driver may still call
//! again: one that retries, or one that ignores the error. Without it, that
//! call would run on the unknown state, and its readouts would look valid;
//! or each executor would have to remember its own failure.
//!
//! The cases that need it:
//! - a device lost mid-call, as when its link drops: a later call gets
//!   that failure, not a new error from a link already gone;
//! - an adapter that fails a call after sending part of it below: no part
//!   below gets another call of the run, though the run still ends their
//!   shots and finishes them.
//!
//! How Rust shapes it: **the two error paths are `#[cold]` and out of
//! line**, so [`RunFailure::during`], inlined into every call, adds one
//! test of an `Option` before the call.

use std::task::Poll;

use crate::ProtocolError;

/// The failure that ended a run, if one did: a run whose call failed
/// gives that failure to every later call, without calling below, as the
/// executor below may hold state the failure left unknown.
#[derive(Default)]
pub(crate) struct RunFailure(Option<ProtocolError>);

impl RunFailure {
    /// `execute`'s poll, keeping its error when that ends the run; once the
    /// run has ended, the failure that ended it, and `execute` is not
    /// called.
    #[inline]
    pub(crate) fn during(
        &mut self,
        execute: impl FnOnce() -> Poll<Result<(), ProtocolError>>,
    ) -> Poll<Result<(), ProtocolError>> {
        if self.0.is_some() {
            return self.ended();
        }
        match execute() {
            Poll::Ready(Err(error)) => Poll::Ready(Err(self.remember_if_ended(error))),
            poll => poll,
        }
    }

    /// Why the run ended, given to every call after it did.
    #[cold]
    #[inline(never)]
    fn ended(&self) -> Poll<Result<(), ProtocolError>> {
        Poll::Ready(Err(self.0.clone().expect("the run has ended")))
    }

    /// `error`, kept as the run's failure when it ends the run.
    #[cold]
    #[inline(never)]
    fn remember_if_ended(&mut self, error: ProtocolError) -> ProtocolError {
        if error.ends_the_run() {
            self.0 = Some(error.clone());
        }
        error
    }
}

#[cfg(test)]
mod tests;
