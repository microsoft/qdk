//! A device that records the shots it is told to end.
//!
//! The tests of a run's ends run their shots on it, because which shots a
//! run tells its executor to end, and in how many calls, is what they
//! check:
//! - a run ends the listed shots it holds, in one call, and no other id;
//! - a run ends, at its end, the shots its calls reached, however it ends.
//!
//! Also here: [`FakeEnded`], the ends recorded, readable after a run took
//! the device.

use std::sync::{Arc, Mutex};
use std::task::{Context, Poll};

use crate::fakes::{FakeGateSet, FakeSimulatorExecutor};
use crate::{Batch, Capabilities, Executor, ProtocolError, Replies, Seed, ShotId};

/// The simulator, recording the ids each `end_shots` names.
pub struct FakeEndRecordingExecutor {
    /// What runs its calls and frees the ended shots' state.
    simulator: FakeSimulatorExecutor,
    /// Where it records the ends it is told.
    ended: FakeEnded,
}

impl FakeEndRecordingExecutor {
    /// `simulator`, recording in `ended` the ends it is told.
    pub fn new(simulator: FakeSimulatorExecutor, ended: &FakeEnded) -> Self {
        Self {
            simulator,
            ended: ended.clone(),
        }
    }
}

/// The ids each `end_shots` of a [`FakeEndRecordingExecutor`] named, one
/// list per `end_shots`, in order.
#[derive(Clone, Default)]
pub struct FakeEnded(Arc<Mutex<Vec<Vec<u32>>>>);

impl FakeEnded {
    /// The ids of each `end_shots` so far, forgotten here.
    pub fn take(&self) -> Vec<Vec<u32>> {
        std::mem::take(&mut *self.0.lock().expect("no test thread panicked"))
    }
}

impl Executor for FakeEndRecordingExecutor {
    type Set = FakeGateSet;

    fn accepted_set(&self) -> &FakeGateSet {
        self.simulator.accepted_set()
    }

    fn capabilities(&self) -> Capabilities {
        self.simulator.capabilities()
    }

    fn execute(
        &mut self,
        cx: &mut Context<'_>,
        call: &[Batch<'_, FakeGateSet>],
        seed: Seed,
        replies: &mut Replies<FakeGateSet>,
    ) -> Poll<Result<(), ProtocolError>> {
        self.simulator.execute(cx, call, seed, replies)
    }

    fn end_shots(&mut self, shots: &[ShotId]) {
        self.ended
            .0
            .lock()
            .expect("no test thread panicked")
            .push(shots.iter().map(|shot| shot.0).collect());
        self.simulator.end_shots(shots);
    }
}
