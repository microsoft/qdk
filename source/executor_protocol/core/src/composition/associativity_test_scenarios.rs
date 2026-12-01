//! Test scenarios of associativity: however a driver, adapters and an executor
//! are grouped, they run each scenario the same as when composed one by one.
//! A group is held by a user's part, so the protocol sees it as one part.
//! Running the same means the same records, the same errors naming the same
//! parts, and the same ends.
//!
//! Who uses it: the driver composition's and the adapter composition's
//! tests. Each runs every scenario with its own [`Grouping`] and compares the
//! outcome with [`OneByOne`].
//!
//! It exists so that both compositions are held to one list of scenarios.
//! Without it, each composition's tests would keep its own list, and a scenario
//! added to one would be missed by the other.
//!
//! The cases that need it are the two groups a user's part may hold:
//! - a driver through an adapter, held by a user's driver that times or
//!   logs it (the driver composition's tests);
//! - an adapter through another, held by a user's adapter that delegates
//!   to it (the adapter composition's tests).
//!
//! The rest of the file: [`ScenarioOutcome`], what a scenario shows, and the
//! outcomes of a mismatch the two tests share ([`HeldRequirement`],
//! [`mismatch`], [`ended`]).

use std::future::poll_fn;
use std::pin::pin;
use std::sync::Arc;
use std::sync::atomic::AtomicUsize;
use std::task::{Context, Poll, Waker};

use crate::composition::fakes::{
    DETERMINISTIC, FakeAdaptStep, FakeDeviceProcessor, FakeLocalRecordAdapter,
    FakeScriptedStepsAdapter,
};
use crate::fakes::{
    FakeForwardingAdapter, FakeGate, FakeGateSet, FakeRecords, FakeRepetition3Adapter,
    FakeScriptBelow, FakeScriptDriver, FakeSimulatorExecutor, FakeTellingAdapter,
    FakeTellingExecutor, FakeTold, records, run_once, shots,
};
use crate::prelude::*;
use crate::{
    Adapter, Batch, Driver, ErrorKind, Executor, ProtocolError, Replies, Retry, Runner, ShotId,
    ShotSet,
};

/// One way to associate a driver, an adapter and an executor: which two
/// become one part before the third is composed. Either each is composed
/// one by one ([`OneByOne`]), or two are composed into one part that a
/// user's part holds and delegates to, so that the protocol sees them as
/// one part.
pub trait Grouping {
    /// `driver` through `adapter` on `executor`, composed this way.
    fn compose<D, A, E>(
        &self,
        driver: D,
        adapter: A,
        executor: E,
    ) -> Result<impl Runner<Output = D::Output>, ProtocolError>
    where
        D: Driver,
        A: Adapter<Above = D::Set>,
        E: Executor<Set = A::Below>;
}

/// Each part composed one by one: `driver.through(adapter).on(executor)`.
pub struct OneByOne;

impl Grouping for OneByOne {
    fn compose<D, A, E>(
        &self,
        driver: D,
        adapter: A,
        executor: E,
    ) -> Result<impl Runner<Output = D::Output>, ProtocolError>
    where
        D: Driver,
        A: Adapter<Above = D::Set>,
        E: Executor<Set = A::Below>,
    {
        driver.through(adapter).on(executor)
    }
}

/// What a scenario shows.
#[derive(Debug, PartialEq)]
pub enum ScenarioOutcome {
    /// Each shot's readouts.
    Records(FakeRecords),
    /// What the parts were told at the run's end ([`FakeTold`]).
    Told(Vec<String>),
    /// The error that ended the run, or refused the composition: its kind, the
    /// part it names, and its unmet requirements, as (requirer, provider).
    Ended {
        kind: ErrorKind,
        part: String,
        unmet_requirements: Vec<(String, String)>,
    },
    /// A run whose first call failed, called again: the calls the executor
    /// took, and the later call's error kind and the part it names.
    FailedRunCalledAgain {
        executor_calls: usize,
        later: (ErrorKind, String),
    },
    /// A run whose call was refused, then whose call of another shape ran:
    /// the refusal's kind and the part it names.
    RefusedThenRan { refused: (ErrorKind, String) },
    /// A run whose pending call completed after another call was made twice
    /// meanwhile: the kinds of the other call's two errors.
    OtherCallRefusedWhilePending { refusals: [ErrorKind; 2] },
}

/// A scenario, as one grouping ran it.
#[derive(Debug)]
pub struct Scenario {
    /// What it shows.
    pub name: &'static str,
    /// What the parts composed one by one show.
    pub expected: ScenarioOutcome,
    /// What this grouping showed.
    pub observed: ScenarioOutcome,
}

/// Every scenario, run with `grouping`.
pub fn associativity_test_scenarios(grouping: &impl Grouping) -> Vec<Scenario> {
    vec![
        records_through_a_profiler_and_a_translation(grouping),
        records_through_two_translations(grouping),
        a_run_ends_its_shots_through_each_adapter_then_finishes_each(grouping),
        shots_a_driver_ends_are_ended_once_through_each_adapter(grouping),
        a_run_dropped_while_its_call_is_pending_ends_as_one_that_returns(grouping),
        an_adapters_own_failure_names_it(grouping, "Upper"),
        an_adapters_own_failure_names_it(grouping, "Lower"),
        a_refusal_once_a_call_below_ran_is_a_failure(grouping),
        a_refusal_of_a_later_call_before_it_ran_anything_is_a_refusal(grouping),
        a_call_after_a_refused_pending_call_is_a_new_call(grouping),
        another_call_while_one_is_pending_is_refused_and_the_pending_call_completes_through_a_pair(
            grouping,
        ),
        a_refusal_resuming_a_pending_call_that_ran_is_a_failure(grouping),
        a_new_runs_refusal_is_a_refusal_after_a_run_dropped_mid_call(grouping),
        a_call_after_a_failure_gets_the_failure_and_reaches_nothing(grouping),
    ]
}

/// A script recording [`DETERMINISTIC`] on `count` shots, in one call.
fn recording(
    count: u32,
) -> FakeScriptDriver<
    FakeGateSet,
    impl AsyncFnMut(&mut FakeScriptBelow<'_, FakeGateSet>) -> Result<FakeRecords, ProtocolError>,
> {
    FakeScriptDriver::new(FakeGateSet::all(2), async move |below| {
        records(below, &DETERMINISTIC, &shots(count)).await
    })
}

/// The outcome of composing and running once, `ok` giving it when the run
/// succeeds.
fn outcome<T>(
    composed: Result<impl Runner<Output = T>, ProtocolError>,
    ok: impl FnOnce(T) -> ScenarioOutcome,
) -> ScenarioOutcome {
    match composed.and_then(|mut runner| run_once(&mut runner, None)) {
        Ok(output) => ok(output),
        Err(error) => ended(&error),
    }
}

/// `error` as an outcome.
pub fn ended(error: &ProtocolError) -> ScenarioOutcome {
    ScenarioOutcome::Ended {
        kind: error.kind,
        part: error.part.clone(),
        unmet_requirements: error
            .unmet_requirements
            .iter()
            .map(|unmet| (unmet.requirer.clone(), unmet.provider.clone()))
            .collect(),
    }
}

/// A mismatch naming `requirer`, whose one unmet requirement is at `provider`.
pub fn mismatch(requirer: &str, provider: &str) -> ScenarioOutcome {
    ScenarioOutcome::Ended {
        kind: ErrorKind::Mismatch,
        part: requirer.to_owned(),
        unmet_requirements: vec![(requirer.to_owned(), provider.to_owned())],
    }
}

/// The mismatch `composed` meets when composed, as an outcome.
pub fn when_mismatched<T>(
    composed: Result<impl Runner<Output = T>, ProtocolError>,
) -> ScenarioOutcome {
    ended(&mismatch_error(composed))
}

/// A case of the held-requirement tables: the part, inside a composition a
/// user's part holds, that requires a feature, and the part the mismatch
/// names when the composition is composed on an executor lacking it.
pub struct HeldRequirement {
    /// The case, named in a failing case's message.
    pub name: &'static str,
    /// The part inside the held composition that requires the feature.
    pub requirer: &'static str,
    /// The part the mismatch names.
    pub named: &'static str,
}

/// The mismatch `composed` meets when composed.
pub fn mismatch_error<T>(
    composed: Result<impl Runner<Output = T>, ProtocolError>,
) -> ProtocolError {
    match composed {
        Err(error) => error,
        Ok(_) => panic!("the composition meets a mismatch when composed"),
    }
}

/// Two shots of a deterministic program, through a profiler over a
/// translation: each reads X's qubit, its copy, then the qubit reset,
/// as one, one, zero.
fn records_through_a_profiler_and_a_translation(grouping: &impl Grouping) -> Scenario {
    let adapter = FakeForwardingAdapter::new("Profiler").through(FakeRepetition3Adapter::new(2));
    Scenario {
        name: "records through a profiler and a translation",
        expected: ScenarioOutcome::Records(vec![vec![true, true, false]; 2]),
        observed: outcome(
            grouping.compose(
                recording(2),
                adapter,
                FakeSimulatorExecutor::new(FakeGateSet::all(6)),
            ),
            ScenarioOutcome::Records,
        ),
    }
}

/// Two shots of one qubit's X then readout, through a translation of two
/// logical qubits, through one of three, on a nine-qubit simulator: the
/// lower translation accepts three qubits, so the upper one accepts one,
/// which is all the driver sends; each shot reads one.
fn records_through_two_translations(grouping: &impl Grouping) -> Scenario {
    let driver = FakeScriptDriver::new(FakeGateSet::all(1), async |below| {
        records(below, &[FakeGate::X(0), FakeGate::Mz(0)], &shots(2)).await
    });
    Scenario {
        name: "records through two translations",
        expected: ScenarioOutcome::Records(vec![vec![true]; 2]),
        observed: outcome(
            grouping.compose(
                driver,
                FakeRepetition3Adapter::new(2).through(FakeRepetition3Adapter::new(3)),
                FakeSimulatorExecutor::new(FakeGateSet::all(9)),
            ),
            ScenarioOutcome::Records,
        ),
    }
}

/// How a scenario's run ends.
#[derive(Clone, Copy, PartialEq)]
enum RunEnd {
    /// The run returns.
    Returns,
    /// The run's future is polled once, its call left pending, and
    /// dropped, as a caller that gives up does.
    DroppedWhilePending,
}

/// What the parts are told once a run of `driver` through `Upper` over
/// `Lower` on `executor` ends as `end` says.
fn told_at_the_end<E: Executor<Set = FakeGateSet>>(
    grouping: &impl Grouping,
    told: &FakeTold,
    driver: impl Driver<Set = FakeGateSet>,
    executor: E,
    end: RunEnd,
) -> ScenarioOutcome {
    let adapter =
        FakeTellingAdapter::new("Upper", told).through(FakeTellingAdapter::new("Lower", told));
    let composed = grouping.compose(driver, adapter, executor);
    let lines = || ScenarioOutcome::Told(told.lock().expect("no test thread panicked").clone());
    if end == RunEnd::Returns {
        return outcome(composed, |_| lines());
    }
    let mut runner = match composed {
        Ok(runner) => runner,
        Err(error) => return ended(&error),
    };
    let one_shot = ShotSet::ids([0]);
    {
        let mut run = pin!(runner.run(&one_shot, None));
        let poll = run.as_mut().poll(&mut Context::from_waker(Waker::noop()));
        assert!(poll.is_pending(), "the device holds the call");
    }
    lines()
}

/// What each part is told when a run of two shots ends: the shots ended
/// through each adapter, top to bottom, so an adapter may end what it owes
/// below; then each part finished, top to bottom.
const ENDS_THROUGH_EACH_PART: [&str; 6] = [
    "Upper end 0 1",
    "Lower end 0 1",
    "Executor end 0 1",
    "Upper finish",
    "Lower finish",
    "Executor finish",
];

/// A run of two shots through two adapters ends.
fn a_run_ends_its_shots_through_each_adapter_then_finishes_each(
    grouping: &impl Grouping,
) -> Scenario {
    let told_lines = FakeTold::default();
    let executor =
        FakeTellingExecutor::new(FakeSimulatorExecutor::new(FakeGateSet::all(2)), &told_lines);
    Scenario {
        name: "a run ends its shots through each adapter, then finishes each",
        expected: ScenarioOutcome::Told(ENDS_THROUGH_EACH_PART.map(String::from).to_vec()),
        observed: told_at_the_end(
            grouping,
            &told_lines,
            recording(2),
            executor,
            RunEnd::Returns,
        ),
    }
}

/// A run of two shots through two adapters whose driver, once it read
/// them, ends them, and shot 5, which it never sent: each part is told to
/// end the two shots once, and nothing of shot 5, which another run may
/// hold; the run's end ends nothing more.
fn shots_a_driver_ends_are_ended_once_through_each_adapter(grouping: &impl Grouping) -> Scenario {
    let told_lines = FakeTold::default();
    let executor =
        FakeTellingExecutor::new(FakeSimulatorExecutor::new(FakeGateSet::all(2)), &told_lines);
    let ending = FakeScriptDriver::new(FakeGateSet::all(2), async |below| {
        let records = records(below, &DETERMINISTIC, &shots(2)).await?;
        below.end_shots(&[ShotId(0), ShotId(1), ShotId(5)]);
        Ok(records)
    });
    Scenario {
        name: "shots a driver ends are ended once through each adapter",
        expected: ScenarioOutcome::Told(ENDS_THROUGH_EACH_PART.map(String::from).to_vec()),
        observed: told_at_the_end(grouping, &told_lines, ending, executor, RunEnd::Returns),
    }
}

/// A run of two shots through two adapters, on a device that holds its
/// call, is dropped while the call is pending, as a caller that gives up
/// does.
fn a_run_dropped_while_its_call_is_pending_ends_as_one_that_returns(
    grouping: &impl Grouping,
) -> Scenario {
    let told_lines = FakeTold::default();
    let processor = FakeDeviceProcessor::start(2);
    let executor = FakeTellingExecutor::new(
        processor.device(FakeSimulatorExecutor::new(FakeGateSet::all(2))),
        &told_lines,
    );
    Scenario {
        name: "a run dropped while its call is pending ends as one that returns",
        expected: ScenarioOutcome::Told(ENDS_THROUGH_EACH_PART.map(String::from).to_vec()),
        observed: told_at_the_end(
            grouping,
            &told_lines,
            recording(2),
            executor,
            RunEnd::DroppedWhilePending,
        ),
    }
}

/// `Upper` over `Lower`, the adapter named `failing` failing each call
/// after the call below ran: the run's failure names it, whichever of the
/// two it is.
fn an_adapters_own_failure_names_it(grouping: &impl Grouping, failing: &'static str) -> Scenario {
    let told_lines = FakeTold::default();
    let adapter = |name| {
        let adapter = FakeTellingAdapter::new(name, &told_lines);
        if name == failing {
            adapter.failing()
        } else {
            adapter
        }
    };
    Scenario {
        name: "an adapter's own failure names it",
        expected: ScenarioOutcome::Ended {
            kind: ErrorKind::Failed,
            part: failing.to_owned(),
            unmet_requirements: Vec::new(),
        },
        observed: outcome(
            grouping.compose(
                recording(1),
                adapter("Upper").through(adapter("Lower")),
                FakeSimulatorExecutor::new(FakeGateSet::all(2)),
            ),
            ScenarioOutcome::Records,
        ),
    }
}

/// The run's end when its call's step refuses, naming the scripted
/// adapter, `kind` saying whether the refusal stays one.
fn refused_by_a_step(kind: ErrorKind) -> ScenarioOutcome {
    ScenarioOutcome::Ended {
        kind,
        part: "FakeScriptedStepsAdapter".to_owned(),
        unmet_requirements: Vec::new(),
    }
}

/// An adapter taking `steps` over one that records each call locally,
/// running nothing on the executor, so that only the composed adapter
/// sees the calls below the scripted one.
fn scripted_over_a_local_record(
    steps: &[FakeAdaptStep],
) -> impl Adapter<Above = FakeGateSet, Below = FakeGateSet> {
    FakeScriptedStepsAdapter::new(steps.iter().copied())
        .through(FakeLocalRecordAdapter(Arc::new(AtomicUsize::new(0))))
}

/// A script making `calls` calls of X on one shot, ending with the first
/// error.
fn calling_x(
    calls: usize,
) -> FakeScriptDriver<
    FakeGateSet,
    impl AsyncFnMut(&mut FakeScriptBelow<'_, FakeGateSet>) -> Result<(), ProtocolError>,
> {
    FakeScriptDriver::new(FakeGateSet::all(2), async move |below| {
        let one_shot = shots(1);
        for _ in 0..calls {
            below
                .readouts_of(&[Batch::new(&one_shot, &[FakeGate::X(0)])])
                .await?;
        }
        Ok(())
    })
}

/// The outcome of a run of `calling_x(calls)` through `steps` over a local
/// record.
fn stepped_run(grouping: &impl Grouping, steps: &[FakeAdaptStep], calls: usize) -> ScenarioOutcome {
    outcome(
        grouping.compose(
            calling_x(calls),
            scripted_over_a_local_record(steps),
            FakeSimulatorExecutor::new(FakeGateSet::all(2)),
        ),
        |()| ScenarioOutcome::Records(Vec::new()),
    )
}

/// An adapter whose first step records the call locally, running nothing
/// on the executor, then finds its next step busy: the step that ran
/// cannot be undone, so the refusal is a failure, naming the adapter.
fn a_refusal_once_a_call_below_ran_is_a_failure(grouping: &impl Grouping) -> Scenario {
    Scenario {
        name: "a refusal once a call below ran is a failure",
        expected: refused_by_a_step(ErrorKind::Failed),
        observed: stepped_run(grouping, &[FakeAdaptStep::ForwardThenRefuse], 1),
    }
}

/// An adapter whose first call ran below, was left pending, then completed,
/// and whose second finds its first step busy: nothing of the second call
/// ran, so the refusal stays one, whatever the first call did.
fn a_refusal_of_a_later_call_before_it_ran_anything_is_a_refusal(
    grouping: &impl Grouping,
) -> Scenario {
    Scenario {
        name: "a refusal of a later call before it ran anything is a refusal",
        expected: refused_by_a_step(ErrorKind::Refused(Retry::Later)),
        observed: stepped_run(
            grouping,
            &[
                FakeAdaptStep::ForwardThenWait,
                FakeAdaptStep::Forward,
                FakeAdaptStep::Refuse,
            ],
            2,
        ),
    }
}

/// An adapter that waits on its own step before sending anything below,
/// then finds its first step busy, and a script that, refused, makes a call
/// of another shape: the refused call is over, so the next is a new call,
/// not another call while one is pending.
fn a_call_after_a_refused_pending_call_is_a_new_call(grouping: &impl Grouping) -> Scenario {
    let refused_then_two_shots = FakeScriptDriver::new(FakeGateSet::all(2), async |below| {
        let (one_shot, two_shots) = (shots(1), shots(2));
        let refused = below
            .readouts_of(&[Batch::new(&one_shot, &[FakeGate::X(0)])])
            .await
            .expect_err("the adapter's first step is busy");
        below
            .readouts_of(&[Batch::new(&two_shots, &[FakeGate::X(0)])])
            .await?;
        Ok((refused.kind, refused.part.clone()))
    });
    Scenario {
        name: "a call after a refused pending call is a new call",
        expected: ScenarioOutcome::RefusedThenRan {
            refused: (
                ErrorKind::Refused(Retry::Later),
                "FakeScriptedStepsAdapter".to_owned(),
            ),
        },
        observed: outcome(
            grouping.compose(
                refused_then_two_shots,
                scripted_over_a_local_record(&[
                    FakeAdaptStep::Wait,
                    FakeAdaptStep::Refuse,
                    FakeAdaptStep::Forward,
                ]),
                FakeSimulatorExecutor::new(FakeGateSet::all(2)),
            ),
            |refused| ScenarioOutcome::RefusedThenRan { refused },
        ),
    }
}

/// An adapter that waits on its own step before sending anything below, and
/// a script that makes another checked call twice meanwhile, then calls the
/// pending checked call again: each other call is refused for good, and the
/// pending call then completes. The scenario leaves out the part a refusal
/// names: held as one adapter, the part receiving the other call is the
/// adapter composition.
fn another_call_while_one_is_pending_is_refused_and_the_pending_call_completes_through_a_pair(
    grouping: &impl Grouping,
) -> Scenario {
    let calling_another_while_pending = FakeScriptDriver::new(FakeGateSet::all(2), async |below| {
        let (one_shot, two_shots) = (shots(1), shots(2));
        let pending = [Batch::new(&one_shot, &[FakeGate::X(0)]).checked()];
        let other = [Batch::new(&two_shots, &[FakeGate::X(0)]).checked()];
        let seed = below.seed();
        let below = below.executor();
        let mut cx = Context::from_waker(Waker::noop());
        let mut replies = Replies::default();
        assert!(
            below
                .execute(&mut cx, &pending, seed, &mut replies)
                .is_pending(),
            "the adapter leaves the call pending"
        );
        let mut refused = || match below.execute(&mut cx, &other, seed, &mut Replies::default()) {
            Poll::Ready(Err(error)) => error.kind,
            poll => panic!("the other call is refused at once: {poll:?}"),
        };
        let refusals = [refused(), refused()];
        poll_fn(|cx| below.execute(cx, &pending, seed, &mut replies)).await?;
        Ok(refusals)
    });
    Scenario {
        name: "another call while one is pending is refused, and the pending call completes, \
               through a pair",
        expected: ScenarioOutcome::OtherCallRefusedWhilePending {
            refusals: [ErrorKind::Refused(Retry::Never); 2],
        },
        observed: outcome(
            grouping.compose(
                calling_another_while_pending,
                scripted_over_a_local_record(&[FakeAdaptStep::Wait, FakeAdaptStep::Forward]),
                FakeSimulatorExecutor::new(FakeGateSet::all(2)),
            ),
            |refusals| ScenarioOutcome::OtherCallRefusedWhilePending { refusals },
        ),
    }
}

/// An adapter whose call runs below, then is left pending, and whose next
/// step, when the call resumes, is busy: the step that ran cannot be
/// undone, so the refusal is a failure.
fn a_refusal_resuming_a_pending_call_that_ran_is_a_failure(grouping: &impl Grouping) -> Scenario {
    Scenario {
        name: "a refusal resuming a pending call that ran is a failure",
        expected: refused_by_a_step(ErrorKind::Failed),
        observed: stepped_run(
            grouping,
            &[FakeAdaptStep::ForwardThenWait, FakeAdaptStep::Refuse],
            1,
        ),
    }
}

/// A run dropped while its adapter's call, which ran below, is pending,
/// then a new run, whose first call the adapter finds busy: nothing of the
/// new run's call ran, so the refusal stays one, whatever the dropped run
/// did.
fn a_new_runs_refusal_is_a_refusal_after_a_run_dropped_mid_call(
    grouping: &impl Grouping,
) -> Scenario {
    let composed = grouping.compose(
        calling_x(1),
        scripted_over_a_local_record(&[FakeAdaptStep::ForwardThenWait, FakeAdaptStep::Refuse]),
        FakeSimulatorExecutor::new(FakeGateSet::all(2)),
    );
    let observed = composed.and_then(|mut runner| {
        let one_shot = ShotSet::ids([0]);
        {
            let mut run = pin!(runner.run(&one_shot, None));
            let poll = run.as_mut().poll(&mut Context::from_waker(Waker::noop()));
            assert!(poll.is_pending(), "the adapter leaves the call pending");
        }
        run_once(&mut runner, None)
    });
    Scenario {
        name: "a new run's refusal is a refusal after a run dropped mid-call",
        expected: refused_by_a_step(ErrorKind::Refused(Retry::Later)),
        observed: match observed {
            Ok(()) => ScenarioOutcome::Records(Vec::new()),
            Err(error) => ended(&error),
        },
    }
}

/// A script whose call fails at `Upper`, after the executor ran it, and
/// which calls again: the later call gets the failure that ended the run,
/// without reaching the executor, whose state the failure left unknown.
fn a_call_after_a_failure_gets_the_failure_and_reaches_nothing(
    grouping: &impl Grouping,
) -> Scenario {
    let told_lines = FakeTold::default();
    let adapter = FakeTellingAdapter::new("Upper", &told_lines)
        .failing()
        .through(FakeTellingAdapter::new("Lower", &told_lines));
    let executor = FakeSimulatorExecutor::new(FakeGateSet::all(2));
    let executor_calls = executor.calls();
    let calling_again = FakeScriptDriver::new(FakeGateSet::all(2), async |below| {
        let one_shot = shots(1);
        let call = [Batch::new(&one_shot, &DETERMINISTIC)];
        below
            .readouts_of(&call)
            .await
            .expect_err("Upper fails the first call");
        let later = below
            .readouts_of(&call)
            .await
            .expect_err("the run has ended");
        Ok((later.kind, later.part.clone()))
    });
    Scenario {
        name: "a call after a failure gets the failure and reaches nothing",
        expected: ScenarioOutcome::FailedRunCalledAgain {
            executor_calls: 1,
            later: (ErrorKind::Failed, "Upper".to_owned()),
        },
        observed: outcome(
            grouping.compose(calling_again, adapter, executor),
            |later| ScenarioOutcome::FailedRunCalledAgain {
                executor_calls: executor_calls.lock().expect("the run ended").len(),
                later,
            },
        ),
    }
}
