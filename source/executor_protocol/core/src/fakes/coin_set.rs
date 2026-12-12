//! The smallest instruction set the protocol admits: one instruction, which
//! reads a coin. An instruction set's tests use it: a set that states only
//! its readouts checks each instruction with them.
//!
//! Also here: [`FakeFlip`], the instruction set's one instruction.

use serde::{Deserialize, Serialize};

use crate::InstructionSet;

/// The smallest instruction set: one instruction, which reads one coin. It
/// states only its readouts.
#[derive(Clone, PartialEq, Serialize, Deserialize)]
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
