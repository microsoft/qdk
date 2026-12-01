//! The run-ending executor: the executor a driver calls during one run,
//! which ends the run cleanly, whatever the driver did.
//!
//! It exists because a driver writes only its loop: it may return early,
//! fail, leave a call pending, or end no shot. This type:
//! - ends every shot the run reached and the driver left, so that no
//!   shot's state outlives its run ([`LiveShots`]);
//! - keeps the failure that ended the run, which every later call gets
//!   without reaching below ([`RunFailure`]);
//! - finishes the executor below, which forgets any call left pending.
//!
//! Without it, every driver would have to end its shots and finish its
//! executor on every path out, and one that forgot would leave its shots'
//! state behind in the executor after the run.
//!
//! How Rust shapes it:
//! - **The run ends in `Drop`.** A run is a future, and its caller may drop
//!   it at any `await`, mid-call (a timeout, a cancelled task). No code
//!   after that `await` then runs, but every value the future holds is
//!   dropped. So the end of a run is this type's `Drop`, which runs on a
//!   return, an error, a panic and a cancellation alike, as a
//!   `MutexGuard` unlocks its mutex on every path (the RAII idiom).
//! - **`finish` as a function pointer.** It ends both a runner's run and a
//!   driver composition's drive, which finish differently: a run finishes
//!   its whole executor composition, a drive only its adapter. A
//!   `fn(&mut B)` field, chosen when it is made, picks which, without a
//!   second type.

mod live_shots;
mod run_failure;

use std::task::{Context, Poll};

use crate::{Batch, Capabilities, Executor, ProtocolError, Replies, Seed, ShotId};

use live_shots::LiveShots;
use run_failure::RunFailure;

/// The executor below a driver, as one run holds it: one call at a time, on
/// the driver's thread. It tracks the shots the run's calls reached, and
/// keeps the failure that ended the run, which every later call gets
/// without reaching below. Dropping it ends the run: it ends the live
/// shots, then finishes the executor below, which forgets any call left
/// pending.
///
/// The executor below is a runner's executor composition, or, for a driver
/// composition driven on an executor, its adapter on that executor
/// ([`AdapterExecutorCompositionMut`](super::AdapterExecutorCompositionMut)).
/// Such a `drive` ends as a run does: the executor learns of the end only
/// through the adapter, which may still owe it shots.
pub(crate) struct RunEndingExecutor<B: Executor> {
    /// The executor below the driver.
    below: B,
    /// The shots the run's calls reached and the driver has not ended,
    /// ended when the run ends.
    live: LiveShots,
    /// The failure that ended the run, given to every later call.
    failure: RunFailure,
    /// Finishes `below` when the run ends, after its live shots: a
    /// composition's `finish`, or, for a driver composition's `drive`, its
    /// adapter's `finish_adapter` (the executor below is finished by the
    /// composition holding it).
    finish: fn(&mut B),
}

impl<B: Executor> RunEndingExecutor<B> {
    /// A run on `below`, whose joins were checked when composed, finished
    /// by `finish` when the run ends. A part acquires what the run needs at
    /// its first call.
    pub(crate) fn new(below: B, finish: fn(&mut B)) -> Self {
        Self {
            below,
            live: LiveShots::default(),
            failure: RunFailure::default(),
            finish,
        }
    }
}

impl<B: Executor> Executor for RunEndingExecutor<B> {
    type Set = B::Set;

    fn accepted_set(&self) -> &B::Set {
        self.below.accepted_set()
    }

    #[inline]
    fn execute(
        &mut self,
        cx: &mut Context<'_>,
        call: &[Batch<'_, B::Set>],
        seed: Seed,
        replies: &mut Replies<B::Set>,
    ) -> Poll<Result<(), ProtocolError>> {
        let (below, live) = (&mut self.below, &mut self.live);
        self.failure
            .during(|| live.during(call, || below.execute(cx, call, seed, replies)))
    }

    /// The names of the executor composition's parts, top to bottom
    /// (`"Profiler >> Simulator"`). A driver may compose another driver on
    /// these parts during its run; an unmet requirement of that driver then
    /// names the executor by this name, so it says which parts it means.
    fn name(&self) -> &str {
        self.below.name()
    }

    fn capabilities(&self) -> Capabilities {
        self.below.capabilities()
    }

    fn end_shots(&mut self, shots: &[ShotId]) {
        self.live.end(shots, &mut self.below);
    }

    /// Ignores the call: the run finishes the executor below when it ends.
    fn finish(&mut self) {}
}

impl<B: Executor> Drop for RunEndingExecutor<B> {
    fn drop(&mut self) {
        self.live.end_remaining(&mut self.below);
        (self.finish)(&mut self.below);
    }
}

#[cfg(test)]
mod tests;
