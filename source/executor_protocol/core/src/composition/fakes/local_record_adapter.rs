//! An adapter that records each call locally instead of running it below,
//! as a recorder or a dry run does.
//!
//! The associativity test scenarios put it under
//! [`FakeScriptedStepsAdapter`], so that the scripted adapter's calls below
//! reach no executor: only the composition holding both adapters sees
//! them. The scenarios check that these calls still count when a later
//! step refuses the call: the refusal is a failure once a call below
//! completed, since a shot's state may have changed, and stays a refusal
//! while none did.
//!
//! [`FakeScriptedStepsAdapter`]: super::FakeScriptedStepsAdapter

use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::task::{Context, Poll};

use crate::fakes::FakeGateSet;
use crate::{Adapter, Batch, Executor, ProtocolError, Replies, Seed};

/// Counts the calls it takes, and replies to them itself, as an adapter that
/// records a call locally instead of running it.
pub struct FakeLocalRecordAdapter(pub Arc<AtomicUsize>);

impl Adapter for FakeLocalRecordAdapter {
    type Above = FakeGateSet;
    type Below = FakeGateSet;

    fn accepted_set(&self, below: &FakeGateSet) -> FakeGateSet {
        below.clone()
    }

    fn sent_set(&self, received: &FakeGateSet) -> FakeGateSet {
        received.clone()
    }

    fn adapt(
        &mut self,
        _: &mut Context<'_>,
        _: &[Batch<'_, FakeGateSet>],
        _: Seed,
        _: &mut Replies<FakeGateSet>,
        _: &mut impl Executor<Set = FakeGateSet>,
    ) -> Poll<Result<(), ProtocolError>> {
        self.0.fetch_add(1, Ordering::Relaxed);
        Poll::Ready(Ok(()))
    }
}
