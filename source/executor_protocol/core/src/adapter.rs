//! The adapter role: a translation or an observer (an error correction
//! code, a noise model, a profiler) put between a driver and an executor
//! written independently, changing neither.
//!
//! It exists so that what sits between a program and the machine is
//! written once, and reused with any driver on any executor whose sets
//! fit. Without it, each such layer would be written into every driver or
//! into every executor, once per pair.
//!
//! The cases that need it:
//! - an error-correction code sends each logical qubit as several physical
//!   ones, and reads the physical readouts back as logical ones;
//! - a noise model adds faults to a simulator that has none, drawn from
//!   the seed and each shot's id;
//! - a decoder keeps each shot's syndromes from round to round, and puts
//!   its correction at the start of the next round;
//! - a profiler or a debugger watches the calls and passes them on
//!   unchanged.
//!
//! How Rust shapes it: **the executor below is an argument, not a field.**
//! [`Adapter::adapt`] borrows it for one call (`&mut impl Executor`), so
//! the composition keeps owning both parts: it lends the adapter a view of
//! the executor below that notes whether a shot's state may have changed
//! there, and finishes each
//! part itself, in order.

use std::task::{Context, Poll};

use crate::composition::Token;
use crate::composition::{AdapterExecutorComposition, ExecutorComposition};
use crate::{
    Batch, CallLimits, Executor, Features, InstructionSet, ProtocolError, Replies, Seed, ShotId,
};

/// A part between the driver or adapter above it and the executor below
/// it, which translates or watches the calls. Its [`adapt`](Self::adapt)
/// runs a call as [`Executor::execute`] does, with the executor below as
/// one more argument.
///
/// An adapter must keep each of the [`Features`] the executor below
/// offers:
/// - replay: a fresh shot rerun with the same id, seed and instructions
///   gives the same replies;
/// - mid-shot readouts: a shot's state carries across calls.
///
/// For instance, a noise model that draws its noise from the shot's id and
/// seed keeps replay; one that draws it from the clock breaks it. The
/// composition relies on this rule: it checks the features a part requires
/// against the executor alone, and an unmet one names the executor.
///
/// It is composed with [`AdapterExt::on`](crate::AdapterExt::on) or
/// [`AdapterExt::through`](crate::AdapterExt::through). Its declarations
/// (its sets, its name, its required features, its offered limits) stay
/// the same while a composition holds it, as an [`Executor`]'s do.
pub trait Adapter {
    /// The set the part above sends to this adapter.
    type Above: InstructionSet;
    /// The set this adapter sends to the executor below.
    type Below: InstructionSet;

    /// The set this adapter accepts, given the set the executor below
    /// accepts.
    /// Each instruction of a checked batch it receives ([`Batch::checked`])
    /// is checked against it.
    ///
    /// **Law L1, "an adapter accepts only what it can send below":** for
    /// every set `below` the executor below accepts,
    /// `self.sent_set(&self.accepted_set(below))` fits `below`
    /// ([`InstructionSet::fits`]). So a call this adapter accepts can always
    /// be sent on, and the parts run the same however they are grouped: a
    /// translation into three physical qubits per logical one accepts no
    /// more logical qubits than a third of those below. The composition
    /// checks this law before anything runs (`docs/checks.md`). If it does
    /// not hold, composing fails with an unmet requirement that names this
    /// adapter, the adapter or executor below it, and the broken law.
    fn accepted_set(&self, below: &Self::Below) -> Self::Above;

    /// The set this adapter sends below, given the set it receives.
    /// The composition calls it on all this adapter accepts, to check L1,
    /// and on what a driver composed through this adapter sends.
    ///
    /// **Law L2, "what an adapter sends grows with what it receives":** if
    /// `x` fits `y`, then `self.sent_set(&x)` fits `self.sent_set(&y)`.
    /// With L1, whatever fits the set this adapter accepts is sent as a set
    /// that fits below, so checking this adapter on all it accepts covers
    /// whatever the part above sends. The composition cannot check L2, which
    /// holds over every pair of sets: the implementer checks it, with the
    /// conformance kit on the sets they give it.
    fn sent_set(&self, received: &Self::Above) -> Self::Below;

    /// Runs `call` through `below`, keeping each shot's id, and appends
    /// its reply to `replies`, as [`Executor::execute`] does: `Pending`
    /// while a call below is, and called again with the same call and
    /// replies until `Ready`. Once a call below returned `Pending`, the
    /// adapter calls it again, unchanged, before any other call below. An
    /// adapter whose set is the one below may pass `replies` straight to
    /// `below`; one that sends replies of its own below checks, when a call
    /// is called again, that its caller's `replies` still hold what it
    /// appended.
    ///
    /// # Errors
    ///
    /// It passes on the errors of the executor below, and refuses only
    /// before changing any shot's state: once a call below ran, the
    /// composition holding the adapter turns any error into a failure.
    fn adapt(
        &mut self,
        cx: &mut Context<'_>,
        call: &[Batch<'_, Self::Above>],
        seed: Seed,
        replies: &mut Replies<Self::Above>,
        below: &mut impl Executor<Set = Self::Below>,
    ) -> Poll<Result<(), ProtocolError>>;

    /// Names the adapter in every error and unmet requirement at its join.
    /// The default is its type's name, without its path or parameters;
    /// override it to tell instances apart (two noise models of one type,
    /// by their rates).
    fn name(&self) -> &str {
        crate::default_name::of::<Self>()
    }

    /// The features it requires of the executor below. Composing is refused
    /// when the executor lacks one, naming this adapter and the executor.
    /// The default requires none: override it when the adapter needs replay
    /// or mid-shot readouts below (a loop stepping shots across calls needs
    /// mid-shot readouts).
    fn required_features(&self) -> Features {
        Features::default()
    }

    /// The limit on a call's shots this adapter offers above, given the
    /// limit `below` offered by the executor below ([`CallLimits`]). The
    /// default keeps `below`. It assumes that each call the adapter sends
    /// below holds no more shots than the call it is running, as a
    /// profiler's or a translating adapter's calls do; the protocol does not
    /// check it. Override it when the adapter sends a call's shots in
    /// several calls below: an adapter that splits each call to the limit
    /// below offers no limit above.
    fn offered_limits(&self, below: CallLimits) -> CallLimits {
        below
    }

    /// Releases the listed shots, here and below. It is called as
    /// [`Executor::end_shots`] is, and what it ends below, here or in
    /// `finish`, obeys the same rules (a debugger that reruns a shot ends it
    /// below again, after the rerun). The default forwards them below:
    /// override it when the adapter keeps a shot's state (a noise model
    /// continuing each shot's draws from call to call) or answers shots
    /// without calling below; it then ends below only the shots its calls
    /// reached there.
    fn end_shots(&mut self, shots: &[ShotId], below: &mut impl Executor<Set = Self::Below>) {
        below.end_shots(shots);
    }

    /// Ends the run, after its shots are ended and before the executor
    /// below finishes: releases what the run acquired, and forgets a call
    /// left pending, so that the next run starts with none. It may still
    /// end the shots it owes the executor below. The composition holding
    /// the adapter finishes the executor below after it, so a
    /// `below.finish()` made here is ignored. The default
    /// does nothing: override it when a run holds something until it ends,
    /// or when the adapter owes below the end of shots it held (a debugger
    /// stepping shots, when the run ends early).
    fn finish(&mut self, below: &mut impl Executor<Set = Self::Below>) {
        let _ = below;
    }

    /// This adapter as an executor composition on `below`. Composing calls
    /// it once: [`AdapterExt::on`](crate::AdapterExt::on) on the executor,
    /// and a driver composition before putting its driver on top. The
    /// default puts this adapter on its own join over `below`; an adapter
    /// composition (`a.through(b)`) puts each of its adapters on its own
    /// join, so the two are checked as `a` on `b` composed one at a
    /// time. Hidden and sealed: [`Token`] says why.
    #[doc(hidden)]
    fn executor_on<C: ExecutorComposition<Self::Below>>(
        self,
        _: Token,
        below: C,
    ) -> impl ExecutorComposition<Self::Above>
    where
        Self: Sized,
    {
        AdapterExecutorComposition::new(self, below)
    }
}

#[cfg(test)]
mod tests;
