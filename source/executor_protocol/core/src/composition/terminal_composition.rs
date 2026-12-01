//! A terminal composition: a driver composed on an executor, as a runner.
//!
//! It is terminal because it ends a composition. Each of the other three
//! compositions leaves an open end where parts can still be added:
//! - a driver composition is still a driver, so it composes onto an
//!   executor;
//! - an executor composition is still an executor, so a driver or an
//!   adapter composes onto it;
//! - an adapter composition is still an adapter, so it composes both ways.
//!
//! A driver on an executor leaves no open end: no part sits above a
//! driver, which only sends calls, nor below an executor, which only
//! answers them. So it is a [`Runner`], and nothing composes onto a runner:
//! whoever wants the outputs (a user's program, a binding, a test) calls
//! its `run`.
//!
//! It is what [`DriverExt::on`](crate::DriverExt::on) returns; users see
//! only an `impl Runner`. Making it makes the composition checks of the
//! whole composition, and each run checks the driver gave one output per
//! shot ([`check_one_output_per_shot`]).

use crate::composition::{ExecutorComposition, RunEndingExecutor};
use crate::protocol_contract::ProtocolContract;
use crate::protocol_contract::composition_time::check_terminal_composition;
use crate::protocol_contract::run_time::per_run::check_fixed_seed;
use crate::{Driver, Executor, ProtocolError, Runner, Seed, ShotSet};

/// A driver and the executor composition it was composed on. Each run
/// gives the driver the shots, a seed and the composition below, then
/// ends every shot the driver left and calls the executor's `finish`.
pub(crate) struct TerminalComposition<D: Driver, C: ExecutorComposition<D::Set>> {
    /// The driver, which owns each run's loop.
    driver: D,
    /// The executor composition below it, its joins checked.
    executor: C,
}

impl<D: Driver, C: ExecutorComposition<D::Set>> TerminalComposition<D, C> {
    /// Composes `driver` on `executor`, then makes the composition checks:
    /// the set the driver sends, the features it requires, and every join
    /// below. Then records the driver as the part that keeps the calls
    /// below within their limit
    /// ([`ExecutorComposition::set_limit_kept_by`]), when the composition
    /// below offers one: only a refusal over a limit names it, and a
    /// driver's default name parses its type name.
    pub(crate) fn compose(driver: D, mut executor: C) -> Result<Self, ProtocolError> {
        ProtocolError::for_unmet_requirements(check_terminal_composition(&driver, &executor))?;
        if executor.capabilities().limits.max_shots_per_call.is_some() {
            executor.set_limit_kept_by(driver.name());
        }
        Ok(Self { driver, executor })
    }
}

impl<D: Driver, C: ExecutorComposition<D::Set>> Runner for TerminalComposition<D, C> {
    type Output = D::Output;

    async fn run(
        &mut self,
        shots: &ShotSet,
        seed: impl Into<Option<u64>>,
    ) -> Result<Vec<D::Output>, ProtocolError> {
        let fixed = seed.into();
        if fixed.is_some() {
            check_fixed_seed(&self.executor)?;
        }
        let seed = Seed::of_run(fixed);
        let mut below = RunEndingExecutor::new(&mut self.executor, Executor::finish);
        let outputs = self.driver.drive(shots.as_slice(), seed, &mut below).await;
        drop(below);
        outputs
            .and_then(|outputs| {
                check_one_output_per_shot(outputs.len(), shots.len()).map(|()| outputs)
            })
            .map_err(|error| error.named(self.driver.name()))
    }
}

/// Checks that a driver gave one output per shot of its run, `outputs` for
/// `shots`: the runner pairs each output with its shot, so another count
/// would pair them wrongly. Made on every run.
///
/// Fails with a failure naming the contract; [`TerminalComposition::run`]
/// names the driver.
pub(crate) fn check_one_output_per_shot(outputs: usize, shots: usize) -> Result<(), ProtocolError> {
    if outputs == shots {
        Ok(())
    } else {
        Err(miscounted(outputs, shots))
    }
}

/// The failure of a driver that gave `outputs` outputs for `shots` shots.
#[cold]
fn miscounted(outputs: usize, shots: usize) -> ProtocolError {
    ProtocolError::failed(ProtocolContract::OneOutputPerShot.message(format_args!(
        "the driver gave {outputs} outputs for {shots} shots"
    )))
}

#[cfg(test)]
mod tests;
