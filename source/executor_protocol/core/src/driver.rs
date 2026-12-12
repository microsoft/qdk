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
//! How Rust shapes it: **`drive` is async; `submit` and `collect` are
//! polls.** A driver
//! writes its loop as an `async` block, awaiting each call as straight-line
//! code, and the compiler turns it into a state machine. A method that
//! returns `impl Future` keeps its trait from being used as `dyn`, and its
//! future borrows the part until it ends. Neither matters for a driver: no
//! composition holds a `dyn Driver`, and nothing calls a driver again
//! while its `drive` runs. An executor is held as `dyn` to compose parts
//! chosen at run time, and takes several calls in flight, so its
//! [`submit`](crate::Executor::submit) returns a `Poll` instead
//! ([`Executor`](crate::Executor) says why).

use crate::{Executor, Features, InstructionSet, ProtocolError, Seed, ShotId};

/// The part at the top of a composition, which owns a run's loop: it
/// executes calls on the executor below and awaits their replies. Its
/// future runs on whichever thread polls it.
///
/// A driver awaits a call by submitting it, then collecting it until it is
/// ready ([`submit_and_collect`](crate::submit_and_collect)), then reads its
/// reply. A memory experiment of error correction, for instance, sends one
/// round of syndrome measurements per call, and awaits each round before
/// it sends the next: an adapter below, the decoder, reads the round's
/// syndrome, and puts its correction at the start of the next round. It
/// awaits each round as follows, keeping its replies across calls:
///
/// ```ignore
/// self.replies.clear();
/// submit_and_collect(
///     below,
///     CallId::default(),
///     &call,
///     seed,
///     &mut self.replies,
/// )
/// .await?;
/// let reply = self.replies.reply();
/// ```
///
/// Emptying the replies first leaves only this call's reply, as an
/// executor appends to them. A driver with several calls in flight calls
/// [`Executor::submit`] and [`Executor::collect`] itself.
///
/// A driver is composed once, on top, with the composition crate's `on` or
/// `through`, into the [`Runner`](crate::Runner)
/// that runs it for each shot set and seed. Its declarations (its
/// instruction set, its name, its required features) stay the same while a
/// composition holds it, as an [`Executor`]'s do.
///
/// A call holding more shots than the executor below takes in one call
/// ([`CallLimits`](crate::CallLimits)) is refused before it reaches the
/// executor, naming this driver, unless an adapter between them offers a
/// limit of its own, which it then keeps
/// ([`Adapter::offered_limits`](crate::Adapter::offered_limits)).
pub trait Driver: Sized {
    /// The instruction set this driver sends.
    type Set: InstructionSet;
    /// One shot's output.
    type Output;

    /// The instruction set it sends below. Composing it on an adapter or an
    /// executor is refused when this set does not fit the set that part
    /// accepts ([`InstructionSet::fits`]), naming this driver and that part.
    fn sent_set(&self) -> &Self::Set;

    /// Runs `shots` on `below`, and gives one output per shot, in the order
    /// of `shots`. `shots` is the run's [`ShotSet`](crate::ShotSet) (never
    /// empty, no shot twice) as a slice, the form a
    /// [`Batch`](crate::Batch) takes. It sends below only shots of
    /// `shots` (a run's shots and its seed, SHOT-3, `docs/rules.md`): the
    /// executor below keeps each shot's state by its id, so a shot of the
    /// driver's own could share its id with another live shot, and mix
    /// their states.
    ///
    /// A run with a fixed seed requires the executor below to replay, so a
    /// shot's readouts depend on the run's `seed` and its id alone. A
    /// driver keeps this for its outputs: it derives each shot's output
    /// from that shot's readouts, and draws any randomness of its own from
    /// `seed` and the shot's id, for instance with
    /// [`Seed::shot`](crate::Seed::shot). Then a shot gives the same output
    /// in any run with the same seed. It passes below the run's seed, as
    /// [`Executor::submit`] defines it: one per run, determined by `seed`.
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
}
