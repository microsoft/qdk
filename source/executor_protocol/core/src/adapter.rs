//! The adapter role: a translation or an observer (an error correction
//! code, a noise model, a profiler) put between a driver and an executor
//! written independently, changing neither.
//!
//! It exists so that what sits between a program and the machine is
//! written once, and reused with any driver on any executor whose
//! instruction sets fit. Without it, each such layer would be written into
//! every driver or into every executor, once per pair.
//!
//! The cases that need it:
//! - an error-correction code sends each logical qubit as several physical
//!   ones, and reads the physical readouts back as logical ones;
//! - a noise model adds faults to a simulator that has none, drawn from
//!   the seed and each shot's id;
//! - a decoder keeps each shot's syndromes from round to round, and puts
//!   its correction at the start of the next round;
//! - an error-correction adapter takes a second call while its first waits
//!   for a decoder, each under its own id;
//! - a profiler or a debugger watches the calls and passes them on
//!   unchanged.
//!
//! How Rust shapes it:
//! - **The executor below is an argument, not a field.**
//!   [`Adapter::submit`] borrows it for one invocation (`&mut impl
//!   Executor`), so the composition keeps owning both parts: it lends the
//!   adapter a view of the executor below that notes whether a shot's
//!   state may have changed there, and finishes each part itself, in order.
//! - **`submit` and `collect` return a `Poll`**, not a future, as
//!   [`Executor::submit`] does ([`Executor`] says why). So an adapter that
//!   leaves a call in flight keeps that call's progress itself, under its
//!   [`CallId`], and resumes from it at each collect: what an `async fn`
//!   would keep in its future.

use std::task::{Context, Poll};

use crate::{
    Batch, CallId, CallLimits, Executor, Features, InstructionSet, ProtocolError, Replies, Seed,
    ShotId,
};

/// A part between the driver or adapter above it and the executor below
/// it, which translates or watches the calls. Its [`submit`](Self::submit)
/// and [`collect`](Self::collect) run a call as [`Executor`]'s do, with the
/// executor below as one more argument.
///
/// An adapter must keep each of the [`Features`] the executor below
/// offers:
/// - [replay](Features::replay), as the grouping and interleaving rule of
///   [`Executor::submit`] says, which also says when an adapter that
///   reorders independent work keeps it;
/// - mid-shot readouts: a shot's state carries across calls.
///
/// For instance, a noise model that draws its noise from the shot's id and
/// seed keeps replay; one that draws it from the clock breaks it. The
/// composition relies on this rule: it checks the features a part requires
/// against the executor alone, and an unmet one names the executor.
///
/// **What an adapter sends below is fixed by what it receives; how it
/// schedules it is its own.** Given the same calls from above, the same
/// seed, the same readout values below at their program positions, and the
/// same statuses below:
/// - **Fixed:** each shot gets the same instructions below, with the same
///   operands, arguments and multiplicities. Each readout lands at its
///   program position, never in arrival order. Every dependency across
///   instructions and calls keeps its order: a correction follows the
///   measurement it takes as a `bit`; a frame passes to the next gadget;
///   two operations sharing a block below keep their order.
/// - **Free:** how independent work overlaps, is ordered or is grouped into
///   calls below, and how long it takes. The adapter decides what is
///   independent, from its operands below and these dependencies. That is
///   its own promise, shown by its own tests. It regroups and reorders
///   only as the grouping and interleaving rule of [`Executor::submit`]
///   allows.
///
/// Work that keeps a qubit protected while a decoder runs is the program's
/// own instructions, never a fill sent because a reply is late. An
/// adapter's [`end_shots`](Self::end_shots) may send several calls below.
/// Only a run's end may stop it part-way, since an end cannot wait for a
/// reply; the executor then holds a prefix of a valid schedule for that
/// shot: no dependency omitted, no instruction changed, no readout moved.
/// Every other shot gets all its instructions.
///
/// For instance, in an error correction whose patches wait on their
/// decoders:
/// - allowed: one patch's `S` sent before or after another patch's round;
/// - not allowed: a correction sent before the measurement it reads;
/// - not allowed: two blocks above that share a block below, sent as
///   independent work.
///
/// A wait on something outside the run (a decoder, a clock) may split a
/// call's own instructions into several calls below: the order law of
/// [`Executor::submit`] says what it compares such a call with.
/// Together with the grouping and interleaving rule, this rule makes that
/// law hold. However long the executor below takes, each wait outside the
/// run ending at the same point, it leaves whether a call replies
/// unchanged; only where calls in flight let timing decide (the order
/// law's exceptions) may the outcome differ. An adapter that breaks this
/// rule (what an adapter sends below: fixed, and free, ADAPT-1,
/// `docs/rules.md`) does not conform. No check sees it: the adapter's own
/// tests show it.
///
/// It is composed with the composition crate's `on` or `through`. Its
/// declarations (its instruction sets, its name, its required features, its
/// offered limits) stay the same while a composition holds it, as an
/// [`Executor`]'s do.
pub trait Adapter {
    /// The instruction set the part above sends to this adapter.
    type Above: InstructionSet;
    /// The instruction set this adapter sends to the executor below.
    type Below: InstructionSet;

    /// The instruction set this adapter accepts, given the set the executor
    /// below accepts.
    /// Each instruction of a checked batch it receives ([`Batch::checked`])
    /// is checked against it.
    ///
    /// **An adapter accepts only what it can send below** (FIT-2,
    /// `docs/rules.md`): for every instruction set `below` the executor
    /// below accepts, `self.sent_set(&self.accepted_set(below))` fits
    /// `below` ([`InstructionSet::fits`]). So a call this adapter accepts can
    /// always be sent on, and the parts run the same however they are
    /// grouped: a translation into three physical qubits per logical one
    /// accepts no more logical qubits than a third of those below. The
    /// composition's `on` checks this law before anything runs. If it does
    /// not hold, composing fails with an unmet requirement that names this
    /// adapter, the adapter or executor below it, and the broken law.
    fn accepted_set(&self, below: &Self::Below) -> Self::Above;

    /// The instruction set this adapter sends below, given the set it
    /// receives. The composition calls it on all this adapter accepts, to
    /// check FIT-2, and on what a driver composed through this adapter
    /// sends.
    ///
    /// **What an adapter sends grows with what it receives** (FIT-3): if `x`
    /// fits `y`, then `self.sent_set(&x)` fits `self.sent_set(&y)`.
    /// With FIT-2, whatever fits the instruction set this adapter accepts is
    /// sent as a set that fits below, so checking this adapter on all it
    /// accepts covers whatever the part above sends. The composition cannot
    /// check FIT-3, which holds over every pair of sets: the implementer
    /// checks it in the adapter's own tests.
    fn sent_set(&self, received: &Self::Above) -> Self::Below;

    /// Starts `call` through `below`, keeping each shot's id, as
    /// [`Executor::submit`] does, with the executor below as one more
    /// argument: it answers at once, appending the call's whole reply, or
    /// returns `Pending`, writing nothing, and the call is then collected
    /// under `id` with [`collect`](Self::collect). `id` names the call among
    /// those in flight through this adapter: one, unless its
    /// [`offered_limits`](Self::offered_limits) offer more, and the laws of
    /// [`Executor::submit`] hold for them. On `Pending`, it has kept what it
    /// needs of `call`: the caller may drop it at once.
    ///
    /// Below, it:
    /// - collects each call it submitted below and left `Pending` under its
    ///   id until `Ready`, and has no more calls in flight below than the
    ///   executor below takes (ADAPT-2);
    /// - passes the run's seed, as [`Executor::submit`] defines it: one
    ///   per run, determined by `seed`;
    /// - sends only shots of the calls it got (SHOT-3);
    /// - carries the check mark of each batch it rewrites onto the batches
    ///   it sends ([`Batch::with`]).
    ///
    /// An adapter whose instruction set above is the one below may pass
    /// `call` and `replies` straight to `below`: a reply is appended only by
    /// the invocation that returns `Ready`, so its own reply rule holds.
    ///
    /// # Errors
    ///
    /// It passes on a failure of the executor below: once a call below
    /// fails with an error that ends the run, it fails each of its calls
    /// not yet answered, a call answered below but not yet by the adapter
    /// included, and every later one until its `finish` (a failure below
    /// passes up, FAIL-4, `docs/rules.md`). A refusal or a
    /// mismatch below left no lasting effect, so the adapter may pass it on
    /// or recover from it. It refuses or returns a mismatch only while its
    /// call has left no lasting effect: none of its calls below may have
    /// left one, and none is still in flight. The checked composition makes
    /// the rest a failure: once a shot's state may have changed below
    /// since the call's submit, it turns any error of the adapter into a
    /// failure (an error once a shot's state may have changed below,
    /// FAIL-2).
    fn submit(
        &mut self,
        cx: &mut Context<'_>,
        id: CallId,
        call: &[Batch<'_, Self::Above>],
        seed: Seed,
        replies: &mut Replies<Self::Above>,
        below: &mut impl Executor<Set = Self::Below>,
    ) -> Poll<Result<(), ProtocolError>>;

    /// Collects the call in flight under `id`, as [`Executor::collect`]
    /// does: its progress below happens here. An adapter that sends a call
    /// as several calls below, one after another, submits the next one
    /// from here once the previous one is ready.
    fn collect(
        &mut self,
        cx: &mut Context<'_>,
        id: CallId,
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

    /// The limits this adapter offers above, given the limits `below`
    /// offered by the executor below ([`CallLimits`]). The default keeps
    /// the limit on a call's shots below, and offers one call in flight
    /// above, whatever the part below takes. It assumes that each call the
    /// adapter sends below holds no more shots than the call it is running,
    /// as a profiler's or a translating adapter's calls do; the protocol
    /// does not check it. Override it when the adapter sends a call's shots
    /// in several calls below (an adapter that splits each call to the
    /// limit below offers no limit above), or when it keeps the state of
    /// more than one call in flight, each by its [`CallId`].
    fn offered_limits(&self, below: CallLimits) -> CallLimits {
        CallLimits {
            max_calls_in_flight: CallLimits::default().max_calls_in_flight,
            ..below
        }
    }

    /// Releases the listed shots, here and below. It is called as
    /// [`Executor::end_shots`] is, and what it ends below, here or in `finish`,
    /// obeys the same rules (a debugger that reruns a shot ends it below again,
    /// after the rerun). The default forwards them below: override it when the
    /// adapter keeps a shot's state (a noise model continuing each shot's draws
    /// from call to call), answers shots without calling below, or sends a
    /// call's shots in several calls below, so that an error or the run's end
    /// may leave some unreached there; it then ends below only the shots its
    /// calls reached there. What it does below here (its ends, and its calls
    /// that complete here) does not count as a change below for a call in
    /// flight, since these shots belong to none: a pending call's refusal
    /// stays a refusal. A call it left pending below counts once it completes
    /// during a `collect`.
    fn end_shots(&mut self, shots: &[ShotId], below: &mut impl Executor<Set = Self::Below>) {
        below.end_shots(shots);
    }

    /// Ends the run, after its shots are ended and before the executor
    /// below finishes: releases what the run acquired, and forgets every
    /// call left pending, so that the next run starts with none. It may still
    /// end the shots it owes the executor below. The composition holding
    /// the adapter finishes the executor below after it, so a
    /// `below.finish()` made here is ignored. The default does nothing:
    /// override it when a run holds something until it ends, or when the
    /// adapter owes below the end of shots it held (a debugger stepping
    /// shots, when the run ends early).
    fn finish(&mut self, below: &mut impl Executor<Set = Self::Below>) {
        let _ = below;
    }
}
