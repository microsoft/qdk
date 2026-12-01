//! An adapter on an executor composition, as one executor: the case of an
//! executor composition with an adapter on top
//! ([`ExecutorLast`](super::ExecutorLast) is the other).
//!
//! It exists so that an adapter composed on an executor can be used
//! wherever an executor can: under a driver, or under another adapter. It
//! is the protocol's rule that an adapter on an executor is an executor.
//! [`AdapterExt::on`](crate::AdapterExt::on) returns it, and users see
//! only an `impl Executor`. `on` checks every join when it makes it;
//! making it records which part keeps the limit below.
//!
//! How Rust shapes it:
//! - **The recursive case.** It is generic over the executor composition
//!   below, which may be another of these, down to an
//!   [`ExecutorLast`](super::ExecutorLast). So `a.on(b.on(e)?)?` is one
//!   type, nested as a list's type is, and the compiler can inline each
//!   call through every adapter. `a.through(b).on(e)?` builds the same
//!   type: an adapter composition put on an executor places each of its
//!   adapters on its own join. The two differ only in when joins are
//!   checked. Nested `on`s check `b` on `e`, then every join again.
//!   `through` checks nothing, so its `on` checks each join once. Use
//!   `through` to group adapters before the executor is known.
//! - **It owns its parts, and lends them for each call.** The work of a
//!   call through an adapter is written once, in
//!   [`AdapterExecutorCompositionMut`], for three compositions. This one
//!   owns its adapter and the executor below. The other two own their
//!   adapter but receive the executor below only as a `&mut`, for one call
//!   or one drive, so they cannot hold both in one owned value without
//!   moving the adapter in and out on each call. So the shared code takes
//!   every part borrowed, and each owner lends its fields for the call.
//!   The borrow is a few references, built and inlined away on each call.
//! - **A name built once, on demand.** `name` takes `&self` and returns a
//!   `&str`, so the composite name is kept in a cell that `&self` can fill
//!   once, the first time it is asked. A [`OnceLock`], the thread-safe
//!   cell, keeps the composition `Sync` when its parts are.

use std::sync::OnceLock;
use std::task::{Context, Poll};

use super::{
    AdapterCallState, AdapterExecutorCompositionMut, ExecutorComposition, PartVisitor,
    composite_name,
};
use crate::composition::Token;
use crate::{Adapter, Batch, Capabilities, Executor, ProtocolError, Replies, Seed, ShotId};

/// An adapter on an executor composition, checked to fit when composed.
pub(crate) struct AdapterExecutorComposition<A: Adapter, C> {
    /// The adapter on top.
    adapter: A,
    /// The executor composition below it.
    below: C,
    /// What the adapter accepts on `below`, which checked calls are checked
    /// against.
    accepted_set: A::Above,
    /// The adapter's name, which its errors carry.
    adapter_name: String,
    /// Its name as an executor, its parts' names top to bottom, built when
    /// first asked.
    composite_name: OnceLock<String>,
    /// The call in progress through the adapter.
    state: AdapterCallState,
}

impl<A: Adapter, C: ExecutorComposition<A::Below>> AdapterExecutorComposition<A, C> {
    /// `adapter` on `below`, its joins left to the composition checks. An
    /// adapter that offers a limit of its own above
    /// ([`Adapter::offered_limits`]) keeps the calls below within theirs,
    /// so it is recorded as such ([`ExecutorComposition::set_limit_kept_by`]).
    pub(crate) fn new(adapter: A, mut below: C) -> Self {
        if !keeps_limits(&adapter, &below) {
            below.set_limit_kept_by(adapter.name());
        }
        Self {
            accepted_set: adapter.accepted_set(below.accepted_set()),
            adapter_name: adapter.name().to_owned(),
            composite_name: OnceLock::new(),
            adapter,
            below,
            state: AdapterCallState::default(),
        }
    }

    /// Its parts, borrowed for one call.
    #[inline]
    fn borrowed(&mut self) -> AdapterExecutorCompositionMut<'_, A, C> {
        AdapterExecutorCompositionMut::new(
            &mut self.adapter,
            &mut self.below,
            &self.accepted_set,
            &self.adapter_name,
            &self.composite_name,
            &mut self.state,
        )
    }
}

impl<A: Adapter, C: ExecutorComposition<A::Below>> ExecutorComposition<A::Above>
    for AdapterExecutorComposition<A, C>
{
    fn top_name(&self) -> &str {
        &self.adapter_name
    }

    fn executor_name(&self) -> &str {
        self.below.executor_name()
    }

    fn visit_parts(&self, visitor: &mut impl PartVisitor) {
        visitor.adapter(
            &self.adapter,
            &self.adapter_name,
            &self.accepted_set,
            &self.below,
        );
        self.below.visit_parts(visitor);
    }

    /// Passes `part` below when the adapter keeps the limit below; an
    /// adapter that offers its own was recorded when composed.
    fn set_limit_kept_by(&mut self, part: &str) {
        if keeps_limits(&self.adapter, &self.below) {
            self.below.set_limit_kept_by(part);
        }
    }
}

/// Whether `adapter` offers above the limit on a call's shots `below`
/// offers it, so that the part above it keeps the limit below.
fn keeps_limits<A: Adapter>(adapter: &A, below: &impl Executor<Set = A::Below>) -> bool {
    let limits = below.capabilities().limits;
    adapter.offered_limits(limits) == limits
}

impl<A: Adapter, C: ExecutorComposition<A::Below>> Executor for AdapterExecutorComposition<A, C> {
    type Set = A::Above;

    /// Its parts' names, top to bottom: `"Relay >> SimulatorExecutor"`.
    fn name(&self) -> &str {
        self.composite_name.get_or_init(|| composite_name(self))
    }

    fn accepted_set(&self) -> &Self::Set {
        &self.accepted_set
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

    #[inline]
    fn execute(
        &mut self,
        cx: &mut Context<'_>,
        call: &[Batch<'_, Self::Set>],
        seed: Seed,
        replies: &mut Replies<Self::Set>,
    ) -> Poll<Result<(), ProtocolError>> {
        self.borrowed().execute(cx, call, seed, replies)
    }

    fn end_shots(&mut self, shots: &[ShotId]) {
        self.borrowed().end_shots(shots);
    }

    /// Finishes the adapter, which may still end below the shots it owes,
    /// then the executor composition below, which forgets any call left
    /// pending there.
    fn finish(&mut self) {
        self.borrowed().finish_adapter();
        self.below.finish();
    }

    fn into_executor_composition(self, _: Token) -> impl ExecutorComposition<Self::Set> {
        self
    }
}

#[cfg(test)]
mod tests;
