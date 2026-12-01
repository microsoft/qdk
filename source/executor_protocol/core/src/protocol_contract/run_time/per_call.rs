//! The checks of each call before it reaches the part that receives it.
//!
//! - Every call to an executor that states a limit on a call's shots holds
//!   no more shots than the limit ([`check_call_within_limit`]). The
//!   executor last runs it, as a guard, before the executor sees the
//!   call, and names the part above that was to keep the limit: the
//!   driver, or an adapter offering a limit of its own.
//! - A call holding a checked batch: its instructions fit the set of the
//!   part that receives it, at each composed join and at the executor. It
//!   refuses an instruction its receiver does not admit before it runs,
//!   and gives the readout count against which the call's reply is
//!   checked ([`per_reply`](super::per_reply)). The call checks
//!   ([`CallChecks`](super::CallChecks)) run it before the part works.
//!
//! For instance, a driver sends a gate that the adapter below does not
//! translate: the call is refused at that adapter, naming it, before any
//! instruction runs, rather than failing inside the executor with no clue
//! which part sent it.

use std::num::NonZeroUsize;

use crate::call::shots_in;
use crate::protocol_contract::{CALL_SPLITTING_ADVICE, ProtocolContract};
use crate::{Batch, Instruction, InstructionSet, ProtocolError, Retry, ShotId};

/// Checks that `call` holds at most `limit` shots, counting each distinct
/// [`ShotId`] once, however many of its batches hold it, as
/// [`CallLimits`](crate::CallLimits) does.
///
/// Fails with a refusal never to retry, naming the call's shots, the limit
/// and the facilities' call-splitting adapter; it names no part, which its
/// caller does.
#[inline]
pub(crate) fn check_call_within_limit<S: InstructionSet>(
    call: &[Batch<'_, S>],
    limit: NonZeroUsize,
) -> Result<(), ProtocolError> {
    // A call's shots, a shot counted once per batch holding it, are at
    // least its distinct shots: a call within the limit by this count needs
    // no other.
    if shots_in(call) <= limit.get() {
        return Ok(());
    }
    check_distinct_shots_within_limit(call, limit)
}

/// [`check_call_within_limit`] for a call whose batches hold more shots
/// than `limit` in all. Out of line, as a call within the limit by its
/// batches' shots never needs it; not marked cold, as a driver's call of
/// several batches over one list of shots reaches it on every call.
///
/// Counting distinct shots, rather than the batches' shots summed, lets a
/// sender cut a call into calls below the limit without cutting a shot's
/// batches apart. That matters because a shot's state carries from one
/// batch to the next. The facilities' call-splitting adapter is such a
/// sender. Each of its calls below holds at most `limit` distinct shots,
/// each with all its batches. So a call of two batches over the same
/// shots sums to twice the limit, and still passes here.
///
/// Such a call, one batch for each piece of the driver's program, holds no
/// shot outside its first batch's: it passes, uncounted, when that batch
/// holds at most `limit` shots. Any other call has its distinct shots
/// counted, which costs a sort.
#[inline(never)]
fn check_distinct_shots_within_limit<S: InstructionSet>(
    call: &[Batch<'_, S>],
    limit: NonZeroUsize,
) -> Result<(), ProtocolError> {
    if let [first, rest @ ..] = call
        && first.shots.len() <= limit.get()
        && rest.iter().all(|batch| batch.shots == first.shots)
    {
        return Ok(());
    }
    let mut shots: Vec<ShotId> = call
        .iter()
        .flat_map(|batch| batch.shots.iter().copied())
        .collect();
    shots.sort_unstable();
    shots.dedup();
    if shots.len() <= limit.get() {
        return Ok(());
    }
    Err(ProtocolError::refused(
        Retry::Never,
        ProtocolContract::CallWithinLimit.message(format_args!(
            "a call holds {} shots, over the executor's limit of {limit} \
             per call; {CALL_SPLITTING_ADVICE}",
            shots.len()
        )),
    ))
}

/// The readouts `call` gives in `set`, all its batches counted, its
/// checked batches' instructions checked in the same pass. The call checks
/// ([`CallChecks`](super::CallChecks)) count the call's reply against it.
///
/// Fails with a refusal never to retry, saying why, for the first
/// instruction of a checked batch that `set` rejects.
#[inline]
pub(crate) fn expected_readouts<S: InstructionSet>(
    set: &S,
    call: &[Batch<'_, S>],
) -> Result<usize, ProtocolError> {
    match call {
        // The usual checked call, counted without the general pass.
        [batch] if batch.is_checked() => Ok(checked_per_shot(set, batch)? * batch.shots.len()),
        _ => call_readouts(set, call),
    }
}

/// [`expected_readouts`] for a call of several batches. Out of line: its
/// vectorized count of the unchecked batches, inlined, made every executed
/// call save more registers, as its disassembly showed.
#[inline(never)]
fn call_readouts<S: InstructionSet>(
    set: &S,
    call: &[Batch<'_, S>],
) -> Result<usize, ProtocolError> {
    let mut readouts = 0;
    for batch in call {
        let per_shot = if batch.is_checked() {
            checked_per_shot(set, batch)?
        } else {
            batch.readouts_per_shot(set)
        };
        readouts += per_shot * batch.shots.len();
    }
    Ok(readouts)
}

/// The readouts one shot of the checked `batch` gives in `set`, through
/// `set.check`.
fn checked_per_shot<S: InstructionSet>(
    set: &S,
    batch: &Batch<'_, S>,
) -> Result<usize, ProtocolError> {
    let mut per_shot = 0;
    for instruction in batch.instructions {
        per_shot += checked_readouts(set, instruction)?;
    }
    Ok(per_shot)
}

/// `instruction`'s readouts in `set`, or a refusal never to retry, saying
/// why `set` rejects it.
fn checked_readouts<S: InstructionSet>(
    set: &S,
    instruction: &Instruction<S>,
) -> Result<usize, ProtocolError> {
    set.check(instruction).map_err(rejected)
}

/// The refusal never to retry of an instruction a set rejects, for `why`.
/// Out of line: a call that is accepted never builds it.
#[cold]
#[inline(never)]
fn rejected(why: String) -> ProtocolError {
    ProtocolError::refused(
        Retry::Never,
        ProtocolContract::CheckedInstructions.message(why),
    )
}

#[cfg(test)]
mod tests;
