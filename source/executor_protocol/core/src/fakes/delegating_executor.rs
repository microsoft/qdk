//! An executor that runs every method of the executor it holds as its own.
//!
//! It stands for a user's executor that holds another (one that logs or
//! meters its calls). Holding an adapter on an executor, it becomes the
//! executor last of its composition, above the held one's. Two tests need
//! that:
//! - an adapter on an executor passes the end of a run down through it;
//! - every way of composing checks the features a part requires of the
//!   executor, through such an executor too.

use std::task::{Context, Poll};

use crate::{Batch, Capabilities, Executor, ProtocolError, Replies, Seed, ShotId};

/// Runs every hook of the executor it holds. When the held executor is an
/// adapter on an executor (`AdapterExt::on`), composing on this one makes
/// it the executor last of its composition, above the held one's.
pub struct FakeDelegatingExecutor<E>(pub E);

impl<E: Executor> Executor for FakeDelegatingExecutor<E> {
    type Set = E::Set;

    fn name(&self) -> &str {
        self.0.name()
    }

    fn accepted_set(&self) -> &E::Set {
        self.0.accepted_set()
    }

    fn capabilities(&self) -> Capabilities {
        self.0.capabilities()
    }

    fn execute(
        &mut self,
        cx: &mut Context<'_>,
        call: &[Batch<'_, E::Set>],
        seed: Seed,
        replies: &mut Replies<E::Set>,
    ) -> Poll<Result<(), ProtocolError>> {
        self.0.execute(cx, call, seed, replies)
    }

    fn end_shots(&mut self, shots: &[ShotId]) {
        self.0.end_shots(shots);
    }

    fn finish(&mut self) {
        self.0.finish();
    }
}
