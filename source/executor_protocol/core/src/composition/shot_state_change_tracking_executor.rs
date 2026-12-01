//! The shot-state-change-tracking executor: the executor below an adapter,
//! as the adapter sees it during one call, noting whether a shot's state
//! may have changed below.
//!
//! A shot's state **may have changed** below, so that sending the call
//! again could repeat it, once:
//! - a call below completed: its shots ran;
//! - a call below failed: part of it may have run, and its shots' state is
//!   unknown;
//! - shots were ended below: their state is gone.
//!
//! A call below that was refused, or found a mismatch, changed no shot's
//! state: both promise that nothing ran. A call still pending counts once
//! it completes. It keeps one flag for the whole call, not a state per
//! shot.
//!
//! It exists so that a caller can trust a refusal. A refusal says nothing
//! of the call ran, so the caller may send it again. An adapter should
//! refuse only before its call changes a shot's state, but it may refuse
//! after a shot's state changed below. This type notes whether one may
//! have, so that the composition turns such a refusal into a failure. It also
//! ignores a `finish` the adapter calls on it, since the composition
//! finishes that executor itself, after the adapter. Without it, a caller
//! that retried a refused call would run its shots twice.
//!
//! The cases that need it:
//! - an adapter that splits a call in two below, and passes on the
//!   refusal of the second: the first half's shots ran, so the refusal is
//!   a failure;
//! - an adapter whose `finish` also finishes the executor below: that
//!   executor is still finished once, after the adapter.
//!
//! How Rust shapes it: **a borrow, made afresh each time.** It holds
//! `&mut` borrows of the executor below and of a flag the composition reads,
//! made each time the composition lends the executor below to the adapter
//! (`adapt`, `end_shots`, `finish`), so it keeps no state of its own.

use std::task::{Context, Poll};

use crate::{Batch, Capabilities, Executor, ProtocolError, Replies, Seed, ShotId};

/// The executor below an adapter, as the adapter's `adapt`, `end_shots`
/// and `finish` receive it as `below`. It acts as that executor, with two
/// exceptions:
///
/// - It notes whether a shot's state may have changed below, so that a
///   later refusal of the adapter's call becomes a failure
///   ([`AdapterCallState`](super::AdapterCallState)).
/// - It ignores `finish`: the composition finishes the executor below after
///   the adapter's own `finish`.
pub(crate) struct ShotStateChangeTrackingExecutor<'a, C: ?Sized> {
    /// The executor below.
    below: &'a mut C,
    /// Whether a shot's state may have changed below during the adapter's
    /// call, as the module's header defines it.
    shot_state_may_have_changed: &'a mut bool,
}

impl<'a, C: ?Sized> ShotStateChangeTrackingExecutor<'a, C> {
    /// `below`, noting in `shot_state_may_have_changed` whether a shot's
    /// state may have changed below.
    #[inline]
    pub(crate) fn new(below: &'a mut C, shot_state_may_have_changed: &'a mut bool) -> Self {
        Self {
            below,
            shot_state_may_have_changed,
        }
    }
}

impl<C: Executor + ?Sized> Executor for ShotStateChangeTrackingExecutor<'_, C> {
    type Set = C::Set;

    fn accepted_set(&self) -> &Self::Set {
        self.below.accepted_set()
    }

    #[inline]
    fn execute(
        &mut self,
        cx: &mut Context<'_>,
        call: &[Batch<'_, Self::Set>],
        seed: Seed,
        replies: &mut Replies<Self::Set>,
    ) -> Poll<Result<(), ProtocolError>> {
        let poll = self.below.execute(cx, call, seed, replies);
        if let Poll::Ready(result) = &poll {
            // A refusal or a mismatch below changed no shot's state.
            *self.shot_state_may_have_changed |= result
                .as_ref()
                .map_or_else(ProtocolError::ends_the_run, |()| true);
        }
        poll
    }

    fn name(&self) -> &str {
        self.below.name()
    }

    fn capabilities(&self) -> Capabilities {
        self.below.capabilities()
    }

    fn end_shots(&mut self, shots: &[ShotId]) {
        *self.shot_state_may_have_changed |= !shots.is_empty();
        self.below.end_shots(shots);
    }

    /// Ignores the call: the composition finishes the executor below after
    /// the adapter.
    fn finish(&mut self) {}
}

#[cfg(test)]
mod tests;
