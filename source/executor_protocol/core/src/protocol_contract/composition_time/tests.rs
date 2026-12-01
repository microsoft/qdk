use super::check_executor_composition;
use crate::composition::TerminalComposition;
use crate::composition::{AdapterExecutorComposition, ExecutorLast};
use crate::fakes::{
    FakeDelegatingExecutor, FakeForwardingAdapter, FakeGateSet, FakeRepetition3Adapter,
    FakeScriptBelow, FakeScriptDriver, FakeSimulatorExecutor, MID_SHOT_READOUTS, REPLAY,
    REPLAY_AND_MID_SHOT_READOUTS, run_script, shots,
};
use crate::prelude::*;
use crate::protocol_contract::ProtocolContract;
use crate::{Capabilities, Driver, Executor, Features, ProtocolError, UnmetRequirement};

/// No feature.
const NONE: Features = Features {
    replay: false,
    mid_shot_readouts: false,
};

/// A simulator of `qubits` qubits offering `features`.
fn simulator(qubits: u32, features: Features) -> FakeSimulatorExecutor {
    FakeSimulatorExecutor::new(FakeGateSet::all(qubits)).with_capabilities(Capabilities {
        features,
        ..Capabilities::default()
    })
}

/// `executor` alone as an executor composition, as composing places it.
fn executor_alone(executor: FakeSimulatorExecutor) -> ExecutorLast<FakeSimulatorExecutor> {
    ExecutorLast::new(executor)
}

/// A profiler that forwards what it receives, on `executor`.
fn profiled(
    executor: FakeSimulatorExecutor,
) -> AdapterExecutorComposition<
    FakeForwardingAdapter<FakeGateSet>,
    ExecutorLast<FakeSimulatorExecutor>,
> {
    AdapterExecutorComposition::new(
        FakeForwardingAdapter::new("Profiler"),
        executor_alone(executor),
    )
}

/// An unmet requirement a check is to report: the part that requires, the
/// part that does not provide, the contract the reason names, and a phrase
/// it holds that says what is unmet.
#[derive(Debug)]
struct ExpectedUnmet {
    requirer: &'static str,
    provider: &'static str,
    contract: ProtocolContract,
    names: &'static str,
}

/// The unmet requirements of a check's result: none when it passes.
fn unmet_of<T>(result: Result<T, ProtocolError>) -> Vec<UnmetRequirement> {
    result
        .err()
        .map(|error| error.into_fields().unmet_requirements)
        .unwrap_or_default()
}

/// `unmet`, sorted by reason: a join reports the features its executor
/// lacks in no promised order, so a scenario with two compares them sorted.
fn sorted_by_reason(mut unmet: Vec<UnmetRequirement>) -> Vec<UnmetRequirement> {
    unmet.sort_by(|a, b| a.reason.cmp(&b.reason));
    unmet
}

/// Asserts that `found` are the unmet requirements `expected`, in order.
fn assert_unmet(found: &[UnmetRequirement], expected: &[ExpectedUnmet], scenario: &str) {
    let parts: Vec<_> = (found.iter())
        .map(|unmet| (unmet.requirer.as_str(), unmet.provider.as_str()))
        .collect();
    let expected_parts: Vec<_> = (expected.iter())
        .map(|unmet| (unmet.requirer, unmet.provider))
        .collect();
    assert_eq!(parts, expected_parts, "{scenario}");
    for (unmet, expected) in found.iter().zip(expected) {
        assert!(
            expected.contract.is_named_in(&unmet.reason) && unmet.reason.contains(expected.names),
            "{scenario}: {}",
            unmet.reason
        );
    }
}

/// A check and the unmet requirements it is to report.
struct Checked {
    scenario: &'static str,
    unmet: fn() -> Vec<UnmetRequirement>,
    expected: Vec<ExpectedUnmet>,
}

/// Runs each check of `table` and asserts its unmet requirements.
fn assert_each(table: &[Checked]) {
    for Checked {
        scenario,
        unmet,
        expected,
    } in table
    {
        assert_unmet(&unmet(), expected, scenario);
    }
}

/// A set misfit of `sender` at its join with `provider`, which `names`.
const fn set_misfit(
    sender: &'static str,
    provider: &'static str,
    names: &'static str,
) -> ExpectedUnmet {
    ExpectedUnmet {
        requirer: sender,
        provider,
        contract: ProtocolContract::SetAtAJoin,
        names,
    }
}

/// An adapter's break of law L1 at its join with `provider`.
const fn accepts_more(adapter: &'static str, provider: &'static str) -> ExpectedUnmet {
    ExpectedUnmet {
        requirer: adapter,
        provider,
        contract: ProtocolContract::AdapterSets,
        names: "accepts more than it can send below",
    }
}

/// A `feature` that `requirer` requires and the executor `provider` lacks.
const fn lacking(
    requirer: &'static str,
    provider: &'static str,
    feature: &'static str,
) -> ExpectedUnmet {
    ExpectedUnmet {
        requirer,
        provider,
        contract: ProtocolContract::RequiredFeatures,
        names: feature,
    }
}

/// A driver on an executor composition, composed as a runner, reports its
/// driver's join, then every join in the executor composition. The
/// driver's join reports its set's misfit with the part right below it,
/// naming that part and what the set lacks; then each feature the driver
/// requires that the executor lacks, naming the executor. With none, the
/// composition passes.
#[test]
fn a_terminal_composition_reports_the_drivers_join_then_every_join_below() {
    assert_each(&[
        Checked {
            scenario: "a set that fits, requiring what the executor offers",
            unmet: || {
                let driver = driver_sending(FakeGateSet::all(2), REPLAY);
                let below = executor_alone(simulator(2, REPLAY_AND_MID_SHOT_READOUTS));
                unmet_of(TerminalComposition::compose(driver, below))
            },
            expected: vec![],
        },
        Checked {
            scenario: "a gate the executor lacks",
            unmet: || {
                let accepted = FakeGateSet::from_spec("gates 2: reset x cx mz")
                    .expect("a valid specification");
                let sent =
                    FakeGateSet::from_spec("gates 2: h x mz").expect("a valid specification");
                let below = executor_alone(FakeSimulatorExecutor::new(accepted));
                unmet_of(TerminalComposition::compose(
                    driver_sending(sent, NONE),
                    below,
                ))
            },
            expected: vec![set_misfit(
                "Driver",
                "FakeSimulatorExecutor",
                "H is not accepted",
            )],
        },
        Checked {
            scenario: "two features the executor lacks",
            unmet: || {
                let driver = driver_sending(FakeGateSet::all(2), REPLAY_AND_MID_SHOT_READOUTS);
                sorted_by_reason(unmet_of(TerminalComposition::compose(
                    driver,
                    executor_alone(simulator(2, NONE)),
                )))
            },
            expected: vec![
                lacking("Driver", "FakeSimulatorExecutor", "mid_shot_readouts"),
                lacking("Driver", "FakeSimulatorExecutor", "replay"),
            ],
        },
        Checked {
            scenario: "a misfit with an adapter, and a feature its executor lacks",
            unmet: || {
                let driver = driver_sending(FakeGateSet::all(3), REPLAY);
                unmet_of(TerminalComposition::compose(
                    driver,
                    profiled(simulator(2, NONE)),
                ))
            },
            expected: vec![
                set_misfit("Driver", "Profiler", "3 qubits, 2 accepted"),
                lacking("Driver", "FakeSimulatorExecutor", "replay"),
            ],
        },
        Checked {
            scenario: "a lacking feature, then a join below that breaks L1",
            unmet: || {
                let driver = driver_sending(FakeGateSet::all(1), REPLAY);
                let below = AdapterExecutorComposition::new(
                    FakeRepetition3Adapter::overclaiming(2),
                    executor_alone(simulator(2, NONE)),
                );
                unmet_of(TerminalComposition::compose(driver, below))
            },
            expected: vec![
                lacking("Driver", "FakeSimulatorExecutor", "replay"),
                accepts_more("OverclaimingRepetition3", "FakeSimulatorExecutor"),
            ],
        },
    ]);
}

/// Adapters on an executor, composed as an executor, report every adapter's
/// join, top to bottom. Each join checks law L1 on all the adapter
/// accepts, so the unmet requirements are the same whatever is composed
/// above. An encoder of two logical qubits needs six physical ones. Each
/// break is reported at the join where it occurs, naming its two parts,
/// then each feature the adapter requires that the executor lacks, naming
/// the executor.
#[test]
fn an_executor_composition_reports_each_adapters_join_top_to_bottom() {
    assert_each(&[
        Checked {
            scenario: "an encoder of one qubit on five",
            unmet: || {
                let composition = AdapterExecutorComposition::new(
                    FakeRepetition3Adapter::new(2),
                    executor_alone(simulator(5, NONE)),
                );
                check_executor_composition(&composition)
            },
            expected: vec![],
        },
        Checked {
            scenario: "an encoder of two qubits on five",
            unmet: || {
                let composition = AdapterExecutorComposition::new(
                    FakeRepetition3Adapter::overclaiming(2),
                    executor_alone(simulator(5, NONE)),
                );
                check_executor_composition(&composition)
            },
            expected: vec![accepts_more(
                "OverclaimingRepetition3",
                "FakeSimulatorExecutor",
            )],
        },
        Checked {
            scenario: "an encoder of two qubits on an encoder that breaks L1 too",
            unmet: || {
                let encoder_on = AdapterExecutorComposition::new(
                    FakeRepetition3Adapter::overclaiming(1),
                    executor_alone(simulator(2, NONE)),
                );
                let composition = AdapterExecutorComposition::new(
                    FakeRepetition3Adapter::overclaiming(2),
                    encoder_on,
                );
                check_executor_composition(&composition)
            },
            expected: vec![
                accepts_more("OverclaimingRepetition3", "OverclaimingRepetition3"),
                accepts_more("OverclaimingRepetition3", "FakeSimulatorExecutor"),
            ],
        },
        Checked {
            scenario: "a debugger needing replay, above a profiler",
            unmet: || {
                let debugger = FakeForwardingAdapter::new("Debugger").requiring(REPLAY);
                let composition = AdapterExecutorComposition::new(
                    debugger,
                    profiled(simulator(2, MID_SHOT_READOUTS)),
                );
                check_executor_composition(&composition)
            },
            expected: vec![lacking("Debugger", "FakeSimulatorExecutor", "replay")],
        },
        Checked {
            scenario: "a debugger needing replay, on an encoder that breaks L1",
            unmet: || {
                let encoder_on = AdapterExecutorComposition::new(
                    FakeRepetition3Adapter::overclaiming(1),
                    executor_alone(simulator(2, NONE)),
                );
                let debugger = FakeForwardingAdapter::new("Debugger").requiring(REPLAY);
                check_executor_composition(&AdapterExecutorComposition::new(debugger, encoder_on))
            },
            expected: vec![
                lacking("Debugger", "FakeSimulatorExecutor", "replay"),
                accepts_more("OverclaimingRepetition3", "FakeSimulatorExecutor"),
            ],
        },
    ]);
}

/// A three-qubit program sent through a profiler that forwards what it
/// receives, to a two-qubit simulator: the misfit is reported once, at the
/// driver's join, naming the profiler below it; the profiler's own join is
/// not blamed for the same three qubits. The same holds when the driver is
/// composed on the executor a run gives its own driver as `below`, here the
/// profiler on the simulator: that executor is named by its parts,
/// top to bottom.
#[test]
fn a_set_that_does_not_fit_is_reported_once_at_its_join() {
    let scenarios: [(&str, Compose, (&str, &str)); 2] = [
        (
            "composed through the profiler",
            || {
                FakeScriptDriver::new(FakeGateSet::all(3), async |_| Ok(()))
                    .named("WideDriver")
                    .through(FakeForwardingAdapter::new("Profiler"))
                    .on(FakeSimulatorExecutor::new(FakeGateSet::all(2)))
                    .err()
                    .expect("three qubits do not fit two")
            },
            ("WideDriver", "Profiler"),
        ),
        (
            "composed on the executor below a driver",
            || {
                let composed = FakeForwardingAdapter::new("Profiler")
                    .on(FakeSimulatorExecutor::new(FakeGateSet::all(2)))
                    .expect("the profiler forwards the gates");
                run_script(composed, None, async |below| {
                    let wide = FakeScriptDriver::new(FakeGateSet::all(3), async |_| Ok(()))
                        .named("WideDriver")
                        .on(below.executor());
                    Ok(wide.err().expect("three qubits do not fit two"))
                })
                .expect("the driver's own set fits")
            },
            ("WideDriver", "Profiler >> FakeSimulatorExecutor"),
        ),
    ];

    for (scenario, compose, expected) in scenarios {
        let error = compose();
        let found: Vec<_> = error
            .unmet_requirements
            .iter()
            .map(|unmet| (unmet.requirer.as_str(), unmet.provider.as_str()))
            .collect();
        assert_eq!(found, [expected], "{scenario}");
    }
}

/// Composes parts that do not fit, giving its error.
type Compose = fn() -> ProtocolError;

/// A driver named `"Driver"` sending `set`, requiring `required`.
fn driver_sending(
    set: FakeGateSet,
    required: Features,
) -> FakeScriptDriver<
    FakeGateSet,
    impl AsyncFnMut(&mut FakeScriptBelow<'_, FakeGateSet>) -> Result<(), ProtocolError>,
> {
    FakeScriptDriver::new(set, async |_| Ok(()))
        .named("Driver")
        .requiring(required)
}

/// One way a part requiring features meets an executor, and the parts a
/// feature the executor lacks is to name.
struct Wiring {
    name: &'static str,
    /// Composes the part requiring the given features on a simulator
    /// offering the others, giving the unmet requirements composing reports.
    unmet: fn(Features, Features) -> Vec<UnmetRequirement>,
    requirer: &'static str,
    provider: &'static str,
}

/// Each way a part meets an executor checks the features the part requires
/// against those the executor offers, before anything runs. An adapter on
/// an executor, used as an executor, is named by its parts, so the unmet
/// requirement says which executor lacks the feature, however deep it
/// sits; so is the executor a driver receives as `below`, when another
/// driver is composed on it, in a run or in a driver composition's
/// `drive`.
#[test]
fn every_way_of_composing_checks_the_features_a_part_requires_of_the_executor() {
    let composite = "Logger >> Profiler >> FakeSimulatorExecutor";
    let wirings = [
        Wiring {
            name: "an adapter on the executor",
            unmet: |required, offered| {
                let adapter = FakeForwardingAdapter::new("Adapter").requiring(required);
                unmet_of(adapter.on(simulator(2, offered)))
            },
            requirer: "Adapter",
            provider: "FakeSimulatorExecutor",
        },
        Wiring {
            name: "a driver on the executor",
            unmet: |required, offered| {
                unmet_of(driver_sending(FakeGateSet::all(2), required).on(simulator(2, offered)))
            },
            requirer: "Driver",
            provider: "FakeSimulatorExecutor",
        },
        Wiring {
            name: "a driver on an adapter on the executor",
            unmet: |required, offered| {
                let below = FakeForwardingAdapter::new("Adapter")
                    .on(simulator(2, offered))
                    .expect("the adapter requires nothing");
                unmet_of(driver_sending(FakeGateSet::all(2), required).on(below))
            },
            requirer: "Driver",
            provider: "FakeSimulatorExecutor",
        },
        Wiring {
            name: "a driver through an adapter",
            unmet: |required, offered| {
                let through = driver_sending(FakeGateSet::all(2), required)
                    .through(FakeForwardingAdapter::new("Adapter"));
                unmet_of(through.on(simulator(2, offered)))
            },
            requirer: "Driver",
            provider: "FakeSimulatorExecutor",
        },
        Wiring {
            name: "a driver on adapters on an executor, each held by a delegating executor",
            unmet: on_delegated_adapters,
            requirer: "Driver",
            provider: composite,
        },
        Wiring {
            name: "a driver on adapters on a boxed executor",
            unmet: on_boxed_adapters,
            requirer: "Driver",
            provider: composite,
        },
        Wiring {
            name: "a driver on the executor below a runner's driver",
            unmet: on_the_executor_below_a_runners_driver,
            requirer: "Driver",
            provider: "Adapter >> FakeSimulatorExecutor",
        },
        Wiring {
            name: "a driver on the executor below a driver composition's driver",
            unmet: on_the_executor_below_a_driver_compositions_driver,
            requirer: "Driver",
            provider: "Adapter >> FakeSimulatorExecutor",
        },
    ];

    for Wiring {
        name,
        unmet,
        requirer,
        provider,
    } in wirings
    {
        assert_unmet(
            &unmet(REPLAY, MID_SHOT_READOUTS),
            &[ExpectedUnmet {
                requirer,
                provider,
                contract: ProtocolContract::RequiredFeatures,
                names: "replay",
            }],
            name,
        );
        assert_unmet(&unmet(REPLAY, REPLAY_AND_MID_SHOT_READOUTS), &[], name);
    }
}

/// Composes a driver requiring `required` on a logger on a profiler on a
/// simulator offering `offered`, each adapter on an executor held by a
/// delegating executor.
fn on_delegated_adapters(required: Features, offered: Features) -> Vec<UnmetRequirement> {
    let profiled = FakeForwardingAdapter::new("Profiler")
        .on(simulator(2, offered))
        .expect("the profiler requires nothing");
    let logged = FakeForwardingAdapter::new("Logger")
        .on(FakeDelegatingExecutor(profiled))
        .expect("the logger requires nothing");
    unmet_of(driver_sending(FakeGateSet::all(2), required).on(FakeDelegatingExecutor(logged)))
}

/// The same, each adapter on an executor boxed, as when composing parts
/// chosen at run time.
fn on_boxed_adapters(required: Features, offered: Features) -> Vec<UnmetRequirement> {
    let profiled: Box<dyn Executor<Set = FakeGateSet>> = Box::new(
        FakeForwardingAdapter::new("Profiler")
            .on(simulator(2, offered))
            .expect("the profiler requires nothing"),
    );
    let logged: Box<dyn Executor<Set = FakeGateSet>> = Box::new(
        FakeForwardingAdapter::new("Logger")
            .on(profiled)
            .expect("the logger requires nothing"),
    );
    unmet_of(driver_sending(FakeGateSet::all(2), required).on(FakeDelegatingExecutor(logged)))
}

/// Composes a driver requiring `required` on the executor a runner gives
/// its driver as `below`, the runner's executor being an adapter on a
/// simulator offering `offered`.
fn on_the_executor_below_a_runners_driver(
    required: Features,
    offered: Features,
) -> Vec<UnmetRequirement> {
    let composed = FakeForwardingAdapter::new("Adapter")
        .on(simulator(2, offered))
        .expect("the adapter requires nothing");
    let mut requiring = Some(driver_sending(FakeGateSet::all(2), required));
    run_script(composed, None, async |below| {
        let requiring = requiring.take().expect("the run's driver runs once");
        Ok(unmet_of(requiring.on(below.executor())))
    })
    .expect("the run's own driver requires nothing")
}

/// Composes a driver requiring `required` on the executor a driver
/// composition gives its driver as `below`: its adapter on a simulator
/// offering `offered`.
fn on_the_executor_below_a_driver_compositions_driver(
    required: Features,
    offered: Features,
) -> Vec<UnmetRequirement> {
    let mut requiring = Some(driver_sending(FakeGateSet::all(2), required));
    let mut driver_composition = FakeScriptDriver::new(FakeGateSet::all(2), async |below| {
        let requiring = requiring
            .take()
            .expect("the driver composition drives once");
        Ok(unmet_of(requiring.on(below.executor())))
    })
    .through(FakeForwardingAdapter::new("Adapter"));
    run_script(simulator(2, offered), None, async |below| {
        let seed = below.seed();
        let mut unmet = driver_composition
            .drive(&shots(1), seed, &mut below.executor())
            .await?;
        Ok(unmet
            .pop()
            .expect("the driver composition drives its script once"))
    })
    .expect("the driver composition requires nothing")
}
