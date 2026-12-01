//! The driver role: a program's control (sampling shots, branching on
//! readouts), written once to run through any adapters on any executor.
//!
//! It exists so that a program's control is written apart from what runs
//! it: the same driver runs on a simulator while it is developed and on a
//! device once it is ready, with or without error correction between.
//! Without it, each program would be written against one executor.
//!
//! The cases that need it:
//! - a sampler sends a program's shots in one call and reads their
//!   readouts;
//! - an interpreter runs a shot's next instructions only once it has read
//!   the shot's readouts (classical feedback);
//! - a memory experiment of error correction sends one round of syndrome
//!   measurements per call, and awaits each round before the next;
//! - a debugger steps a shot across calls, and reruns it.
//!
//! How Rust shapes it: **`drive` is async; `execute` is a poll.** A driver
//! writes its loop as an `async` block, awaiting each call as straight-line
//! code, and the compiler turns it into a state machine. A method that
//! returns `impl Future` keeps its trait from being used as `dyn`; no
//! composition holds a `dyn Driver`, so `drive` can be async. An executor
//! is held as `dyn` to compose parts chosen at run time, so its
//! [`execute`](crate::Executor::execute) returns a `Poll` instead.

use crate::composition::Token;
use crate::composition::{ExecutorComposition, TerminalComposition};
use crate::{Executor, Features, InstructionSet, ProtocolError, Runner, Seed, ShotId};

/// The part at the top of a composition, which owns a run's loop: it
/// executes calls on the executor below and awaits their replies. Its
/// future runs on whichever thread polls it.
///
/// A driver awaits a call by executing it until it is ready, then reads its
/// reply. A memory experiment of error correction, for instance, sends one
/// round of syndrome measurements per call, and awaits each round before
/// it sends the next: an adapter below, the decoder, reads the round's
/// syndrome, and puts its correction at the start of the next round. It
/// awaits each round as follows, keeping its replies across calls:
///
/// ```ignore
/// self.replies.clear();
/// poll_fn(|cx| below.execute(cx, &call, seed, &mut self.replies)).await?;
/// let reply = self.replies.reply();
/// ```
///
/// Emptying the replies first leaves only this call's reply, as an
/// executor appends to them. A driver that stops awaiting a call before it
/// is ready, and takes it up later, executes it again with the same call,
/// seed and replies, as they are; [`Executor::execute`] says what the
/// executor allows meanwhile.
///
/// A driver is composed once, on top, with
/// [`DriverExt::on`](crate::DriverExt::on) or
/// [`DriverExt::through`](crate::DriverExt::through), into the [`Runner`]
/// that runs it for each set of shots and seed. Its declarations (its set,
/// its name, its required features) stay the same while a composition
/// holds it, as an [`Executor`]'s do.
///
/// A call holding more shots than the executor below takes in one call
/// ([`CallLimits`](crate::CallLimits)) is refused before it reaches the
/// executor, naming this driver, unless an adapter between them offers a
/// limit of its own, which it then keeps
/// ([`Adapter::offered_limits`](crate::Adapter::offered_limits)).
pub trait Driver: Sized {
    /// The set this driver sends.
    type Set: InstructionSet;
    /// One shot's output.
    type Output;

    /// The set it sends below. Composing it on an adapter or an executor is
    /// refused when this set does not fit the set that part accepts
    /// ([`InstructionSet::fits`]), naming this driver and that part.
    fn sent_set(&self) -> &Self::Set;

    /// Runs `shots` on `below`, and gives one output per shot, in the order
    /// of `shots`. `shots` is the run's [`ShotSet`](crate::ShotSet) (never
    /// empty, no shot twice) as a slice, the form a
    /// [`Batch`](crate::Batch) takes.
    ///
    /// A run with a fixed seed requires the executor below to replay, so a
    /// shot's readouts depend on the run's `seed` and its id alone. A
    /// driver keeps this for its outputs: it derives each shot's output
    /// from that shot's readouts, and draws any randomness of its own from
    /// [`Seed::shot`](crate::Seed::shot). Then a shot gives the same output
    /// in any run with the same seed.
    ///
    /// A driver composed through adapters is a driver
    /// ([`DriverExt::through`](crate::DriverExt::through)), so a driver can
    /// drive `below` through adapters of its own:
    /// `driver.through(adapter).drive(shots, seed, below)`. It awaits that
    /// `drive` to the end: dropped midway, that `drive` ends its shots
    /// through the adapters while one of its calls is still pending below,
    /// which an executor allows only when the run ends
    /// ([`Executor::end_shots`]).
    ///
    /// The run finishes `below` when it ends, so a `below.finish()` made
    /// here is ignored.
    ///
    /// # Errors
    ///
    /// The errors of the executor below, passed on, or its own. The run
    /// names the driver in an error that names no part; an error from below
    /// keeps the part it names.
    fn drive(
        &mut self,
        shots: &[ShotId],
        seed: Seed,
        below: &mut impl Executor<Set = Self::Set>,
    ) -> impl Future<Output = Result<Vec<Self::Output>, ProtocolError>>;

    /// Names the driver in every error and unmet requirement at its join.
    /// The default is its type's name, without its path or parameters;
    /// override it to tell instances apart (two samplers of one type, by
    /// the programs they run).
    fn name(&self) -> &str {
        crate::default_name::of::<Self>()
    }

    /// The features it requires of the executor below. Composing is refused
    /// when the executor lacks one, naming this driver and the executor.
    /// The default requires none: override it when the driver needs replay
    /// or mid-shot readouts (a debugger that reruns a shot it steps across
    /// calls needs both).
    fn required_features(&self) -> Features {
        Features::default()
    }

    /// This driver as a runner on `below`: the terminal composition. A
    /// driver composition overrides it to put its driver on its adapter,
    /// each on its own join. Hidden and sealed: [`Token`] says why.
    #[doc(hidden)]
    fn runner_on<C: ExecutorComposition<Self::Set>>(
        self,
        _: Token,
        below: C,
    ) -> Result<impl Runner<Output = Self::Output>, ProtocolError> {
        TerminalComposition::compose(self, below)
    }
}

#[cfg(test)]
mod tests;
