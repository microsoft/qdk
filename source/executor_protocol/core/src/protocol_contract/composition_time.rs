//! The composition checks: the rules checked when parts are composed with
//! `on`, before any part runs, so that a user fixes the composition rather
//! than debugging a run. For instance, a debugger's driver that requires
//! replay, composed on a device that does not replay, is refused at `on`,
//! naming the driver and the device.
//!
//! Two of the four compositions (the README's Composing section names
//! them) are checked:
//! - the terminal composition, `driver.on(executor)`: it makes a runner,
//!   and is terminal because nothing composes onto a runner
//!   ([`check_terminal_composition`]);
//! - the executor composition, `adapter.on(executor)`: it makes an
//!   executor, which composes further ([`check_executor_composition`]).
//!
//! The driver composition (`driver.through(adapter)`) and the adapter
//! composition (`adapter.through(adapter)`) have nothing to check until
//! they meet an executor. The compiler checks that their set types meet,
//! but their values need an executor: what an adapter accepts depends on
//! the set below it ([`Adapter::accepted_set`]), and only the executor
//! offers features. So each is split into its parts when composed `on` an
//! executor, and the terminal or executor composition check covers its
//! joins.
//!
//! A composition's joins are checked once, at `on`. A run adds its own
//! check at its start ([`per_run`](super::run_time::per_run)): a fixed
//! seed. A user's part that drives a driver or adapter composition
//! directly is responsible for these checks; the conformance kit is how it
//! checks itself. A call's shots are checked on each call, against the
//! executor's limit ([`per_call`](super::run_time::per_call)).
//!
//! Each composition check is made of its joins' checks,
//! [`check_driver_join`] and [`check_adapter_join`]. Each unmet requirement
//! names the parts at fault; the caller reports them all in one mismatch
//! ([`for_unmet_requirements`](crate::ProtocolError::for_unmet_requirements)).

use crate::composition::{ExecutorComposition, PartVisitor};
use crate::protocol_contract::ProtocolContract;
use crate::{Adapter, Driver, Executor, Features, InstructionSet, UnmetRequirement};

/// Checks the terminal composition `driver.on(executor)`
/// ([`DriverExt::on`](crate::DriverExt::on)), which makes a runner: the
/// driver's join, then [`check_executor_composition`]. It takes the two
/// parts, so that a runner is built only from parts that passed.
///
/// Returns every unmet requirement found, join by join, top to bottom; none
/// when the composition passes.
pub(crate) fn check_terminal_composition<D: Driver>(
    driver: &D,
    executor: &impl ExecutorComposition<D::Set>,
) -> Vec<UnmetRequirement> {
    let mut unmet = Vec::new();
    check_driver_join(driver, executor, &mut unmet);
    unmet.extend(check_executor_composition(executor));
    unmet
}

/// Checks the executor composition `adapter.on(executor)`
/// ([`AdapterExt::on`](crate::AdapterExt::on)), which makes an executor:
/// every adapter's join in it.
///
/// Returns every unmet requirement found, join by join, top to bottom; none
/// when the composition passes.
pub(crate) fn check_executor_composition<S: InstructionSet>(
    composition: &impl ExecutorComposition<S>,
) -> Vec<UnmetRequirement> {
    let mut unmet = Vec::new();
    composition.visit_parts(&mut JoinChecker { unmet: &mut unmet });
    unmet
}

/// Checks each adapter's join of an executor composition as it shows its
/// parts, top to bottom ([`ExecutorComposition::visit_parts`]). The executor
/// has no join: the set it receives is checked at the join above.
struct JoinChecker<'u> {
    /// The unmet requirements found so far.
    unmet: &'u mut Vec<UnmetRequirement>,
}

impl PartVisitor for JoinChecker<'_> {
    fn adapter<A: Adapter>(
        &mut self,
        adapter: &A,
        name: &str,
        accepted: &A::Above,
        below: &impl ExecutorComposition<A::Below>,
    ) {
        check_adapter_join(name, adapter, accepted, below, self.unmet);
    }

    fn executor<E: Executor>(&mut self, _: &E) {}
}

/// Checks a driver's join with the executor composition `below`, adding
/// what is unmet to `unmet`: the set the driver sends must fit the set
/// `below` accepts, and its executor must offer every feature the driver
/// requires. A misfit of the set names `below`'s top part, right below the
/// join.
fn check_driver_join<D: Driver>(
    driver: &D,
    below: &impl ExecutorComposition<D::Set>,
    unmet: &mut Vec<UnmetRequirement>,
) {
    let (sent, accepted) = (driver.sent_set(), below.accepted_set());
    if let Err(why) = sent.fits(accepted) {
        unmet.push(UnmetRequirement::new(
            driver.name(),
            below.top_name(),
            ProtocolContract::SetAtAJoin.message(format_args!(
                "sends {}, which does not fit {}: {why}",
                sent.name(),
                accepted.name()
            )),
        ));
    }
    add_missing_features(driver.name(), driver.required_features(), below, unmet);
}

/// Checks an adapter's join with the executor composition `below`, adding
/// what is unmet to `unmet`: the adapter, reported as `name` and accepting
/// `accepted`, must keep law L1, and `below`'s executor must offer every
/// feature the adapter requires. A break of L1 names `below`'s top part,
/// right below the join.
///
/// Law L1 ([`Adapter::accepted_set`]): all the adapter can send, given all
/// it accepts, must fit the set the part right below accepts. It is checked
/// on all the adapter accepts, not on what its caller sends, so the result
/// does not depend on the driver or adapters above it. Law L2
/// ([`Adapter::sent_set`]) makes that enough: whatever a caller sends that
/// fits `accepted`, the adapter then sends a set that fits the part below.
fn check_adapter_join<A: Adapter>(
    name: &str,
    adapter: &A,
    accepted: &A::Above,
    below: &impl ExecutorComposition<A::Below>,
    unmet: &mut Vec<UnmetRequirement>,
) {
    let (all_sent, below_accepted) = (adapter.sent_set(accepted), below.accepted_set());
    if let Err(why) = all_sent.fits(below_accepted) {
        unmet.push(UnmetRequirement::new(
            name,
            below.top_name(),
            ProtocolContract::AdapterSets.message(format_args!(
                "accepts more than it can send below: all it accepts is \
                 sent as {}, which does not fit {}: {why}",
                all_sent.name(),
                below_accepted.name()
            )),
        ));
    }
    add_missing_features(name, adapter.required_features(), below, unmet);
}

/// Adds to `unmet` one unmet requirement of `requirer` per feature in
/// `required_features` that the executor of `below` does not offer, naming
/// that executor: adapters pass every feature through.
fn add_missing_features<S: InstructionSet>(
    requirer: &str,
    required_features: Features,
    below: &impl ExecutorComposition<S>,
    unmet: &mut Vec<UnmetRequirement>,
) {
    let offered = below.capabilities().features;
    unmet.extend(required_features.missing_from(offered).map(|feature| {
        UnmetRequirement::new(
            requirer,
            below.executor_name(),
            ProtocolContract::RequiredFeatures.message(format_args!("missing {feature}")),
        )
    }));
}

#[cfg(test)]
mod tests;
