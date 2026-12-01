//! A device that one run at a time may hold: taken at a run's first call,
//! freed at its finish.
//!
//! It stands for a device a run must hold exclusively, as a QPU is held
//! for a job. Tests use it where a run must free what it took, and take
//! nothing it does not run:
//! - a run releases the device however it ends: with its call still
//!   pending, or with an adapter above failing or panicking;
//! - an adapter on an executor passes the end of a run down to it;
//! - a run dropped before it is polled calls no part;
//! - a busy device's refusal reaches the caller, to retry later.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::task::{Context, Poll};
use std::thread::{self, ThreadId};

use crate::{Batch, Capabilities, Executor, ProtocolError, Replies, Retry, Seed, ShotId};

use super::{FakeGateSet, FakeSimulatorExecutor};

/// A device one run at a time may take: taken at a run's first call, freed at
/// its finish, refusing a call that finds it taken by another run. It checks
/// that every call comes on the thread that took it. Its readouts are a
/// simulator's.
pub struct FakeExclusiveDeviceExecutor {
    /// What computes its readouts; a test may change its capabilities.
    pub simulator: FakeSimulatorExecutor,
    /// Whether a run holds the device, shared by every handle on it.
    taken: Arc<AtomicBool>,
    /// The thread of the run that holds it, `None` while free.
    acquired_on: Option<ThreadId>,
}

impl FakeExclusiveDeviceExecutor {
    /// A handle on the device whose flag is `taken`, on two qubits.
    pub fn new(taken: &Arc<AtomicBool>) -> Self {
        Self {
            simulator: FakeSimulatorExecutor::new(FakeGateSet::all(2)),
            taken: Arc::clone(taken),
            acquired_on: None,
        }
    }
}

impl Executor for FakeExclusiveDeviceExecutor {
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
        if self.acquired_on.is_none() {
            if self.taken.swap(true, Ordering::Acquire) {
                return Poll::Ready(Err(ProtocolError::refused(
                    Retry::Later,
                    "the device is busy",
                )));
            }
            self.acquired_on = Some(thread::current().id());
        }
        assert_eq!(self.acquired_on, Some(thread::current().id()));
        self.simulator.execute(cx, call, seed, replies)
    }

    fn end_shots(&mut self, shots: &[ShotId]) {
        self.simulator.end_shots(shots);
    }

    /// Frees the device if this run took it.
    fn finish(&mut self) {
        if let Some(thread) = self.acquired_on.take() {
            assert_eq!(thread, thread::current().id());
            self.taken.store(false, Ordering::Release);
        }
    }
}
