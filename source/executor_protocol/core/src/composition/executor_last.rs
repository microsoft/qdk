//! The executor last in an executor composition: the executor itself,
//! under no adapter, held so that the composition can treat it as a part.
//!
//! It exists so that an executor's implementer writes only the execution
//! (`execute`, `end_shots`, `finish`), while the protocol's work at the
//! executor's join is written once, here, for every executor. It:
//! - refuses a call over the executor's limit on shots (a device's limit,
//!   say) before the executor sees it, naming the part above that keeps
//!   the limit;
//! - runs the protocol checks around each call marked checked
//!   ([`Batch::checked`]);
//! - names the executor in its errors, so a run's error says which part
//!   failed;
//! - gives the composition what it reads of each part: the executor's
//!   name, its capabilities read once, and the part to visit.
//!
//! Without it, each executor would repeat that code, or its calls would go
//! unchecked and its errors unnamed.
//!
//! How Rust shapes it:
//! - **A base case.** An executor composition is one nested type, built at
//!   compile time, as a list's type is: `a.on(b.on(e)?)?` is an
//!   [`AdapterExecutorComposition`](super::AdapterExecutorComposition) of
//!   `a` on one of `b` on `ExecutorLast<E>`. The nesting needs a type to
//!   end it, and this is that type. Because the whole composition is one
//!   type, the compiler sees every part and can inline the calls between
//!   them, with no dynamic dispatch.
//! - **A wrapper, not an `impl` for every executor.** A blanket
//!   `impl<E: Executor> ExecutorComposition for E` would also cover the
//!   adapter-on-executor composition, which is an executor too, and clash
//!   with that type's own `impl`: Rust allows one `impl` of a trait per
//!   type, and stable Rust cannot specialise one. A wrapper type is the
//!   usual way out, and it holds what the executor's type has no room for:
//!   the checks, the capabilities, the part that keeps the limit.
//! - **Placed by a method's default.** Composing calls
//!   [`Executor::into_executor_composition`], whose default wraps the
//!   executor in this type; its doc says how the case is chosen at compile
//!   time.

use std::task::{Context, Poll};

use super::{ExecutorComposition, PartVisitor};
use crate::composition::Token;
use crate::protocol_contract::run_time::CallChecks;
use crate::protocol_contract::run_time::per_call::check_call_within_limit;
use crate::{Batch, Capabilities, Executor, ProtocolError, Replies, Seed, ShotId};

/// The executor last in an executor composition, with the checks of the
/// calls it receives.
///
/// A boxed or borrowed composition is one executor here: it repeats a
/// call's checks, and costs, on an unchecked call, one branch, a test of
/// the limit, and, when the executor has a limit, a sum of the call's
/// batch lengths (`docs/checks.md`, "Protocol checks").
pub(crate) struct ExecutorLast<E: Executor> {
    /// The executor, called with the calls that passed the checks.
    executor: E,
    /// The executor's capabilities, read once when composed.
    capabilities: Capabilities,
    /// The checks of the calls to the executor.
    checks: CallChecks,
    /// The part above that keeps the calls within the executor's limit
    /// ([`ExecutorComposition::set_limit_kept_by`]), which a refusal over
    /// the limit names. `None` until a part is recorded: the refusal then
    /// names no part, and the adapter above, if any, names itself.
    limit_kept_by: Option<String>,
}

impl<E: Executor> ExecutorLast<E> {
    /// `executor`, last in an executor composition.
    pub(crate) fn new(executor: E) -> Self {
        Self {
            capabilities: executor.capabilities(),
            executor,
            checks: CallChecks::default(),
            limit_kept_by: None,
        }
    }

    /// Runs `call`, which the checks cover, with the checks around it. Out
    /// of line: inlined into `execute`, its code slowed every unchecked
    /// call, though none of it ran there.
    #[inline(never)]
    fn execute_checked(
        &mut self,
        cx: &mut Context<'_>,
        call: &[Batch<'_, E::Set>],
        seed: Seed,
        replies: &mut Replies<E::Set>,
    ) -> Poll<Result<(), ProtocolError>> {
        if let Err(error) = self
            .checks
            .before(self.executor.accepted_set(), call, replies)
        {
            return Poll::Ready(Err(named(&self.executor, error)));
        }
        let poll = self.executor.execute(cx, call, seed, replies);
        match self.checks.after(call, replies, poll) {
            Poll::Ready(Err(error)) => Poll::Ready(Err(named(&self.executor, error))),
            poll => poll,
        }
    }

    /// `error`, a refusal of a call over the limit, named for the part
    /// that keeps the limit, when one is recorded. Out of line: a call
    /// within the limit never builds it.
    #[cold]
    #[inline(never)]
    fn over_limit(&self, error: ProtocolError) -> ProtocolError {
        match &self.limit_kept_by {
            Some(part) => error.named(part),
            None => error,
        }
    }
}

/// `error`, named for `executor`. Out of line: finding the name may parse a
/// type name, which a successful call should not pay for.
#[cold]
#[inline(never)]
fn named<E: Executor>(executor: &E, error: ProtocolError) -> ProtocolError {
    error.named(executor.name())
}

impl<E: Executor> Executor for ExecutorLast<E> {
    type Set = E::Set;

    fn accepted_set(&self) -> &E::Set {
        self.executor.accepted_set()
    }

    /// Runs `call` once it is within the executor's limit, with the checks
    /// around it when they cover it.
    #[inline]
    fn execute(
        &mut self,
        cx: &mut Context<'_>,
        call: &[Batch<'_, E::Set>],
        seed: Seed,
        replies: &mut Replies<E::Set>,
    ) -> Poll<Result<(), ProtocolError>> {
        if let Some(limit) = self.capabilities.limits.max_shots_per_call
            && let Err(error) = check_call_within_limit(call, limit)
        {
            return Poll::Ready(Err(self.over_limit(error)));
        }
        if self.checks.cover(call) {
            return self.execute_checked(cx, call, seed, replies);
        }
        match self.executor.execute(cx, call, seed, replies) {
            Poll::Ready(Err(error)) => Poll::Ready(Err(named(&self.executor, error))),
            poll => poll,
        }
    }

    fn name(&self) -> &str {
        self.executor.name()
    }

    /// The executor's, read when composed.
    fn capabilities(&self) -> Capabilities {
        self.capabilities
    }

    fn end_shots(&mut self, shots: &[ShotId]) {
        self.executor.end_shots(shots);
    }

    /// Forgets any call in progress, then finishes the executor. The
    /// executor a driver or an adapter receives as `below` ignores it: the
    /// composition holding that executor finishes it.
    fn finish(&mut self) {
        self.checks.forget();
        self.executor.finish();
    }

    fn into_executor_composition(self, _: Token) -> impl ExecutorComposition<E::Set> {
        self
    }
}

impl<E: Executor> ExecutorComposition<E::Set> for ExecutorLast<E> {
    fn top_name(&self) -> &str {
        self.executor.name()
    }

    fn executor_name(&self) -> &str {
        self.executor.name()
    }

    fn visit_parts(&self, visitor: &mut impl PartVisitor) {
        visitor.executor(&self.executor);
    }

    fn set_limit_kept_by(&mut self, part: &str) {
        self.limit_kept_by = Some(part.to_owned());
    }
}

#[cfg(test)]
mod tests;
