//! Where an executor appends its reply to a call: the readouts and the
//! statuses, in storage its caller owns. The caller reads the reply there.
//!
//! The executor appends its reply rather than returning it, because:
//! - a run makes many calls: its caller reuses one store for all of them,
//!   rather than allocate a reply per call;
//! - a call left `Pending` keeps what the executor appended, and resumes
//!   into the same storage;
//! - the composition counts a checked call's reply as it is appended: a
//!   missing readout fails the call, rather than shift every later shot's
//!   readouts.

use crate::{InstructionSet, Readout, ShotStatus};

/// The readouts and statuses an executor appends for a call.
///
/// When the instruction set reports statuses, an executor appends one
/// status per shot of each batch, even for a batch that reads nothing;
/// otherwise a caller would read another shot's status as its own. The
/// composition counts the reply to a call that holds a checked batch
/// ([`Batch::checked`](crate::Batch::checked)). A missing or extra readout
/// or status fails the call, naming the executor.
pub struct Replies<S: InstructionSet> {
    /// The readouts, batch by batch, then shot by shot, then instruction
    /// by instruction.
    pub readouts: Vec<Readout<S>>,
    /// One status per shot of each batch, in the batches' order; empty
    /// when the instruction set reports none.
    pub statuses: Vec<S::Status>,
}

impl<S: InstructionSet> Default for Replies<S> {
    fn default() -> Self {
        Self {
            readouts: Vec::new(),
            statuses: Vec::new(),
        }
    }
}

impl<S: InstructionSet> Replies<S> {
    /// The readouts and statuses held, borrowed as one reply.
    #[must_use]
    pub fn reply(&self) -> Reply<'_, S> {
        Reply {
            readouts: &self.readouts,
            statuses: &self.statuses,
        }
    }

    /// Empties the readouts and the statuses, keeping their storage for the
    /// next call.
    pub fn clear(&mut self) {
        self.readouts.clear();
        self.statuses.clear();
    }

    /// Appends `reply`, such as the reply to a call below. Its statuses are
    /// appended only when the instruction set reports statuses.
    pub fn extend(&mut self, reply: Reply<'_, S>) {
        self.readouts.extend_from_slice(reply.readouts);
        if S::Status::REPORTED {
            self.statuses.extend_from_slice(reply.statuses);
        }
    }
}

/// One call's reply, borrowed from the `Replies` it was written to, until
/// they are next written. Readouts and statuses come batch by batch, then
/// shot by shot.
pub struct Reply<'a, S: InstructionSet> {
    /// The readouts, as in [`Replies::readouts`].
    pub readouts: &'a [Readout<S>],
    /// One status per shot, as in [`Replies::statuses`].
    pub statuses: &'a [S::Status],
}

#[expect(
    clippy::expl_impl_clone_on_copy,
    reason = "deriving would require the set to be Copy"
)]
impl<S: InstructionSet> Clone for Reply<'_, S> {
    fn clone(&self) -> Self {
        *self
    }
}

impl<S: InstructionSet> Copy for Reply<'_, S> {}

#[cfg(test)]
mod tests;
