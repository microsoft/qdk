//! A driver composition: a driver composed through an adapter, as one
//! driver.
//!
//! It lets a driver and adapters be grouped as one driver before the
//! executor below is known (a composition cut across a process boundary,
//! each half composed on its own side, say): whatever takes one driver then
//! takes the group.
//!
//! It is what [`DriverExt::through`](crate::DriverExt::through) returns;
//! users see only an `impl Driver`. Making it checks nothing
//! ([`DriverExt::through`](crate::DriverExt::through) says why).

use std::sync::OnceLock;

use crate::composition::Token;
use crate::composition::{
    AdapterCallState, AdapterExecutorCompositionMut, ExecutorComposition, RunEndingExecutor,
    pair_name,
};
use crate::{Adapter, Driver, Executor, Features, ProtocolError, Runner, Seed, ShotId};

/// `driver` sending through `adapter`, as one driver. Composed on an
/// executor, it is the driver on the adapter's own join
/// ([`Driver::runner_on`]). Driven on an executor (a driver's `below`, say),
/// it runs the driver on the adapter on that executor, as an
/// [`AdapterExecutorCompositionMut`], which checks each checked call
/// against the set the adapter accepts on that executor. The drive runs
/// as a run does: a failure is given to every later call, which reaches
/// nothing, and the drive ends with the shots ended through the adapter,
/// then the adapter's `finish`.
pub(crate) struct DriverComposition<D: Driver, A: Adapter<Above = D::Set>> {
    /// The driver on top.
    driver: D,
    /// The adapter below it.
    adapter: A,
    /// The adapter's name, which its errors carry.
    adapter_name: String,
    /// What the adapter sends given what the driver sends.
    sent_set: A::Below,
    /// Both names, built when first asked.
    name: OnceLock<String>,
}

impl<D: Driver, A: Adapter<Above = D::Set>> DriverComposition<D, A> {
    /// `driver` sending through `adapter`.
    pub(crate) fn new(driver: D, adapter: A) -> Self {
        Self {
            sent_set: adapter.sent_set(driver.sent_set()),
            adapter_name: adapter.name().to_owned(),
            driver,
            adapter,
            name: OnceLock::new(),
        }
    }
}

impl<D: Driver, A: Adapter<Above = D::Set>> Driver for DriverComposition<D, A> {
    type Set = A::Below;
    type Output = D::Output;

    fn sent_set(&self) -> &A::Below {
        &self.sent_set
    }

    async fn drive(
        &mut self,
        shots: &[ShotId],
        seed: Seed,
        below: &mut impl Executor<Set = A::Below>,
    ) -> Result<Vec<D::Output>, ProtocolError> {
        // The set a checked call to the adapter is checked against.
        let accepted = self.adapter.accepted_set(below.accepted_set());
        let Self {
            driver,
            adapter,
            adapter_name,
            ..
        } = self;
        let (mut state, name) = (AdapterCallState::default(), OnceLock::new());
        let adapter_on_below = AdapterExecutorCompositionMut::new(
            adapter,
            below,
            &accepted,
            adapter_name,
            &name,
            &mut state,
        );
        let mut below = RunEndingExecutor::new(
            adapter_on_below,
            AdapterExecutorCompositionMut::finish_adapter,
        );
        driver.drive(shots, seed, &mut below).await
    }

    /// Both names, top to bottom: `"Sampler >> Encoder"`.
    fn name(&self) -> &str {
        self.name
            .get_or_init(|| pair_name(self.driver.name(), &self.adapter_name))
    }

    fn required_features(&self) -> Features {
        self.driver
            .required_features()
            .union(self.adapter.required_features())
    }

    /// The driver on the adapter on `below`, each on its own join.
    fn runner_on<C: ExecutorComposition<A::Below>>(
        self,
        token: Token,
        below: C,
    ) -> Result<impl Runner<Output = D::Output>, ProtocolError> {
        self.driver
            .runner_on(token, self.adapter.executor_on(token, below))
    }
}

#[cfg(test)]
mod tests;
