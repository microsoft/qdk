//! An adapter that writes down what it is told at a run's end, and may
//! fail its calls.
//!
//! It stands for an adapter that keeps state per shot (a decoder's), and
//! must be told which shots end. The associativity test scenarios and the
//! adapter-on-an-executor tests use it, with [`FakeTellingExecutor`]:
//! - a run ends its shots through each adapter, then finishes each;
//! - an adapter's own failure names it, and a later call gets the failure
//!   and reaches nothing.
//!
//! It shares the written lines' format with the telling executor's file.
//!
//! [`FakeTellingExecutor`]: super::FakeTellingExecutor

use std::sync::Arc;
use std::task::{Context, Poll, ready};

use crate::{Adapter, Batch, Executor, ProtocolError, Replies, Seed, ShotId};

use super::FakeGateSet;
use super::telling_executor::{FakeTold, ending, tell};

/// An adapter that passes every call through and writes down, under its
/// name, the shots it is told to end and its finish. A failing one fails
/// each call after the call below ran, giving an error that names no
/// part, as an adapter's own error does.
pub struct FakeTellingAdapter {
    /// Its name, which its lines and errors carry.
    name: &'static str,
    /// Where it writes down what it was told.
    told: FakeTold,
    /// Whether it fails each call after the call below ran.
    fails: bool,
}

impl FakeTellingAdapter {
    /// An adapter named `name`, writing down what it is told in `told`.
    pub fn new(name: &'static str, told: &FakeTold) -> Self {
        Self {
            name,
            told: Arc::clone(told),
            fails: false,
        }
    }

    /// The same adapter, failing each call after the call below ran.
    pub fn failing(self) -> Self {
        Self {
            fails: true,
            ..self
        }
    }
}

impl Adapter for FakeTellingAdapter {
    type Above = FakeGateSet;
    type Below = FakeGateSet;

    fn name(&self) -> &str {
        self.name
    }

    fn accepted_set(&self, below: &FakeGateSet) -> FakeGateSet {
        below.clone()
    }

    fn sent_set(&self, received: &FakeGateSet) -> FakeGateSet {
        received.clone()
    }

    fn adapt(
        &mut self,
        cx: &mut Context<'_>,
        call: &[Batch<'_, FakeGateSet>],
        seed: Seed,
        replies: &mut Replies<FakeGateSet>,
        below: &mut impl Executor<Set = FakeGateSet>,
    ) -> Poll<Result<(), ProtocolError>> {
        let result = ready!(below.execute(cx, call, seed, replies));
        if self.fails && result.is_ok() {
            return Poll::Ready(Err(ProtocolError::failed(
                "the adapter fails after its call below ran",
            )));
        }
        Poll::Ready(result)
    }

    fn end_shots(&mut self, shots: &[ShotId], below: &mut impl Executor<Set = FakeGateSet>) {
        tell(&self.told, self.name, &ending(shots));
        below.end_shots(shots);
    }

    fn finish(&mut self, _: &mut impl Executor<Set = FakeGateSet>) {
        tell(&self.told, self.name, "finish");
    }
}
