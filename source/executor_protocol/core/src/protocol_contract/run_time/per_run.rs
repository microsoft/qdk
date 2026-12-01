//! The check made once per run, before any call, of what only the run's
//! caller chooses: a run with a fixed seed needs an executor that replays
//! ([`check_fixed_seed`]).
//!
//! It exists because composing cannot make this check: the joins are
//! checked when composed, but the seed is chosen at each run. A fixed seed
//! promises the same outputs at every run, which only an executor that
//! replays gives. Without the check, such a run on an executor that does
//! not replay would give other outputs each time, and nothing would say so.
//!
//! The cases that need it:
//! - a debugger reruns one shot with the full run's seed, to examine again
//!   a fault seen once;
//! - a caller adds shots, with one seed, until an estimate converges.
//!
//! The rest of the file: [`RUN_WITH_A_FIXED_SEED`], the requirer its unmet
//! requirement names.

use crate::composition::ExecutorComposition;
use crate::protocol_contract::ProtocolContract;
use crate::{InstructionSet, ProtocolError, UnmetRequirement};

/// The requirer the unmet requirement of a fixed seed names: the run, as
/// its caller asked for the seed, whatever its driver.
pub(crate) const RUN_WITH_A_FIXED_SEED: &str = "a run with a fixed seed";

/// Checks that a run with a fixed seed can be repeated: the executor of
/// `below` must replay. The joins were checked when composed; only the
/// seed is new at run time.
///
/// Fails with a mismatch whose unmet requirement names the run
/// ([`RUN_WITH_A_FIXED_SEED`]) as the requirer and the executor as the
/// provider.
#[inline]
pub(crate) fn check_fixed_seed<S: InstructionSet>(
    below: &impl ExecutorComposition<S>,
) -> Result<(), ProtocolError> {
    if below.capabilities().features.replay {
        return Ok(());
    }
    refuse_fixed_seed(below)
}

/// The refusal [`check_fixed_seed`] makes when `below` does not replay. Out
/// of line (`#[cold]`), so the check a run makes stays small.
#[cold]
fn refuse_fixed_seed<S: InstructionSet>(
    below: &impl ExecutorComposition<S>,
) -> Result<(), ProtocolError> {
    ProtocolError::for_unmet_requirements(vec![UnmetRequirement::new(
        RUN_WITH_A_FIXED_SEED,
        below.executor_name(),
        ProtocolContract::RequiredFeatures.message("missing replay"),
    )])
}

#[cfg(test)]
mod tests;
