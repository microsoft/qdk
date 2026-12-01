//! The executor role, which runs the instructions: a simulator, a device.
//!
//! It exists so that drivers and adapters run on any executor: they see
//! the composition below them as one executor, through this one role. An
//! executor's implementer writes only the execution; the protocol's work
//! at its join is written once, in the composition. Without it, each
//! driver would be written against one simulator's or device's API.
//!
//! The cases that need it:
//! - a GPU simulator runs many shots in one pass, so it takes many shots
//!   in one call;
//! - a quantum computer reached through a cloud service replies later,
//!   and takes at most a set number of shots in one job;
//! - an adapter on an executor is an executor too, so a driver runs through
//!   error correction as it runs on the bare simulator.
//!
//! The rest of the file:
//! - [`Capabilities`] and [`CallLimits`], what an executor offers
//!   ([`capabilities`]);
//! - `Executor` for `Box<E>`, a composition chosen at run time, and for
//!   `&mut E`, so a driver or an adapter composes on the executor it
//!   receives as `below`.
//!
//! How Rust shapes it: **`execute` returns a `Poll`**, not a future, so
//! that `Box<dyn Executor<Set = S>>` is an executor ([`Executor`] says
//! why).

mod capabilities;

pub use capabilities::{CallLimits, Capabilities};

use std::task::{Context, Poll};

use crate::composition::Token;
use crate::composition::{ExecutorComposition, ExecutorLast};
use crate::{Batch, InstructionSet, ProtocolError, Replies, Seed, ShotId};

/// The part a composition ends with, which runs the calls; and what a driver
/// or an adapter calls below it, whatever lies there (`adapter.on(executor)`
/// is an executor too).
///
/// A call follows Rust's async contract, that of
/// [`Future::poll`](std::future::Future#runtime-characteristics). An
/// executor that replies at once appends its reply and returns `Ready`. One
/// that replies later keeps `cx`'s waker, returns `Pending`, and wakes the
/// waker once the reply is in. It keeps the waker before it last checks for
/// the reply, so that a reply arriving in between still wakes the caller.
/// So any async runtime can drive a run; [`execute`](Self::execute) says
/// what the caller does.
///
/// Polling lets the caller's thread do other work while an executor has
/// not replied, which these cases need:
/// - a device takes time per call: while it works, the host prepares the
///   next call's input rather than block its thread, so the device stays
///   busy;
/// - many runs share one thread, each waiting on a device, with no thread
///   per run;
/// - a part that cannot cross threads (one holding an `Rc`) composes as
///   is: no part needs `Send`, since no part is moved to another thread.
///
/// `execute` is a method that returns [`Poll`], not an `async fn`, so that
/// `Box<dyn Executor<Set = S>>` is an executor: a user can compose parts
/// chosen at run time. A trait with an `async fn`
/// cannot be used as `dyn`.
///
/// `execute` appends its reply to `replies`, which the caller owns, rather
/// than returning it:
/// - the caller reuses the same storage on every call, so a run does not
///   allocate a reply per call;
/// - a call left `Pending` keeps what it has written, and resumes into the
///   same storage;
/// - the composition counts each reply as it is appended.
///
/// What an executor declares (its set, its capabilities, its name) stays
/// the same while a composed value holds it: the composition reads some
/// declarations once, when composed (an executor's capabilities, an
/// adapter's name and accepted set), and others at each call or error.
/// Changing one needs a new composition. Adapters and drivers declare under
/// the same rule.
pub trait Executor {
    /// The instruction set it runs, one per executor type.
    type Set: InstructionSet;

    /// The set it runs. When composed, the set the part above sends must fit
    /// it ([`InstructionSet::fits`]); each instruction of a checked batch is
    /// checked against it.
    fn accepted_set(&self) -> &Self::Set;

    /// Runs `call` and appends its reply to `replies`: each shot's
    /// readouts and, when the set reports them, its status.
    ///
    /// A caller makes one call at a time, in four steps:
    /// 1. It empties `replies`, since `execute` appends to them.
    /// 2. It calls `execute(cx, &call, seed, &mut replies)`.
    /// 3. On `Pending`, the executor has kept `cx`'s waker. The caller
    ///    waits until the waker is woken, then repeats step 2 with the same
    ///    `call`, `seed` and `replies`.
    /// 4. On `Ready(Ok(()))`, `replies.reply()` holds the call's reply, and
    ///    the caller may make its next call. On `Ready(Err(error))`, the
    ///    call got no reply (see Errors).
    ///
    /// To run more at once, a caller puts more shots in one call, or runs
    /// several compositions at once, each with its own executor (several
    /// streams sharing one device).
    ///
    /// A shot runs its batches in the call's order, and each batch's
    /// instructions in their order; different shots may run in any order,
    /// in parallel included.
    ///
    /// `seed` is the run's seed, the same on every call of the run: an
    /// executor that replays draws each shot's randomness from
    /// [`Seed::shot`], so a shot draws the same in any run with that seed,
    /// whatever calls its batches come in.
    ///
    /// A call never holds more shots than the executor's [`CallLimits`]
    /// allow: the composition refuses a larger one before it reaches the
    /// executor. The executor checks every other limit it has
    /// (instructions, qubits, memory) before running anything. A call's
    /// counts of shots and of readouts fit in `usize`, as
    /// [`InstructionSet::readouts`] says.
    ///
    /// A resource the run needs (a device, a connection) is acquired here,
    /// at the first call that needs it.
    ///
    /// # Errors
    ///
    /// - A refusal ([`ProtocolError::refused`]) leaves every shot as it was
    ///   before the call (at its first `execute`, or after a `Pending`). A
    ///   busy device refuses, to retry later. A call beyond one of the
    ///   executor's own limits is refused with
    ///   [`Retry::Never`](crate::Retry::Never), naming the limit.
    /// - A failure ends the run; a refusal or a mismatch does not
    ///   ([`ProtocolError::ends_the_run`]). No call follows a failure until
    ///   `finish`, so an executor need not keep its failure.
    /// - Once a shot's state may have changed below an adapter during a
    ///   call (a call below it was answered or failed, or shots below it
    ///   were ended), the composition
    ///   makes the call's error a failure as it leaves that adapter. An
    ///   executor's own error reaches the part above it as the executor
    ///   gave it.
    /// - After an error, `replies` may hold part of the call's reply: clear
    ///   them before calling again.
    ///
    /// The executor composition, not the executor, checks that calls
    /// come one at a time, for a call holding a checked batch:
    ///
    /// - Another call made while one is pending is refused for good
    ///   ([`Retry::Never`](crate::Retry::Never)), naming the part that
    ///   received it, even once the pending call changed a shot's state.
    ///   The pending
    ///   call stays pending, and completes when called again unchanged.
    /// - Calls are told apart by their counts of batches and of shots.
    ///   Another call of the same counts is taken for the pending one, with
    ///   an unspecified but safe outcome (`docs/checks.md`).
    /// - A pending call called again on `replies` holding less than when it
    ///   was left pending fails, as what they held is lost. An adapter that
    ///   sends replies of its own below checks its caller's at its own join.
    fn execute(
        &mut self,
        cx: &mut Context<'_>,
        call: &[Batch<'_, Self::Set>],
        seed: Seed,
        replies: &mut Replies<Self::Set>,
    ) -> Poll<Result<(), ProtocolError>>;

    /// Names the executor in every error and unmet requirement at its join.
    /// The default is its type's name, without its path or parameters;
    /// override it to tell instances apart (two devices of one type, by
    /// their ids).
    fn name(&self) -> &str {
        crate::default_name::of::<Self>()
    }

    /// What it offers the driver and adapters above it: its features and its
    /// limit on a call's shots. Read when the parts are composed, and when a
    /// run's seed is fixed. The default has no feature and no limit; override
    /// it when the executor replays (a simulator drawing each shot from its
    /// seed), keeps each shot's state across calls (offering mid-shot
    /// readouts), or limits calls (a device taking so many shots per job).
    fn capabilities(&self) -> Capabilities {
        Capabilities::default()
    }

    /// Releases the listed shots. It may be called several times in a run,
    /// each time only with shots that a call of the run reached or was
    /// pending on since they were last ended. It may come while a call is
    /// pending, when the run ends with that call left pending (the run was
    /// cancelled, or its driver dropped the future awaiting the call): that
    /// call is then abandoned, and `finish` follows.
    ///
    /// The default does nothing: override it when the executor keeps a
    /// shot's state across calls (to offer
    /// [`mid_shot_readouts`](crate::Features::mid_shot_readouts)), or stands
    /// for an executor elsewhere (over a network, in another process), to
    /// which it passes the end on.
    fn end_shots(&mut self, shots: &[ShotId]) {
        let _ = shots;
    }

    /// Ends the run, after its shots are ended: releases what the run
    /// acquired, and forgets a call left pending, so that the next run
    /// starts with none. It must not clear another run's shot state on a
    /// shared device. The default does nothing: override it when a run holds
    /// something until it ends (a device, a connection, memory, a pending
    /// call).
    ///
    /// The composition calls it when the run ends, on each part from the top
    /// down. A driver's or an adapter's own call on the executor below it
    /// (`below.finish()`) is ignored: the composition finishes that executor
    /// after the part, once.
    fn finish(&mut self) {}

    /// This executor as an executor composition, the form `on` composes on.
    ///
    /// It exists so that `on` takes any executor, a plain one or a
    /// composition, and treats each as its kind needs:
    /// - a plain executor becomes the executor last of its composition;
    /// - an executor composition returns itself, so that its parts stay
    ///   visible to the composition checks and its errors name them;
    /// - a boxed or borrowed executor hides what it holds, so it becomes an
    ///   executor last too.
    ///
    /// How Rust shapes it: **the case is chosen at compile time, by the
    /// type.** Stable Rust cannot give one generic `impl` a special case for
    /// some types (specialisation), so the choice is a method with a
    /// default. The default wraps the executor in an `ExecutorLast`; each
    /// composition type overrides it to return itself. A call to it
    /// resolves to the version of the executor's type when compiled, with
    /// no test at run time. The `impl ExecutorComposition` return lets each
    /// version return its own concrete type, which `on` then nests in its
    /// own. `Self: Sized` keeps the method out of `dyn Executor`, which
    /// that `impl` return would otherwise rule out.
    ///
    /// Hidden and sealed: [`Token`] says why.
    #[doc(hidden)]
    fn into_executor_composition(self, _: Token) -> impl ExecutorComposition<Self::Set>
    where
        Self: Sized,
    {
        ExecutorLast::new(self)
    }
}

/// A composition chosen at run time: `Box<dyn Executor<Set = S>>` is an
/// executor, at the cost of one more call through its vtable.
impl<E: Executor + ?Sized> Executor for Box<E> {
    type Set = E::Set;

    fn accepted_set(&self) -> &Self::Set {
        (**self).accepted_set()
    }

    #[inline]
    fn execute(
        &mut self,
        cx: &mut Context<'_>,
        call: &[Batch<'_, Self::Set>],
        seed: Seed,
        replies: &mut Replies<Self::Set>,
    ) -> Poll<Result<(), ProtocolError>> {
        (**self).execute(cx, call, seed, replies)
    }

    fn name(&self) -> &str {
        (**self).name()
    }

    fn capabilities(&self) -> Capabilities {
        (**self).capabilities()
    }

    fn end_shots(&mut self, shots: &[ShotId]) {
        (**self).end_shots(shots);
    }

    fn finish(&mut self) {
        (**self).finish();
    }
}

/// A borrowed executor is an executor, so a driver or an adapter can
/// compose on the executor it receives as `below`.
impl<E: Executor + ?Sized> Executor for &mut E {
    type Set = E::Set;

    fn accepted_set(&self) -> &Self::Set {
        (**self).accepted_set()
    }

    #[inline]
    fn execute(
        &mut self,
        cx: &mut Context<'_>,
        call: &[Batch<'_, Self::Set>],
        seed: Seed,
        replies: &mut Replies<Self::Set>,
    ) -> Poll<Result<(), ProtocolError>> {
        (**self).execute(cx, call, seed, replies)
    }

    fn name(&self) -> &str {
        (**self).name()
    }

    fn capabilities(&self) -> Capabilities {
        (**self).capabilities()
    }

    fn end_shots(&mut self, shots: &[ShotId]) {
        (**self).end_shots(shots);
    }

    fn finish(&mut self) {
        (**self).finish();
    }
}

#[cfg(test)]
mod tests;
