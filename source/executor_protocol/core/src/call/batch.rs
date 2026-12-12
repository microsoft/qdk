//! A batch: the same instructions on some of the run's shots. A driver or
//! an adapter sends its calls as batches, and the executor below runs each
//! instruction of a batch on each of its shots.
//!
//! Batches serve two needs:
//! - many shots at once: a GPU simulator runs many shots in one pass, so a
//!   batch carries the same instructions to many shots, and the executor
//!   replies to them together;
//! - shots that need different instructions: a call holds a batch for
//!   each. A simulator that groups shots by what they read continues the
//!   shots that read zero and those that read one as a batch each, in one
//!   call.
//!
//! A batch also carries whether the composition checks the calls holding
//! it ([`Batch::checked`]), so a caller pays for the checks only where it
//! wants them. [`readouts_by_shot`] splits a call's reply back into each
//! shot's readouts.

mod shot_id;

pub use shot_id::ShotId;

use crate::{Instruction, InstructionSet, Readout};

/// The same instructions for each of `shots`. A call is a slice of batches.
/// Its readouts come batch by batch, then shot by shot, then instruction by
/// instruction.
pub struct Batch<'a, S: InstructionSet> {
    /// Some of the run's shots, each running every instruction. A shot
    /// named twice runs twice.
    pub shots: &'a [ShotId],
    /// The instructions, in order.
    pub instructions: &'a [Instruction<S>],
    /// Whether the protocol checks run on a call holding this batch.
    checked: bool,
}

impl<'a, S: InstructionSet> Batch<'a, S> {
    /// `instructions` on each of `shots`, unchecked.
    #[must_use]
    pub fn new(shots: &'a [ShotId], instructions: &'a [Instruction<S>]) -> Self {
        Self {
            shots,
            instructions,
            checked: false,
        }
    }

    /// The same batch, with the protocol checks. They catch a part's fault
    /// where it happens, naming the part, as a call holding the batch
    /// enters each part of an executor composition:
    /// - each instruction is checked against the instruction set the part
    ///   accepts (`InstructionSet::check`): one the set rejects is refused
    ///   before the part sees it, rather than left to the part;
    /// - the part's reply is counted, readouts and statuses: a miscounted
    ///   reply fails the call, rather than shifting every later readout
    ///   onto the wrong shot;
    /// - a call made while the checked one is pending, with other counts
    ///   of batches or shots, is refused, rather than given the pending
    ///   call's readouts.
    ///
    /// They cost, at each part the call enters, a pass over the call's
    /// instructions (checking the checked batches' and counting every
    /// readout) and a count of the reply: time linear in the call's
    /// instructions. Check while developing or validating a part; leave
    /// them off for runs of tested parts. `docs/rules.md`, "Composing
    /// parts", gives each check.
    ///
    /// A call holding no checked batch trusts its sender's instructions and
    /// the executor's counts. In a call holding a checked batch, only the
    /// checked batches' instructions are checked, but the whole reply is
    /// counted.
    #[must_use]
    pub fn checked(self) -> Self {
        self.checked_if(true)
    }

    /// The same batch, [`checked`](Self::checked) when `checked` is.
    #[must_use]
    pub fn checked_if(self, checked: bool) -> Self {
        Self { checked, ..self }
    }

    /// Whether the batch is [`checked`](Self::checked).
    #[must_use]
    pub fn is_checked(&self) -> bool {
        self.checked
    }

    /// This batch's check mark on other shots and instructions, so that a
    /// part that rewrites a batch keeps whether its sender checked it.
    #[must_use]
    pub fn with<'b, T: InstructionSet>(
        &self,
        shots: &'b [ShotId],
        instructions: &'b [Instruction<T>],
    ) -> Batch<'b, T> {
        Batch::new(shots, instructions).checked_if(self.checked)
    }

    /// How many readouts the batch gives, as `set` counts them: its
    /// instructions' readouts, once per shot.
    #[must_use]
    pub fn readouts(&self, set: &S) -> usize {
        self.readouts_per_shot(set) * self.shots.len()
    }

    /// How many readouts one shot of the batch gives: those of each of its
    /// instructions, as `set` counts them. It checks no instruction
    /// ([`InstructionSet::check`] does).
    ///
    /// A part that moves a batch's shots into other calls (one that splits
    /// a call to a limit, or groups shots by what they read) uses it to find
    /// each shot's readouts in the reply.
    #[must_use]
    pub fn readouts_per_shot(&self, set: &S) -> usize {
        self.instructions.iter().map(|i| set.readouts(i)).sum()
    }
}

#[expect(
    clippy::expl_impl_clone_on_copy,
    reason = "a derive would require the set to be `Copy`"
)]
impl<S: InstructionSet> Clone for Batch<'_, S> {
    fn clone(&self) -> Self {
        *self
    }
}

impl<S: InstructionSet> Copy for Batch<'_, S> {}

/// Each shot of `call`, in call order, with its share of `readouts`, the
/// call's readouts as an executor appends them ([`Batch`]).
///
/// A part that keeps a record per shot uses it to split a call's reply: a
/// driver that continues each shot on its own readouts, or a part that
/// sends each shot's record elsewhere. A shot's share is what its batch's
/// instructions read, as `set` counts them.
///
/// It does not check the count. When `readouts` is shorter than the call's,
/// the shots past its end get fewer readouts, or none; readouts past the
/// call's are ignored. A caller that must refuse a wrong count compares the
/// counts first.
pub fn readouts_by_shot<'a, S: InstructionSet>(
    call: &'a [Batch<'a, S>],
    set: &'a S,
    readouts: &'a [Readout<S>],
) -> impl Iterator<Item = (ShotId, &'a [Readout<S>])> {
    let mut rest = readouts;
    call.iter()
        .flat_map(|batch| {
            let per_shot = batch.readouts_per_shot(set);
            batch.shots.iter().map(move |&shot| (shot, per_shot))
        })
        .map(move |(shot, per_shot)| {
            let (these, after) = rest.split_at(per_shot.min(rest.len()));
            rest = after;
            (shot, these)
        })
}

/// How many shots a call runs, over all its batches.
#[must_use]
pub fn shots_in(call: &[Batch<'_, impl InstructionSet>]) -> usize {
    call.iter().map(|batch| batch.shots.len()).sum()
}

#[cfg(test)]
mod tests;
