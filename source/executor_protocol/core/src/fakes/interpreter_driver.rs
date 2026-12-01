//! A driver whose shots branch on their readouts, sent one shot after
//! another.
//!
//! It stands for a program interpreter that runs a shot's next
//! instructions only once it knows the readouts they depend on, as a
//! program with mid-circuit measurements needs. Two tests use it:
//! - the driver's: a shot continues with the instructions its readout
//!   decided;
//! - the terminal composition's: a run over the limit below is refused
//!   before any call.

use crate::{Batch, Driver, Executor, Features, ProtocolError, Seed, ShotId};

use super::{FakeGate, FakeGateSet, FakeScriptBelow, MID_SHOT_READOUTS};

/// A driver whose shots branch: each reads a coin, then sends the
/// instructions the coin decided, so it needs mid-shot readouts.
pub struct FakeInterpreterDriver(pub FakeGateSet);

impl Driver for FakeInterpreterDriver {
    type Set = FakeGateSet;
    type Output = [bool; 2];

    fn sent_set(&self) -> &FakeGateSet {
        &self.0
    }

    fn required_features(&self) -> Features {
        MID_SHOT_READOUTS
    }

    async fn drive(
        &mut self,
        shots: &[ShotId],
        seed: Seed,
        below: &mut impl Executor<Set = FakeGateSet>,
    ) -> Result<Vec<[bool; 2]>, ProtocolError> {
        Ok(interpret_all(&mut FakeScriptBelow::new(below, seed), shots).await)
    }
}

/// One shot of the interpreter: it reads the coin, then sends what the
/// coin decided, and ends the shot.
async fn interpret(below: &mut FakeScriptBelow<'_, FakeGateSet>, shot: ShotId) -> [bool; 2] {
    let shot = [shot];
    let coin = below
        .readouts_of(&[Batch::new(&shot, &FLIP_COIN)])
        .await
        .expect("the executor runs the coin")[0];
    let copy = below
        .readouts_of(&[Batch::new(&shot, copy_coin(coin))])
        .await
        .expect("the executor continues the shot")[0];
    below.end_shots(&shot);
    [coin, copy]
}

/// The interpreter's shots one after another.
async fn interpret_all(
    below: &mut FakeScriptBelow<'_, FakeGateSet>,
    shots: &[ShotId],
) -> Vec<[bool; 2]> {
    let mut records = Vec::with_capacity(shots.len());
    for &shot in shots {
        records.push(interpret(below, shot).await);
    }
    records
}

/// A coin: its one readout is random.
const FLIP_COIN: [FakeGate; 2] = [FakeGate::H(0), FakeGate::Mz(0)];

/// What a shot sends after its coin, decided by the coin: copy it onto
/// qubit 1, then read that.
fn copy_coin(read_one: bool) -> &'static [FakeGate] {
    if read_one {
        &[FakeGate::X(1), FakeGate::Mz(1)]
    } else {
        &[FakeGate::Mz(1)]
    }
}
