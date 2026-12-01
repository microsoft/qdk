//! An adapter for any set that passes every call through unchanged, as a
//! profiler or a debugger does.
//!
//! Since it changes nothing, what a test observes through it is the
//! protocol's own doing. The compositions' and the contract's tests use it
//! to add a part where a rule depends on one:
//! - a join to check, on each side of it;
//! - a part that requires features, or offers limits, of its own;
//! - a part named in an error, or in a composition's name.

use std::marker::PhantomData;

use std::task::{Context, Poll};

use crate::{
    Adapter, Batch, CallLimits, Executor, Features, InstructionSet, ProtocolError, Replies, Seed,
};

/// An adapter written for any set, which passes every call through
/// unchanged, as a profiler or a debugger does, with the features it
/// requires and the limits it offers.
pub struct FakeForwardingAdapter<S> {
    /// Its name, which a refusal of it names.
    name: &'static str,
    /// The features it requires of the executor.
    features: Features,
    /// The limits it offers above; `None` to offer the limits below.
    offered_limits: Option<CallLimits>,
    /// The set it passes through.
    set: PhantomData<fn() -> S>,
}

impl<S> FakeForwardingAdapter<S> {
    /// Requires no feature, as a profiler.
    pub fn new(name: &'static str) -> Self {
        Self {
            name,
            features: Features::default(),
            offered_limits: None,
            set: PhantomData,
        }
    }

    /// The same adapter, requiring `features` of the executor.
    pub fn requiring(self, features: Features) -> Self {
        Self { features, ..self }
    }

    /// The same adapter, offering `limits` above whatever the limits below,
    /// as an adapter that sends each call in several calls below would, or
    /// one that keeps a limit of its own; this one still forwards each call
    /// whole.
    pub fn offering(self, limits: CallLimits) -> Self {
        Self {
            offered_limits: Some(limits),
            ..self
        }
    }
}

impl<S: InstructionSet> Adapter for FakeForwardingAdapter<S> {
    type Above = S;
    type Below = S;

    fn name(&self) -> &str {
        self.name
    }

    fn accepted_set(&self, below: &S) -> S {
        below.clone()
    }

    fn sent_set(&self, received: &S) -> S {
        received.clone()
    }

    fn required_features(&self) -> Features {
        self.features
    }

    fn offered_limits(&self, below: CallLimits) -> CallLimits {
        self.offered_limits.unwrap_or(below)
    }

    fn adapt(
        &mut self,
        cx: &mut Context<'_>,
        call: &[Batch<'_, S>],
        seed: Seed,
        replies: &mut Replies<S>,
        below: &mut impl Executor<Set = S>,
    ) -> Poll<Result<(), ProtocolError>> {
        below.execute(cx, call, seed, replies)
    }
}
