//! A device whose replies come later, from a processor on its own thread
//! ([`FakeDeviceProcessor`]), as a device behind a queue replies (a cloud
//! service, a control system's own processor).
//!
//! The compositions' tests run their calls on it where a run must wait for
//! a reply without holding a thread:
//! - many runs share the caller's thread, each with its call in the
//!   device at once;
//! - a run is dropped while its call is in the device, and must end as one
//!   that returns;
//! - a run ends with a call pending between two adapters;
//! - the executor last counts a call's readouts once the reply comes.
//!
//! Also here: [`FakeQueuedDeviceExecutor`], a device on a processor.

use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::mpsc::{self, RecvTimeoutError};
use std::sync::{Arc, Mutex};
use std::task::{Context, Poll, Waker};
use std::thread;
use std::time::{Duration, Instant};

use crate::fakes::{FakeGateSet, FakeSimulatorExecutor};
use crate::{Batch, Capabilities, Executor, ProtocolError, Replies, Seed, ShotId};

/// How long the processor waits for its first calls before replying to
/// the ones it holds, so that a test whose calls never all arrive fails rather
/// than hangs.
const PATIENCE: Duration = Duration::from_secs(10);

/// A device with its own processor, standing on another thread: the run
/// queues its call to it, and it replies later, waking the run that waits.
/// Its readouts are a simulator's.
pub struct FakeQueuedDeviceExecutor {
    /// What computes its readouts, before the processor replies.
    simulator: FakeSimulatorExecutor,
    /// Where it queues each call for the processor to reply to.
    processor: mpsc::Sender<Arc<Completion>>,
    /// The call queued to the processor, with the reply it gives once the
    /// processor has replied to it; `None` while no call is pending.
    queued: Option<(Arc<Completion>, Replies<FakeGateSet>)>,
}

/// Whether the processor has replied to one call, and whom to wake when it
/// does.
#[derive(Default)]
struct Completion {
    /// Whether the processor has replied to the call.
    replied: AtomicBool,
    /// The task to wake once it has, `None` until one waits.
    waiting: Mutex<Option<Waker>>,
}

impl Completion {
    /// Marks the call replied to and wakes the task waiting on it.
    fn reply(&self) {
        self.replied.store(true, Ordering::Release);
        if let Some(waker) = self.waiting.lock().expect("no waker panics").take() {
            waker.wake();
        }
    }
}

/// The processor's thread, shared by any number of devices. It holds the
/// first calls it receives until `first_wave` of them are in it at once,
/// then replies to them all, and every later call as it comes.
pub struct FakeDeviceProcessor {
    /// Where devices queue their calls.
    calls: mpsc::Sender<Arc<Completion>>,
    /// The most calls it held unanswered at once.
    most_held: Arc<AtomicUsize>,
}

impl FakeDeviceProcessor {
    /// Starts the processor's thread, which holds the first `first_wave`
    /// calls before replying to any.
    pub fn start(first_wave: usize) -> Self {
        let (calls, received) = mpsc::channel::<Arc<Completion>>();
        let most_held = Arc::new(AtomicUsize::new(0));
        let recorded = Arc::clone(&most_held);
        thread::spawn(move || {
            let deadline = Instant::now() + PATIENCE;
            let mut held = Vec::new();
            while held.len() < first_wave {
                match received.recv_timeout(deadline.saturating_duration_since(Instant::now())) {
                    Ok(call) => {
                        held.push(call);
                        recorded.fetch_max(held.len(), Ordering::Relaxed);
                    }
                    Err(RecvTimeoutError::Timeout | RecvTimeoutError::Disconnected) => break,
                }
            }
            for call in held {
                call.reply();
            }
            for call in received {
                recorded.fetch_max(1, Ordering::Relaxed);
                call.reply();
            }
        });
        Self { calls, most_held }
    }

    /// The most calls the processor held unanswered at once.
    pub fn most_held(&self) -> usize {
        self.most_held.load(Ordering::Relaxed)
    }

    /// A device on this processor, computing with `simulator`.
    pub fn device(&self, simulator: FakeSimulatorExecutor) -> FakeQueuedDeviceExecutor {
        FakeQueuedDeviceExecutor {
            simulator,
            processor: self.calls.clone(),
            queued: None,
        }
    }
}

impl Executor for FakeQueuedDeviceExecutor {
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
        if self.queued.is_none() {
            let mut computed = Replies::default();
            if let Poll::Ready(Err(error)) = self.simulator.execute(cx, call, seed, &mut computed) {
                return Poll::Ready(Err(error));
            }
            let completion = Arc::new(Completion::default());
            if self.processor.send(Arc::clone(&completion)).is_err() {
                return Poll::Ready(Err(ProtocolError::failed("the device's processor stopped")));
            }
            self.queued = Some((completion, computed));
        }
        let (completion, _) = self.queued.as_ref().expect("the call is queued");
        if !completion.replied.load(Ordering::Acquire) {
            *completion.waiting.lock().expect("no waker panics") = Some(cx.waker().clone());
            // The processor may have replied before the waker was stored.
            if !completion.replied.load(Ordering::Acquire) {
                return Poll::Pending;
            }
        }
        let (_, ready) = self.queued.take().expect("the call is queued");
        replies.extend(ready.reply());
        Poll::Ready(Ok(()))
    }

    fn end_shots(&mut self, shots: &[ShotId]) {
        self.simulator.end_shots(shots);
    }

    /// Forgets the call still queued when the run ends early: its reply
    /// would otherwise reach the next run.
    fn finish(&mut self) {
        self.queued = None;
    }
}
