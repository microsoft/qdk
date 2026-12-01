//! The smallest set and executor the protocol admits: one instruction,
//! which reads a coin, and an executor that simulates nothing.
//!
//! Tests use it where the rule is the protocol's own, not a gate's:
//! - an instruction set's tests: a set that states only its readouts
//!   checks each instruction with them;
//! - the runner's tests: a shot's flips are the same whichever job runs
//!   it, since each flip is drawn from the shot's own seed.
//!
//! Also here: [`FakeFlip`], the set's one instruction.

use std::collections::BTreeMap;
use std::task::{Context, Poll};

use serde::{Deserialize, Serialize};

use crate::{
    Batch, Capabilities, Executor, Features, InstructionSet, ProtocolError, Replies, Seed, ShotId,
};

use super::FakeShotRng;

/// The smallest set: one instruction, which reads one coin. It states only
/// its readouts.
#[derive(Clone, Serialize, Deserialize)]
pub struct FakeCoinSet;

/// Flip a coin and read it: one readout.
#[derive(Clone, Copy, Serialize, Deserialize)]
pub struct FakeFlip;

impl InstructionSet for FakeCoinSet {
    type Instruction = FakeFlip;
    type Readout = bool;
    type Status = ();

    fn readouts(&self, _: &FakeFlip) -> usize {
        1
    }
}

/// Simulates nothing: each flip is a draw from its shot's seed, so a shot
/// replays wherever it runs.
pub struct FakeCoinFlipperExecutor {
    /// Each live shot's draws.
    draws: BTreeMap<ShotId, FakeShotRng>,
}

impl FakeCoinFlipperExecutor {
    /// A flipper with no live shot.
    pub fn new() -> Self {
        Self {
            draws: BTreeMap::new(),
        }
    }
}

impl Executor for FakeCoinFlipperExecutor {
    type Set = FakeCoinSet;

    fn accepted_set(&self) -> &FakeCoinSet {
        &FakeCoinSet
    }

    fn capabilities(&self) -> Capabilities {
        Capabilities {
            features: Features {
                replay: true,
                mid_shot_readouts: false,
            },
            ..Capabilities::default()
        }
    }

    fn execute(
        &mut self,
        _: &mut Context<'_>,
        call: &[Batch<'_, FakeCoinSet>],
        seed: Seed,
        replies: &mut Replies<FakeCoinSet>,
    ) -> Poll<Result<(), ProtocolError>> {
        for batch in call {
            for &shot in batch.shots {
                let draws = self
                    .draws
                    .entry(shot)
                    .or_insert_with(|| FakeShotRng::new(seed.shot(shot)));
                replies
                    .readouts
                    .extend(batch.instructions.iter().map(|_| draws.coin()));
            }
        }
        Poll::Ready(Ok(()))
    }

    fn end_shots(&mut self, shots: &[ShotId]) {
        for shot in shots {
            self.draws.remove(shot);
        }
    }
}
