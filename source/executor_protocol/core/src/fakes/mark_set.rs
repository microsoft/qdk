//! A set whose instructions mark the shot and read nothing.
//!
//! It stands for a device that flags a shot (a leak, a rejection), which
//! its reply reports as the shot's status. Tests use it where a rule is
//! about statuses:
//! - a checked call's reply holds one status per shot, and the executor
//!   last fails a call whose reply holds another count;
//! - replies extended, or kept while a call is pending, keep the statuses
//!   they held;
//! - the executor below an adapter forwards calls and notes whether they
//!   may have changed a shot's state, on an executor of this set that its
//!   tests write.
//!
//! Also here: [`FakeMark`] and [`FakeMarkStatus`], the set's instruction
//! and status. Its executor, which only the compositions' tests use, is in
//! `composition/fakes/marker_executor.rs`.

use serde::{Deserialize, Serialize};

use crate::{InstructionSet, ShotStatus};

/// A set whose instructions read nothing but mark the shot, as a
/// device's flags do (a leak, a rejection): each shot's status is the
/// marks it was sent. The set's value lists marks: those a sender needs
/// reported, or those a receiver reports.
#[derive(Clone, Serialize, Deserialize)]
pub struct FakeMarkSet {
    /// The marks, as bits.
    pub marks: u8,
}

/// Marks a shot with the bit it holds.
#[derive(Clone, Copy, Serialize, Deserialize)]
pub struct FakeMark(pub u8);

/// The marks a shot was sent in a batch, as bits.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct FakeMarkStatus(pub u8);

impl ShotStatus for FakeMarkStatus {}

impl InstructionSet for FakeMarkSet {
    type Instruction = FakeMark;
    type Readout = ();
    type Status = FakeMarkStatus;

    fn readouts(&self, _: &FakeMark) -> usize {
        0
    }

    fn fits(&self, receiver: &Self) -> Result<(), String> {
        let missing = self.marks & !receiver.marks;
        if missing == 0 {
            Ok(())
        } else {
            Err(format!("does not report marks {missing:#b}"))
        }
    }
}
