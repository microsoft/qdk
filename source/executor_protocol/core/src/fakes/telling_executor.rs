//! An executor that writes down what it is told at a run's end.
//!
//! It stands for an executor that keeps state per shot (a simulator's),
//! and must be told which shots end. The compositions' and the adapter's
//! tests read its lines for the order in which a run's parts end:
//! - each adapter ends its shots below, then the executor finishes;
//! - an adapter ends at its finish the shots it still owes below;
//! - a finish made through a run is ignored until the run ends.
//!
//! Also here: [`FakeTold`], the lines written, and the functions that
//! write them, shared with the telling adapter and the holding device.

use std::sync::{Arc, Mutex};
use std::task::{Context, Poll};

use crate::{Batch, Capabilities, Executor, ProtocolError, Replies, Seed, ShotId};

/// What the parts of a composition were told, in order, one line each: the
/// shots a part was told to end (`"Upper end 0 1"`), and its finish
/// (`"Upper finish"`).
pub type FakeTold = Arc<Mutex<Vec<String>>>;

/// Writes `what` down in `told`, naming `part`.
pub(super) fn tell(told: &FakeTold, part: &str, what: &str) {
    told.lock()
        .expect("no test thread panicked")
        .push(format!("{part} {what}"));
}

/// `shots` as told: `"end 0 1"`.
pub(super) fn ending(shots: &[ShotId]) -> String {
    let ids: Vec<_> = shots.iter().map(|shot| shot.0.to_string()).collect();
    format!("end {}", ids.join(" "))
}

/// An executor that writes down, as `"Executor …"`, the shots it ends and
/// its finish, and runs its calls on the executor it holds.
pub struct FakeTellingExecutor<E> {
    /// The executor that runs the calls.
    executor: E,
    /// Where it writes down what it was told.
    told: FakeTold,
}

impl<E> FakeTellingExecutor<E> {
    /// `executor`, writing down what it is told in `told`.
    pub fn new(executor: E, told: &FakeTold) -> Self {
        Self {
            executor,
            told: Arc::clone(told),
        }
    }
}

impl<E: Executor> Executor for FakeTellingExecutor<E> {
    type Set = E::Set;

    fn accepted_set(&self) -> &E::Set {
        self.executor.accepted_set()
    }

    fn execute(
        &mut self,
        cx: &mut Context<'_>,
        call: &[Batch<'_, E::Set>],
        seed: Seed,
        replies: &mut Replies<E::Set>,
    ) -> Poll<Result<(), ProtocolError>> {
        self.executor.execute(cx, call, seed, replies)
    }

    fn capabilities(&self) -> Capabilities {
        self.executor.capabilities()
    }

    fn end_shots(&mut self, shots: &[ShotId]) {
        tell(&self.told, "Executor", &ending(shots));
        self.executor.end_shots(shots);
    }

    fn finish(&mut self) {
        tell(&self.told, "Executor", "finish");
        self.executor.finish();
    }
}
