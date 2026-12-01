//! A device that holds its replies until the test releases it, and fails
//! while the test breaks it.
//!
//! It stands for a device whose queue is long, or that fails. Its every
//! method answers with a value no default gives. Two tests need it:
//! - the runner's: a runner reused after a run left behind (dropped while
//!   its call waits, or failed) records what a fresh one records;
//! - the executor's: a boxed or borrowed executor reaches every method of
//!   the one it holds, never a default.

use std::num::NonZeroUsize;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::task::{Context, Poll};

use super::telling_executor::{FakeTold, ending};
use super::{FakeGateSet, FakeSimulatorExecutor, REPLAY};
use crate::{Batch, CallLimits, Capabilities, Executor, ProtocolError, Replies, Seed, ShotId};

/// A two-qubit device that replies to no call until it is released, as one
/// whose queue is long, and fails every call while it is broken. It writes down
/// the calls it receives (`"execute 2 shots"`, `"end 0 1"`, `"finish"`), and
/// answers each method with a value no default gives, so that an executor
/// holding it and falling back to a default shows. Unlike a real device, it
/// keeps no waker while it holds a call: a test awaiting a held call polls it
/// again itself after releasing the device.
pub struct FakeHoldingDeviceExecutor {
    /// What computes the replies it holds.
    simulator: FakeSimulatorExecutor,
    /// Whether it replies now; set by the test, and at first.
    pub released: Arc<AtomicBool>,
    /// Whether it fails every call; set by the test.
    pub broken: Arc<AtomicBool>,
    /// The reply of the call it holds, `None` while it holds none.
    held: Option<Replies<FakeGateSet>>,
    /// Where it writes down the calls it receives.
    told: FakeTold,
}

impl FakeHoldingDeviceExecutor {
    /// The name it gives, unlike its type's name, the default.
    pub const NAME: &str = "Holding device";

    /// Its capabilities: replay and a limit of 8 shots a call, where the
    /// default has neither.
    pub const CAPABILITIES: Capabilities = Capabilities {
        features: REPLAY,
        limits: CallLimits {
            max_shots_per_call: NonZeroUsize::new(8),
        },
    };

    /// A released device, writing down the calls it receives in `told`.
    pub fn new(told: &FakeTold) -> Self {
        Self {
            simulator: FakeSimulatorExecutor::new(FakeGateSet::all(2))
                .with_capabilities(Self::CAPABILITIES),
            released: Arc::new(AtomicBool::new(true)),
            broken: Arc::new(AtomicBool::new(false)),
            held: None,
            told: Arc::clone(told),
        }
    }

    /// The same device, holding its replies until it is released.
    pub fn holding(self) -> Self {
        self.released.store(false, Ordering::Relaxed);
        self
    }

    /// Writes `what` down.
    fn tell(&self, what: String) {
        self.told
            .lock()
            .expect("no test thread panicked")
            .push(what);
    }
}

impl Executor for FakeHoldingDeviceExecutor {
    type Set = FakeGateSet;

    fn accepted_set(&self) -> &FakeGateSet {
        self.simulator.accepted_set()
    }

    /// Fails at once while broken. Otherwise it computes a new call's reply
    /// and holds it until released: a call called again while held is the
    /// held one.
    fn execute(
        &mut self,
        cx: &mut Context<'_>,
        call: &[Batch<'_, FakeGateSet>],
        seed: Seed,
        replies: &mut Replies<FakeGateSet>,
    ) -> Poll<Result<(), ProtocolError>> {
        if self.broken.load(Ordering::Relaxed) {
            return Poll::Ready(Err(ProtocolError::failed("the device is broken")));
        }
        if self.held.is_none() {
            let shots: usize = call.iter().map(|batch| batch.shots.len()).sum();
            self.tell(format!("execute {shots} shots"));
            let mut computed = Replies::default();
            if let Poll::Ready(Err(error)) = self.simulator.execute(cx, call, seed, &mut computed) {
                return Poll::Ready(Err(error));
            }
            self.held = Some(computed);
        }
        if !self.released.load(Ordering::Relaxed) {
            return Poll::Pending;
        }
        let held = self.held.take().expect("the call is held");
        replies.extend(held.reply());
        Poll::Ready(Ok(()))
    }

    fn name(&self) -> &str {
        Self::NAME
    }

    fn capabilities(&self) -> Capabilities {
        Self::CAPABILITIES
    }

    fn end_shots(&mut self, shots: &[ShotId]) {
        self.tell(ending(shots));
        self.simulator.end_shots(shots);
    }

    /// Forgets the call still held: its reply belongs to the run that
    /// ended.
    fn finish(&mut self) {
        self.tell("finish".to_owned());
        self.held = None;
    }
}
