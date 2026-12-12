//! Awaiting one call: submit it, then collect it until it is ready.
//!
//! It exists so that a driver, or a facility awaiting one call at a time,
//! writes its call as one `.await`, as it would on an `async fn`. Without
//! it, each would write the submit-then-collect steps of
//! [`Executor::submit`] itself, and could pass the call again at a collect
//! by mistake.

use std::future::poll_fn;

use crate::{Batch, CallId, Executor, ProtocolError, Replies, Seed};

/// Submits `call` to `executor` under `id` on its first poll, then collects
/// it under `id` on each later poll, until it is ready; appends its reply
/// to `replies`. The call is borrowed only until the submit returns, but
/// the future borrows it to its end, for simplicity.
///
/// Dropped before it is ready, it leaves the call in flight: the caller
/// collects it itself, or ends the run.
///
/// `call` is any view of batches: a slice, a `Vec`, or an array. An array
/// keeps the call's length in its type, so the compiler can specialise each
/// join of the chain for it, as it does for an `execute` polled on an
/// array; through a slice, a call of one batch cost up to 25% more per
/// join in the bench of one instruction per call.
#[inline]
pub fn submit_and_collect<'c, 'b, E, C>(
    executor: &'c mut E,
    id: CallId,
    call: &'c C,
    seed: Seed,
    replies: &'c mut Replies<E::Set>,
) -> impl Future<Output = Result<(), ProtocolError>> + 'c
where
    E: Executor + ?Sized,
    C: AsRef<[Batch<'b, E::Set>]> + ?Sized,
{
    let mut submitted = false;
    poll_fn(move |cx| {
        if submitted {
            return executor.collect(cx, id, replies);
        }
        submitted = true;
        executor.submit(cx, id, call.as_ref(), seed, replies)
    })
}

#[cfg(test)]
mod tests;
