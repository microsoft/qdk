//! A device that marks shots: it reports, as each shot's status, the
//! marks it was sent among those the device reports.
//!
//! The executor last's tests run their calls on it, because a reply's
//! statuses are what they check:
//! - a checked call's reply holds one status per shot, and the executor
//!   last fails a call whose reply holds another count
//!   ([`FakeStatusCount`] gives one fewer or one more);
//! - a reply streamed before a call is ready keeps the statuses it held.
//!
//! Also here: [`FakeStatusCount`], how many statuses it gives per call.

use std::task::{Context, Poll};

use crate::fakes::{FakeMark, FakeMarkSet, FakeMarkStatus};
use crate::{Batch, Capabilities, Executor, ProtocolError, Replies, Seed};

/// Reports, for each shot of a batch, the marks it reports among those
/// sent; or, when miscounting, one status fewer or more per call.
pub struct FakeMarkerExecutor {
    /// The set it accepts, with the marks it reports.
    pub set: FakeMarkSet,
    /// Its capabilities; its shots per call bound the calls it accepts.
    pub capabilities: Capabilities,
    /// How many statuses it gives per call.
    pub status_count: FakeStatusCount,
}

/// How many statuses a [`FakeMarkerExecutor`] gives for a call.
#[derive(Clone, Copy, Debug)]
pub enum FakeStatusCount {
    /// One per shot, as the protocol asks.
    Exact,
    /// One fewer: it drops the last shot's status.
    OneShort,
    /// One more: it repeats the last shot's status, or reports no mark
    /// for a call with no shot.
    OneExtra,
}

impl FakeMarkerExecutor {
    /// A marker that reports the marks `reported` holds, with no limits.
    pub fn new(reported: u8) -> Self {
        Self {
            set: FakeMarkSet { marks: reported },
            capabilities: Capabilities::default(),
            status_count: FakeStatusCount::Exact,
        }
    }
}

impl Executor for FakeMarkerExecutor {
    type Set = FakeMarkSet;

    fn accepted_set(&self) -> &FakeMarkSet {
        &self.set
    }

    fn capabilities(&self) -> Capabilities {
        self.capabilities
    }

    fn execute(
        &mut self,
        _: &mut Context<'_>,
        call: &[Batch<'_, FakeMarkSet>],
        _: Seed,
        replies: &mut Replies<FakeMarkSet>,
    ) -> Poll<Result<(), ProtocolError>> {
        for batch in call {
            for _ in batch.shots {
                let sent = batch
                    .instructions
                    .iter()
                    .fold(0, |marks, FakeMark(bit)| marks | 1 << bit);
                replies.statuses.push(FakeMarkStatus(sent & self.set.marks));
            }
        }
        match self.status_count {
            FakeStatusCount::Exact => {}
            FakeStatusCount::OneShort => {
                replies.statuses.pop();
            }
            FakeStatusCount::OneExtra => {
                let last = replies.statuses.last().copied().unwrap_or_default();
                replies.statuses.push(last);
            }
        }
        Poll::Ready(Ok(()))
    }
}
