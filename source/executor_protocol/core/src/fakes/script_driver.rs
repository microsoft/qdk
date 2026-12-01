//! A driver whose run is a closure, so a test writes its scenario's calls as
//! a caller would.
//!
//! Most tests of a composition or a run need a driver that makes the
//! exact calls a rule is about: shots of the test's choosing, a call after
//! a refusal, a call left pending. A script states them in a few lines,
//! where a driver per scenario would hide them in its own type.
//!
//! Also here: [`FakeScriptBelow`], what the script sees below it, and
//! [`run_script`] and [`run_once`], which compose and run a script.

use std::future::poll_fn;

use crate::{
    Batch, Driver, DriverExt, Executor, Features, InstructionSet, ProtocolError, Readout, Replies,
    Reply, Runner, Seed, ShotId, ShotSet,
};

/// What a test's script sees below its driver: the executor below, the
/// run's seed, and the replies it reuses across calls. A closure cannot be
/// generic over the executor below, so it holds it as a `dyn Executor`.
pub struct FakeScriptBelow<'c, S: InstructionSet> {
    /// The executor below the driver.
    executor: &'c mut dyn Executor<Set = S>,
    /// The run's seed, passed with every call.
    seed: Seed,
    /// Where each call's reply goes.
    replies: Replies<S>,
}

impl<'c, S: InstructionSet> FakeScriptBelow<'c, S> {
    /// `executor`, below a driver's run with `seed`.
    pub fn new(executor: &'c mut dyn Executor<Set = S>, seed: Seed) -> Self {
        Self {
            executor,
            seed,
            replies: Replies::default(),
        }
    }

    /// The run's seed.
    pub fn seed(&self) -> Seed {
        self.seed
    }

    /// The executor below, for a test that executes a call itself.
    pub fn executor(&mut self) -> &mut dyn Executor<Set = S> {
        &mut *self.executor
    }

    /// The readouts of `call`, executed until it is ready.
    pub async fn readouts_of(
        &mut self,
        call: &[Batch<'_, S>],
    ) -> Result<&[Readout<S>], ProtocolError> {
        Ok(self.reply_to(call).await?.readouts)
    }

    /// The reply to `call`, executed until it is ready, as a driver awaits
    /// a call (see [`Driver`]).
    pub async fn reply_to(&mut self, call: &[Batch<'_, S>]) -> Result<Reply<'_, S>, ProtocolError> {
        self.replies.clear();
        poll_fn(|cx| {
            self.executor
                .execute(cx, call, self.seed, &mut self.replies)
        })
        .await?;
        Ok(self.replies.reply())
    }

    /// Ends `shots` below.
    pub fn end_shots(&mut self, shots: &[ShotId]) {
        self.executor.end_shots(shots);
    }
}

/// A driver whose run is a closure on the executor below, taken as a
/// [`FakeScriptBelow`]: the run gives what the closure returns, as the
/// output of its one shot. The closure may send any shot ids, not only the
/// run's.
pub struct FakeScriptDriver<S: InstructionSet, F> {
    /// Its name, which a refusal of it names.
    name: &'static str,
    /// The set it sends.
    set: S,
    /// The features it requires of the executor.
    features: Features,
    /// The calls the run makes.
    body: F,
}

impl<S: InstructionSet, F> FakeScriptDriver<S, F> {
    /// Bound here, so that a closure written in the call takes its
    /// argument's type from it.
    pub fn new<T>(set: S, body: F) -> Self
    where
        F: AsyncFnMut(&mut FakeScriptBelow<'_, S>) -> Result<T, ProtocolError>,
    {
        Self {
            name: "FakeScriptDriver",
            set,
            features: Features::default(),
            body,
        }
    }

    /// The same script, named `name`.
    pub fn named(self, name: &'static str) -> Self {
        Self { name, ..self }
    }

    /// The same script, requiring `features` of the executor.
    pub fn requiring(self, features: Features) -> Self {
        Self { features, ..self }
    }
}

impl<S, T, F> Driver for FakeScriptDriver<S, F>
where
    S: InstructionSet,
    F: AsyncFnMut(&mut FakeScriptBelow<'_, S>) -> Result<T, ProtocolError>,
{
    type Set = S;
    type Output = T;

    fn name(&self) -> &str {
        self.name
    }

    fn sent_set(&self) -> &S {
        &self.set
    }

    fn required_features(&self) -> Features {
        self.features
    }

    async fn drive(
        &mut self,
        _: &[ShotId],
        seed: Seed,
        below: &mut impl Executor<Set = S>,
    ) -> Result<Vec<T>, ProtocolError> {
        let mut below = FakeScriptBelow::new(below, seed);
        (self.body)(&mut below).await.map(|output| vec![output])
    }
}

/// Composes a script sending what `executor` accepts on it, and runs it
/// once with `seed`, on this thread: what the script returns, or the
/// error that composing or running gave.
pub fn run_script<S, T>(
    executor: impl Executor<Set = S>,
    seed: Option<u64>,
    body: impl AsyncFnMut(&mut FakeScriptBelow<'_, S>) -> Result<T, ProtocolError>,
) -> Result<T, ProtocolError>
where
    S: InstructionSet + Clone,
{
    let set = executor.accepted_set().clone();
    let mut runner = FakeScriptDriver::new(set, body).on(executor)?;
    run_once(&mut runner, seed)
}

/// Runs a script's runner once with `seed`, on this thread.
pub fn run_once<T>(
    runner: &mut impl Runner<Output = T>,
    seed: Option<u64>,
) -> Result<T, ProtocolError> {
    let mut outputs = crate::block_on(runner.run(&ShotSet::ids([0]), seed))?;
    Ok(outputs.pop().expect("a script gives one output"))
}
