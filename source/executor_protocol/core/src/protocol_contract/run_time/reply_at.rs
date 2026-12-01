//! A place in a call's replies, from which the call checks find what an
//! executor appended for one call. The replies may hold more than that
//! call's reply: what the caller held before it, or what the executor
//! appended before it left the call pending.

use crate::{InstructionSet, Replies};

/// A place in a call's replies, given by how many readouts and statuses
/// come before it.
#[derive(Clone, Copy)]
pub(crate) struct ReplyAt {
    /// How many readouts come before it.
    pub(crate) readouts: usize,
    /// How many statuses come before it.
    pub(crate) statuses: usize,
}

impl ReplyAt {
    /// The end of `replies`.
    #[inline]
    pub(crate) fn end_of<S: InstructionSet>(replies: &Replies<S>) -> Self {
        Self {
            readouts: replies.readouts.len(),
            statuses: replies.statuses.len(),
        }
    }
}
