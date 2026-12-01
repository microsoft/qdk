//! A per-shot state simulator for the tests: each shot replays from its
//! seed, and what it ran is readable after the run.
//!
//! It stands for a simulator, the executor most runs end on. Most tests
//! run their calls on it, or on a device built over it:
//! - records compared across compositions, groupings and jobs, since a
//!   shot replays from its seed;
//! - which calls reached the executor, read after the run, as a test of a
//!   limit or a refusal needs.
//!
//! Also here: [`FakeExecutedCall`], the size of one call it ran.

use std::collections::BTreeMap;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::task::{Context, Poll};

use crate::{Batch, Capabilities, Executor, Features, ProtocolError, Replies, Seed, ShotId};

use super::{FakeGate, FakeGateSet, FakeShotState};

/// A per-shot state simulator: each shot's randomness comes from its seed.
pub struct FakeSimulatorExecutor {
    /// The gates it runs.
    pub set: FakeGateSet,
    /// Its capabilities; a test changes them to state a limit on shots per
    /// call, or other features.
    pub capabilities: Capabilities,
    /// Each live shot's state.
    states: BTreeMap<ShotId, FakeShotState>,
    /// How many shot states it holds, readable after the run has taken it.
    held: Arc<AtomicUsize>,
    /// The shape of each call it ran, readable after the run has taken it.
    calls: Arc<Mutex<Vec<FakeExecutedCall>>>,
}

/// The size of one call an executor ran, as a test reads which calls
/// reached it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FakeExecutedCall {
    /// The shots of all its batches.
    pub shots: usize,
    /// The instructions of all its batches.
    pub instructions: usize,
}

impl FakeSimulatorExecutor {
    /// A simulator of `set`, with replay and mid-shot readouts and no limits.
    pub fn new(set: FakeGateSet) -> Self {
        Self {
            set,
            capabilities: Capabilities {
                features: Features {
                    replay: true,
                    mid_shot_readouts: true,
                },
                ..Capabilities::default()
            },
            states: BTreeMap::new(),
            held: Arc::default(),
            calls: Arc::default(),
        }
    }

    /// How many shot states it holds, readable after a run took it.
    pub fn held_states(&self) -> Arc<AtomicUsize> {
        Arc::clone(&self.held)
    }

    /// The shape of each call it ran, readable after a run took it.
    pub fn calls(&self) -> Arc<Mutex<Vec<FakeExecutedCall>>> {
        Arc::clone(&self.calls)
    }

    /// Publishes how many shot states it holds.
    fn count_held(&self) {
        self.held.store(self.states.len(), Ordering::Relaxed);
    }

    /// The same simulator, with `capabilities`.
    pub fn with_capabilities(self, capabilities: Capabilities) -> Self {
        Self {
            capabilities,
            ..self
        }
    }

    /// Runs `instructions` on `shot`, its state drawn from `seed` when
    /// new, appending its readouts.
    pub fn run_shot(
        &mut self,
        shot: ShotId,
        instructions: &[FakeGate],
        seed: Seed,
        readouts: &mut Vec<bool>,
    ) {
        let state = self
            .states
            .entry(shot)
            .or_insert_with(|| FakeShotState::new(seed.shot(shot)));
        readouts.extend(instructions.iter().filter_map(|&gate| state.apply(gate)));
    }
}

impl FakeSimulatorExecutor {
    /// Records the shape of `call`.
    fn log_shape(&self, call: &[Batch<'_, FakeGateSet>]) {
        let shape = FakeExecutedCall {
            shots: call.iter().map(|batch| batch.shots.len()).sum(),
            instructions: call.iter().map(|batch| batch.instructions.len()).sum(),
        };
        self.calls
            .lock()
            .expect("no test panicked holding the log")
            .push(shape);
    }
}

impl Executor for FakeSimulatorExecutor {
    type Set = FakeGateSet;

    fn accepted_set(&self) -> &FakeGateSet {
        &self.set
    }

    fn capabilities(&self) -> Capabilities {
        self.capabilities
    }

    fn execute(
        &mut self,
        _: &mut Context<'_>,
        call: &[Batch<'_, FakeGateSet>],
        seed: Seed,
        replies: &mut Replies<FakeGateSet>,
    ) -> Poll<Result<(), ProtocolError>> {
        self.log_shape(call);
        for batch in call {
            for &shot in batch.shots {
                self.run_shot(shot, batch.instructions, seed, &mut replies.readouts);
            }
        }
        self.count_held();
        Poll::Ready(Ok(()))
    }

    fn end_shots(&mut self, shots: &[ShotId]) {
        for shot in shots {
            self.states.remove(shot);
        }
        self.count_held();
    }
}
