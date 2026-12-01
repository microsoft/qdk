//! Composing a driver, top-down: every driver can go `through` an adapter,
//! which gives one driver, and then `on` an executor, which gives a runner.
//! For instance, `sampler.through(encoder).on(simulator)?` is a runner that
//! runs `sampler`'s shots through `encoder` on `simulator`.

use super::DriverComposition;
use crate::composition::Token;
use crate::{Adapter, Driver, Executor, ProtocolError, Runner};

/// Composes a driver through adapters, then on an executor.
///
/// Implemented for every driver, on a trait of its own so that no part can
/// override its methods: composing always runs the composition checks.
pub trait DriverExt: Driver {
    /// Composes this driver through `adapter` into one driver. It sends what
    /// the adapter sends, and is named by both names, top to bottom
    /// (`"Sampler >> Encoder"`). `adapter` may be several adapters composed
    /// with [`through`](crate::AdapterExt::through).
    ///
    /// It returns no `Result`, as
    /// [`AdapterExt::through`](crate::AdapterExt::through) explains: the
    /// joins are checked when the result is composed [`on`](DriverExt::on)
    /// an executor.
    fn through<A: Adapter<Above = Self::Set>>(
        self,
        adapter: A,
    ) -> impl Driver<Set = A::Below, Output = Self::Output> {
        DriverComposition::new(self, adapter)
    }

    /// Composes this driver on `executor`, runs the composition checks of
    /// every join, and gives the runner.
    ///
    /// # Errors
    ///
    /// A mismatch listing every unmet requirement of every join: a set that
    /// does not fit the one below, an adapter that accepts more than it can
    /// send below, or a feature the executor lacks.
    fn on(
        self,
        executor: impl Executor<Set = Self::Set>,
    ) -> Result<impl Runner<Output = Self::Output>, ProtocolError> {
        self.runner_on(Token(()), executor.into_executor_composition(Token(())))
    }
}

impl<D: Driver> DriverExt for D {}
