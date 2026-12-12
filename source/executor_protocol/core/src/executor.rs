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
//! - a device that queues several jobs takes a call while earlier ones
//!   wait;
//! - an adapter on an executor is an executor too, so a driver runs through
//!   error correction as it runs on the bare simulator.
//!
//! The rest of the file:
//! - [`Capabilities`] and [`CallLimits`], what an executor offers
//!   ([`capabilities`]);
//! - `Executor` for `Box<E>`, a composition chosen at run time, and for
//!   `&mut E`, so a driver or an adapter composes on the executor it
//!   receives as `below`;
//! - [`submit_and_collect()`], which awaits one call.
//!
//! How Rust shapes it: **`submit` and `collect` return a `Poll`**, not a
//! future, so that `Box<dyn Executor<Set = S>>` is an executor, and a
//! caller holds several calls in flight on one executor ([`Executor`] says
//! why).

mod capabilities;
mod submit_and_collect;

pub use capabilities::{CallLimits, Capabilities};
pub use submit_and_collect::submit_and_collect;

use std::task::{Context, Poll};

use crate::{Batch, CallId, InstructionSet, ProtocolError, Replies, Seed, ShotId};

/// The part a composition ends with, which runs the calls; and what a driver
/// or an adapter calls below it, whatever lies there (`adapter.on(executor)`
/// is an executor too).
///
/// The rules an executor keeps are stated in full in `docs/rules.md`, each
/// with the situation it governs, why it holds and what it leaves free. The
/// docs here say what each method does, and cite those rules by id, as in
/// "the order law (ORDER-1)".
///
/// A call is a [`submit`](Self::submit), which passes the call once, then
/// [`collect`](Self::collect)s under the call's id until it is ready. Each
/// follows Rust's async contract, that of
/// [`Future::poll`](std::future::Future#runtime-characteristics). An
/// executor that replies at once appends its reply at the submit and
/// returns `Ready`: no collect follows, and it copies nothing of the call.
/// One that replies later keeps what it needs of the call and `cx`'s waker,
/// returns `Pending`, and wakes the waker once the reply is in. It keeps
/// the waker before it last checks for the reply, so that a reply arriving
/// in between still wakes the caller. So any async runtime can drive a
/// run.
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
/// `submit` and `collect` return [`Poll`]; neither is an `async fn`:
/// - so that `Box<dyn Executor<Set = S>>` is an executor: a user can
///   compose parts chosen at run time. A trait with an `async fn` cannot be
///   used as `dyn`;
/// - so that a caller can hold several calls in flight on one executor,
///   each under its [`CallId`]. An `async fn`'s future borrows the executor
///   (`&mut self`) until its call replies, so no second call could start
///   meanwhile.
///
/// The invocation that returns `Ready` appends the reply to `replies`,
/// which the caller owns, rather than returning it:
/// - the caller reuses the same storage on every call, so a run does not
///   allocate a reply per call;
/// - the checked composition counts each reply as it is appended.
///
/// What an executor declares (its instruction set, its capabilities, its
/// name) stays the same while a composition holds it; another declaration
/// needs another composition (FIT-5).
pub trait Executor {
    /// The instruction set it runs, one per executor type.
    type Set: InstructionSet;

    /// The instruction set it runs. When composed, the set the part above
    /// sends must equal it (the set at a join, FIT-1); each instruction of
    /// a checked batch is checked against it (CALL-2).
    fn accepted_set(&self) -> &Self::Set;

    /// Starts `call` under `id`. It either answers at once, appending the
    /// call's whole reply to `replies` and returning `Ready`, or leaves the
    /// call in flight, returning `Pending` and writing nothing; the caller
    /// then [`collect`](Self::collect)s it under `id` until `Ready`. A
    /// reply is each shot's readouts and, when the instruction set reports
    /// them, its status, batch by batch, then shot by shot (a reply's
    /// order, CALL-3).
    ///
    /// # Making a call
    ///
    /// 1. The caller passes `replies` with any content: the executor
    ///    appends to them, so a caller wanting only this call's reply
    ///    empties them first.
    /// 2. It calls `submit(cx, id, &call, seed, &mut replies)`, `id` naming
    ///    the call among those it has in flight (calls in flight, CALL-7).
    ///    The call is borrowed for this invocation alone: on `Pending`, the
    ///    executor has kept what it needs of it, so the caller may drop or
    ///    reuse it at once.
    /// 3. On `Pending`, the executor has kept `cx`'s waker (wakes, CALL-8).
    ///    The caller waits for a wake, then collects under `id`, into any
    ///    `replies` it likes.
    /// 4. On `Ready(Ok(()))`, the reply was appended by that invocation. On
    ///    `Ready(Err(error))`, the call got no reply (see Errors). Either
    ///    way, the call is over and its id is free again.
    ///
    /// [`submit_and_collect`](crate::submit_and_collect) does these steps
    /// for a caller awaiting one call. A call with no batch is allowed: it
    /// changes no shot and replies empty.
    ///
    /// # The rules a call keeps
    ///
    /// - **Each shot's state is its own** (SHOT-2): a call changes no shot
    ///   outside its batches, and a shot starts afresh in each run. With
    ///   [`mid_shot_readouts`](crate::Features::mid_shot_readouts), a shot's
    ///   state carries from one call of its run to the next.
    /// - **Calls in flight** (CALL-7): a call is in flight from a submit
    ///   that returned `Pending` until the invocation that returns `Ready`.
    ///   A caller has at most
    ///   [`max_calls_in_flight`](CallLimits::max_calls_in_flight) calls in
    ///   flight, each under its own id, and collects only ids in flight. A
    ///   caller with one call at a time passes `CallId::default()`.
    /// - **A reply is appended whole, by the invocation that returns
    ///   `Ready`** (CALL-7): an invocation that returns `Pending` leaves
    ///   `replies` untouched.
    /// - **The order law** (ORDER-1): each shot's result is as if the calls
    ///   in flight ran one after another, in the order of their submits;
    ///   their replies may complete in any order. A change below an adapter
    ///   and timing are its exceptions; a failure ends it (a failed part
    ///   fails every later call into it, FAIL-3).
    /// - **The grouping and interleaving rule** (ORDER-2): however a shot's
    ///   instructions are cut into calls, and calls on different shots
    ///   interleave, the executor answers as it would one call after
    ///   another, but for a limit on the call as sent and the order law's
    ///   exceptions.
    /// - **The seed** (SHOT-3): one per run, the same on every call,
    ///   determined by the run's seed. An executor that replays
    ///   ([`Features::replay`](crate::Features::replay)) draws from it and
    ///   the shot's id, for instance with [`Seed::shot`].
    /// - **The limit on shots** (CALL-1): a call never holds more shots than
    ///   the executor's [`CallLimits`] allow; the checked composition
    ///   refuses a larger one before it reaches the executor.
    ///
    /// # Errors
    ///
    /// - A refusal ([`ProtocolError::refused`]) or a mismatch
    ///   ([`ProtocolError::mismatch`]), from the submit or from a collect,
    ///   means the call left no lasting effect (FAIL-1). A busy device
    ///   refuses, to retry later. A call beyond one of the executor's own
    ///   limits is refused with [`Retry::Never`](crate::Retry::Never).
    /// - A failure ends the run ([`ProtocolError::ends_the_run`]). The
    ///   checked composition keeps it at the join into the part that
    ///   failed, so no later call reaches that part (a failed part fails
    ///   every later call into it, FAIL-3).
    /// - Through an adapter, once a shot's state may have changed below,
    ///   the checked composition turns a refusal or a mismatch into a
    ///   failure (FAIL-2).
    /// - After an error, `replies` may hold part of the call's reply: clear
    ///   them before calling again.
    fn submit(
        &mut self,
        cx: &mut Context<'_>,
        id: CallId,
        call: &[Batch<'_, Self::Set>],
        seed: Seed,
        replies: &mut Replies<Self::Set>,
    ) -> Poll<Result<(), ProtocolError>>;

    /// Collects the call in flight under `id`: `Ready` with its reply
    /// appended to `replies`, or with its error; or `Pending`, writing
    /// nothing and keeping `cx`'s waker (CALL-8). Called only for an id
    /// whose submit returned `Pending`, and not yet `Ready` (CALL-7).
    ///
    /// A collect is the call's progress, not only its retrieval: an
    /// executor that waits on something outside the run checks it here,
    /// and an adapter sends its next call below from here.
    fn collect(
        &mut self,
        cx: &mut Context<'_>,
        id: CallId,
        replies: &mut Replies<Self::Set>,
    ) -> Poll<Result<(), ProtocolError>>;

    /// Names the executor in every error and unmet requirement at its join.
    /// The default is its type's name, without its path or parameters;
    /// override it to tell instances apart (two devices of one type, by
    /// their ids).
    fn name(&self) -> &str {
        crate::default_name::of::<Self>()
    }

    /// What it offers the driver and adapters above it: its features, its
    /// limit on a call's shots and its calls in flight. The protocol reads
    /// it ahead of the calls, so it stays the same while composed (FIT-5);
    /// an adapter above may also read it during a call. The default has no
    /// feature, no limit on shots and one
    /// call in flight; override it when the executor replays (a simulator
    /// drawing each shot from its seed), keeps each shot's state across
    /// calls (offering mid-shot readouts), limits calls (a device taking so
    /// many shots per job), or takes a call while others wait (a device
    /// that queues jobs).
    fn capabilities(&self) -> Capabilities {
        Capabilities::default()
    }

    /// Releases the listed shots' state (ends of shots, SHOT-1). Shots end
    /// during a run, when a driver (or an adapter, for its shots below) is
    /// done with them, and at the run's end, when the composition ends
    /// every shot still live, whatever ended the run. It may be called
    /// several times in a run, each time only with shots a call of the run
    /// reached since they last ended. During a run, it lists no shot a call
    /// in flight holds; an executor may rely on that. When a run ends with
    /// calls left pending, it may list their shots: those calls are then
    /// abandoned, and `finish` follows.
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
    /// acquired, and forgets every call left pending, so that the next run
    /// starts with none (SHOT-1). Runs sharing a device do not see each
    /// other's state, in `finish` too (SHOT-2). The default does nothing:
    /// override it when a run holds something until it ends (a device, a
    /// connection, memory, pending calls).
    ///
    /// The composition calls it once on each part, from the top down; a
    /// part's own `below.finish()` is ignored.
    fn finish(&mut self) {}
}

/// A composition chosen at run time: `Box<dyn Executor<Set = S>>` is an
/// executor, at the cost of one more call through its vtable.
impl<E: Executor + ?Sized> Executor for Box<E> {
    type Set = E::Set;

    fn accepted_set(&self) -> &Self::Set {
        (**self).accepted_set()
    }

    #[inline]
    fn submit(
        &mut self,
        cx: &mut Context<'_>,
        id: CallId,
        call: &[Batch<'_, Self::Set>],
        seed: Seed,
        replies: &mut Replies<Self::Set>,
    ) -> Poll<Result<(), ProtocolError>> {
        (**self).submit(cx, id, call, seed, replies)
    }

    #[inline]
    fn collect(
        &mut self,
        cx: &mut Context<'_>,
        id: CallId,
        replies: &mut Replies<Self::Set>,
    ) -> Poll<Result<(), ProtocolError>> {
        (**self).collect(cx, id, replies)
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
    fn submit(
        &mut self,
        cx: &mut Context<'_>,
        id: CallId,
        call: &[Batch<'_, Self::Set>],
        seed: Seed,
        replies: &mut Replies<Self::Set>,
    ) -> Poll<Result<(), ProtocolError>> {
        (**self).submit(cx, id, call, seed, replies)
    }

    #[inline]
    fn collect(
        &mut self,
        cx: &mut Context<'_>,
        id: CallId,
        replies: &mut Replies<Self::Set>,
    ) -> Poll<Result<(), ProtocolError>> {
        (**self).collect(cx, id, replies)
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
