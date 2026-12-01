//! The checks of each checked call's reply: one status per shot, and the
//! readouts the call gives. They catch a status or a readout missing or
//! extra, before a caller reads another shot's reply as its own; the error
//! names the part that replied.

use super::reply_at::ReplyAt;
use crate::call::shots_in;
use crate::protocol_contract::ProtocolContract;
use crate::{Batch, InstructionSet, ProtocolError, Replies, ShotStatus};

/// Checks what a part appended to `replies` from `at` for `call`: one
/// status per shot when the set reports them, and `expected_readouts`
/// readouts.
///
/// Fails naming the contract the reply breaks,
/// [`OneStatusPerShot`](ProtocolContract::OneStatusPerShot) or
/// [`ReadoutCount`](ProtocolContract::ReadoutCount).
#[inline(never)]
pub(crate) fn check_reply_counts<S: InstructionSet>(
    call: &[Batch<'_, S>],
    at: ReplyAt,
    expected_readouts: usize,
    replies: &Replies<S>,
) -> Result<(), ProtocolError> {
    if S::Status::REPORTED {
        check_status_count(shots_in(call), at.statuses, replies.statuses.len())?;
    }
    check_readout_count(expected_readouts, at.readouts, replies.readouts.len())
}

/// A failure unless the part reported one status per shot: the statuses
/// from `at` to `end`, the end of the replies.
fn check_status_count(shots: usize, at: usize, end: usize) -> Result<(), ProtocolError> {
    if end.checked_sub(at) == Some(shots) {
        Ok(())
    } else {
        Err(miscounted(
            ProtocolContract::OneStatusPerShot,
            "shot statuses",
            shots,
            at,
            end,
        ))
    }
}

/// A failure unless the part wrote as many readouts as the call gives
/// (`expected`), from `at` to `end`, the end of the replies: a miscount
/// would shift every later readout onto another shot.
fn check_readout_count(expected: usize, at: usize, end: usize) -> Result<(), ProtocolError> {
    if end.checked_sub(at) == Some(expected) {
        Ok(())
    } else {
        Err(miscounted(
            ProtocolContract::ReadoutCount,
            "readouts",
            expected,
            at,
            end,
        ))
    }
}

/// The failure of a call whose reply should hold `expected` `items` from
/// `at`, and ends at `end`, breaking `contract`: the part appended too
/// few or too many, or removed some that were there before its call. Out
/// of line: a call that succeeds never builds it.
#[cold]
#[inline(never)]
fn miscounted(
    contract: ProtocolContract,
    items: &str,
    expected: usize,
    at: usize,
    end: usize,
) -> ProtocolError {
    ProtocolError::failed(match end.checked_sub(at) {
        Some(written) => contract.message(format_args!(
            "wrote {written} {items} for a call of {expected}"
        )),
        None => contract.message(format_args!(
            "removed {} {items} that were in the replies before its call",
            at - end
        )),
    })
}
