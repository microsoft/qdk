//! A call through an adapter on the executor below it, as one executor:
//! the protocol's rules around the adapter's `adapt`, for one call or one
//! `drive`.
//!
//! It exists so that every call through an adapter keeps the same rules,
//! wherever the adapter sits:
//! - the protocol's checks run before and after `adapt`, for the calls
//!   they cover ([`CallChecks`]);
//! - a call left `Pending` is continued by the next `execute`;
//! - an error names the adapter, unless it names a part already;
//! - a refusal is a failure once a shot's state may have changed below,
//!   since sending the call again could repeat that change.
//!
//! Without it, each composition that holds an adapter would write these
//! rules, and they could drift apart.
//!
//! The cases that need it are the three places an adapter meets the
//! executor below it:
//! - an adapter composed on an executor (`relay.on(simulator)?`), on each
//!   call: [`AdapterExecutorComposition`](super::AdapterExecutorComposition);
//! - an adapter composition called as one adapter, by a user's adapter
//!   that delegates to it: its lower adapter on the executor it receives as
//!   `below`, on each call ([`AdapterComposition`](super::AdapterComposition));
//! - a driver composed through an adapter (`driver.through(relay)`): its
//!   adapter on the executor it is driven on, for each drive
//!   ([`DriverComposition`](super::DriverComposition)).
//!
//! The file also holds [`AdapterCallState`], what a call keeps across its
//! `execute`s, and [`leaving`], what an error becomes as it leaves the
//! adapter.
//!
//! How Rust shapes it:
//! - **Every part is borrowed, with a lifetime `'a`** (hence `Mut`, as in
//!   Rust's `RefMut`). Only this way can the three compositions share it:
//!   one owns its executor below, the other two receive theirs as a `&mut`
//!   for one call or one drive
//!   ([`AdapterExecutorComposition`](super::AdapterExecutorComposition) says
//!   more). The borrow is a few references, built and inlined away on each
//!   call.
//! - **Each composition keeps its parts, and their state**, for its own
//!   span (its life, a run, a drive). So each reset stays in that
//!   composition's file.

use std::sync::OnceLock;
use std::task::{Context, Poll};

use super::pair_name;
use super::shot_state_change_tracking_executor::ShotStateChangeTrackingExecutor;
use crate::protocol_contract::run_time::CallChecks;
use crate::{Adapter, Batch, Capabilities, Executor, ProtocolError, Replies, Seed, ShotId};

/// What a call through the adapter keeps across its `execute`s, kept by the
/// composition holding the adapter.
#[derive(Default)]
pub(crate) struct AdapterCallState {
    /// Whether the call in progress was left `Pending`: the next `execute`
    /// continues it.
    pending: bool,
    /// Whether a shot's state may have changed below during the call: a
    /// refusal is then a failure.
    shot_state_may_have_changed: bool,
    /// The protocol's checks of the calls entering the adapter.
    checks: CallChecks,
}

/// An adapter and the executor below it, as one executor, every field
/// borrowed from the composition holding them.
pub(crate) struct AdapterExecutorCompositionMut<'a, A: Adapter, C: ?Sized> {
    /// The adapter whose `adapt` each call goes through.
    adapter: &'a mut A,
    /// The executor below the adapter.
    below: &'a mut C,
    /// What the adapter accepts on `below`, which checked calls are checked
    /// against.
    accepted: &'a A::Above,
    /// The adapter's name, which its errors carry.
    adapter_name: &'a str,
    /// Its name as an executor, built when first asked.
    name: &'a OnceLock<String>,
    /// The call in progress, kept by the composition across calls.
    state: &'a mut AdapterCallState,
}

impl<'a, A: Adapter, C: Executor<Set = A::Below> + ?Sized> AdapterExecutorCompositionMut<'a, A, C> {
    /// `adapter` on `below`, with what the composition keeps for them.
    #[inline]
    pub(crate) fn new(
        adapter: &'a mut A,
        below: &'a mut C,
        accepted: &'a A::Above,
        adapter_name: &'a str,
        name: &'a OnceLock<String>,
        state: &'a mut AdapterCallState,
    ) -> Self {
        Self {
            adapter,
            below,
            accepted,
            adapter_name,
            name,
            state,
        }
    }

    /// Forgets the call in progress, then finishes the adapter. A `finish`
    /// the adapter calls below is ignored: the composition finishes those parts
    /// after.
    pub(crate) fn finish_adapter(&mut self) {
        *self.state = AdapterCallState::default();
        let mut shot_state_may_have_changed = false;
        self.adapter
            .finish(&mut ShotStateChangeTrackingExecutor::new(
                &mut *self.below,
                &mut shot_state_may_have_changed,
            ));
    }
}

/// `error` as it leaves the adapter named `name`: a failure if a shot's
/// state may have changed below, and named for the adapter unless it names
/// a part already.
#[cold]
#[inline(never)]
pub(crate) fn leaving(
    error: ProtocolError,
    shot_state_may_have_changed: bool,
    name: &str,
) -> ProtocolError {
    let error = if shot_state_may_have_changed {
        error.once_shot_state_may_have_changed()
    } else {
        error
    };
    error.named(name)
}

impl<A: Adapter, C: Executor<Set = A::Below> + ?Sized> Executor
    for AdapterExecutorCompositionMut<'_, A, C>
{
    type Set = A::Above;

    fn accepted_set(&self) -> &A::Above {
        self.accepted
    }

    /// Runs `call` through the adapter's `adapt`, with the checks around it
    /// when they cover the call; an error leaves as [`leaving`] says.
    #[inline]
    fn execute(
        &mut self,
        cx: &mut Context<'_>,
        call: &[Batch<'_, A::Above>],
        seed: Seed,
        replies: &mut Replies<A::Above>,
    ) -> Poll<Result<(), ProtocolError>> {
        let checked = self.state.checks.cover(call);
        if checked && let Err(error) = self.state.checks.before(self.accepted, call, replies) {
            return Poll::Ready(Err(leaving(error, false, self.adapter_name)));
        }
        if !self.state.pending {
            self.state.shot_state_may_have_changed = false;
        }
        let mut poll = self.adapter.adapt(
            cx,
            call,
            seed,
            replies,
            &mut ShotStateChangeTrackingExecutor::new(
                &mut *self.below,
                &mut self.state.shot_state_may_have_changed,
            ),
        );
        self.state.pending = poll.is_pending();
        if checked {
            poll = self.state.checks.after(call, replies, poll);
        }
        match poll {
            Poll::Ready(Err(error)) => Poll::Ready(Err(leaving(
                error,
                self.state.shot_state_may_have_changed,
                self.adapter_name,
            ))),
            poll => poll,
        }
    }

    /// The adapter's name, then those of the executor composition below:
    /// `"Adapter >> Simulator"`.
    fn name(&self) -> &str {
        self.name
            .get_or_init(|| pair_name(self.adapter_name, self.below.name()))
    }

    /// The features below, and the limit the adapter offers on what is
    /// below ([`Adapter::offered_limits`]).
    fn capabilities(&self) -> Capabilities {
        let below = self.below.capabilities();
        Capabilities {
            limits: self.adapter.offered_limits(below.limits),
            ..below
        }
    }

    fn end_shots(&mut self, shots: &[ShotId]) {
        let mut shot_state_may_have_changed = false;
        self.adapter.end_shots(
            shots,
            &mut ShotStateChangeTrackingExecutor::new(
                &mut *self.below,
                &mut shot_state_may_have_changed,
            ),
        );
    }

    /// Ignores the call: the composition finishes the adapter, then the
    /// executor below.
    fn finish(&mut self) {}
}

#[cfg(test)]
mod tests;
