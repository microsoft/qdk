use std::future::poll_fn;
use std::num::NonZeroUsize;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::task::{Context, Poll, Waker};

use crate::composition::associativity_test_scenarios::{
    Grouping, HeldRequirement, OneByOne, associativity_test_scenarios, ended, mismatch,
    mismatch_error, when_mismatched,
};
use crate::composition::fakes::{DETERMINISTIC, FakeDeviceProcessor};
use crate::fakes::{
    BELL, FakeForwardingAdapter, FakeGate, FakeGateSet, FakeRecords, FakeRepetition3Adapter,
    FakeScriptBelow, FakeScriptDriver, FakeSimulatorExecutor, MID_SHOT_READOUTS, records, run_once,
    run_script, shots,
};
use crate::prelude::*;
use crate::protocol_contract::ProtocolContract;
use crate::{
    Adapter, Batch, CallLimits, Capabilities, Driver, ErrorKind, Executor, Features, ProtocolError,
    Replies, Retry, Runner, Seed, ShotId,
};

/// A driver recording a deterministic program on eight shots, in two calls
/// of four, so that each reply is taken apart from the one before.
fn deterministic() -> FakeScriptDriver<
    FakeGateSet,
    impl AsyncFnMut(&mut FakeScriptBelow<'_, FakeGateSet>) -> Result<FakeRecords, ProtocolError>,
> {
    FakeScriptDriver::new(FakeGateSet::all(2), async |below| {
        let later: Vec<_> = (4..8).map(ShotId).collect();
        let mut recorded = records(below, &DETERMINISTIC, &shots(4)).await?;
        recorded.extend(records(below, &DETERMINISTIC, &later).await?);
        Ok(recorded)
    })
}

/// What `runner` records, unseeded: the program is deterministic.
fn recorded(runner: Result<impl Runner<Output = FakeRecords>, ProtocolError>) -> FakeRecords {
    runner
        .and_then(|mut runner| run_once(&mut runner, None))
        .expect("the composition runs")
}

/// A profiler and a translation, grouped in every way the protocol allows,
/// record what the translation records alone, which is what a logical
/// simulator records.
#[test]
fn every_grouping_runs_as_parts_composed_one_by_one() {
    let profile = || FakeForwardingAdapter::<FakeGateSet>::new("Profiler");
    let translate = || FakeRepetition3Adapter::new(2);
    let device = || FakeSimulatorExecutor::new(FakeGateSet::all(6));
    let expected = recorded(deterministic().on(FakeSimulatorExecutor::new(FakeGateSet::all(2))));

    let groupings = [
        (
            "driver on (profiler on (translation on device))",
            recorded(
                deterministic().on(profile()
                    .on(translate().on(device()).expect("the device fits"))
                    .expect("the profiler fits")),
            ),
        ),
        (
            "driver on ((profiler through translation) on device)",
            recorded(
                deterministic().on(profile()
                    .through(translate())
                    .on(device())
                    .expect("the composition fits")),
            ),
        ),
        (
            "((driver through profiler) through translation) on device",
            recorded(
                deterministic()
                    .through(profile())
                    .through(translate())
                    .on(device()),
            ),
        ),
        (
            "(driver through (profiler through translation)) on device",
            recorded(
                deterministic()
                    .through(profile().through(translate()))
                    .on(device()),
            ),
        ),
        (
            "(driver through profiler) on (translation on device)",
            recorded(
                deterministic()
                    .through(profile())
                    .on(translate().on(device()).expect("the device fits")),
            ),
        ),
    ];
    for (name, grouping) in groupings {
        assert_eq!(grouping, expected, "{name}");
    }
}

/// A user's adapter that delegates every method to an adapter it holds, as
/// one that times or logs another does: the protocol calls the held adapter
/// as any adapter, through its `adapt`, `end_shots` and `finish`, and the
/// delegating adapter states the features the held adapter requires.
struct FakeDelegatingAdapter<A> {
    /// The adapter it runs.
    held: A,
}

impl<A: Adapter> Adapter for FakeDelegatingAdapter<A> {
    type Above = A::Above;
    type Below = A::Below;

    fn accepted_set(&self, below: &A::Below) -> A::Above {
        self.held.accepted_set(below)
    }

    fn sent_set(&self, received: &A::Above) -> A::Below {
        self.held.sent_set(received)
    }

    fn adapt(
        &mut self,
        cx: &mut Context<'_>,
        call: &[Batch<'_, A::Above>],
        seed: Seed,
        replies: &mut Replies<A::Above>,
        below: &mut impl Executor<Set = A::Below>,
    ) -> Poll<Result<(), ProtocolError>> {
        self.held.adapt(cx, call, seed, replies, below)
    }

    fn name(&self) -> &str {
        self.held.name()
    }

    fn required_features(&self) -> Features {
        self.held.required_features()
    }

    fn offered_limits(&self, below: CallLimits) -> CallLimits {
        self.held.offered_limits(below)
    }

    fn end_shots(&mut self, shots: &[ShotId], below: &mut impl Executor<Set = A::Below>) {
        self.held.end_shots(shots, below);
    }

    fn finish(&mut self, below: &mut impl Executor<Set = A::Below>) {
        self.held.finish(below);
    }
}

/// A driver through an adapter held by a user's adapter: an adapter
/// composition is an adapter, so it is called as one.
struct HeldByAUsersAdapter;

impl Grouping for HeldByAUsersAdapter {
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
        driver
            .through(FakeDelegatingAdapter { held: adapter })
            .on(executor)
    }
}

/// An adapter composition is an adapter: held by a user's adapter, as one
/// that times or logs it, it runs each scenario as its adapters composed one
/// by one do. An error names the adapter that made it; a refusal stays one
/// only while nothing of its call ran, in this call and this run; and the
/// run ends its shots through each adapter, then finishes each, even when
/// its future is dropped mid-call.
#[test]
fn an_adapter_composed_through_another_runs_as_its_parts_one_by_one_when_called() {
    for scenario in associativity_test_scenarios(&HeldByAUsersAdapter) {
        assert_eq!(scenario.observed, scenario.expected, "{}", scenario.name);
    }
}

/// A one-qubit driver through a translation of two logical qubits, which
/// sends six, through one of three, on a nine-qubit simulator, the upper
/// translation overclaiming: it accepts two qubits, but the lower one
/// accepts three, so it can send them only one. It is refused before
/// anything runs, naming the contract it breaks (L1, "an adapter accepts
/// only what it can send below"). Composed one by one, the unmet
/// requirement names it and the lower translation. Held by a user's
/// adapter, which hides its parts, the pair is checked as one adapter: it
/// accepts two qubits and sends eighteen, so the unmet requirement names
/// the pair and the simulator.
#[test]
fn an_adapter_accepting_more_than_it_can_send_below_is_refused_naming_it_and_the_law() {
    let groupings = [
        (
            "one by one",
            mismatch_error(two_translations(&OneByOne, 1, true)),
            ("OverclaimingRepetition3", "FakeRepetition3Adapter"),
        ),
        (
            "held by a user's adapter",
            mismatch_error(two_translations(&HeldByAUsersAdapter, 1, true)),
            (
                "OverclaimingRepetition3 >> FakeRepetition3Adapter",
                "FakeSimulatorExecutor",
            ),
        ),
    ];

    for (grouping, error, (requirer, provider)) in groupings {
        assert_eq!(
            ended(&error),
            mismatch(requirer, provider),
            "{grouping}: {error}"
        );
        assert!(
            ProtocolContract::AdapterSets.is_named_in(&error.unmet_requirements[0].reason),
            "{grouping}: {error}"
        );
    }
}

/// A two-qubit driver through a translation of two logical qubits through
/// one of three, on a nine-qubit simulator: the upper translation accepts
/// one qubit, as much as it can send below, so the driver meets a mismatch
/// naming it and the upper translation, composed one by one or held by a
/// user's adapter, whose name is the pair's.
#[test]
fn a_driver_sending_more_than_two_translations_accept_is_refused_naming_it_and_the_upper_one() {
    assert_eq!(
        when_mismatched(two_translations(&OneByOne, 2, false)),
        mismatch("Driver", "FakeRepetition3Adapter")
    );
    assert_eq!(
        when_mismatched(two_translations(&HeldByAUsersAdapter, 2, false)),
        mismatch("Driver", "FakeRepetition3Adapter >> FakeRepetition3Adapter")
    );
}

/// A driver named `"Driver"`, sending `qubits` qubits, through a
/// translation of two logical qubits, overclaiming as `overclaims` says,
/// through one of three, on a nine-qubit simulator, composed as `grouping`
/// groups them.
fn two_translations(
    grouping: &impl Grouping,
    qubits: u32,
    overclaims: bool,
) -> Result<impl Runner<Output = ()>, ProtocolError> {
    let driver = FakeScriptDriver::new(FakeGateSet::all(qubits), async |below| {
        below
            .readouts_of(&[Batch::new(&shots(1), &[FakeGate::X(0), FakeGate::Mz(0)])])
            .await?;
        Ok(())
    })
    .named("Driver");
    let upper = if overclaims {
        FakeRepetition3Adapter::overclaiming(2)
    } else {
        FakeRepetition3Adapter::new(2)
    };
    grouping.compose(
        driver,
        upper.through(FakeRepetition3Adapter::new(3)),
        FakeSimulatorExecutor::new(FakeGateSet::all(9)),
    )
}

/// A driver making one call, through an upper adapter on a lower one, the one
/// named `requirer` requiring mid-shot readouts, the pair held by a user's
/// adapter.
fn through_a_held_pair(requirer: &str) -> impl Driver<Set = FakeGateSet, Output = ()> {
    let required_of = |part| {
        if part == requirer {
            MID_SHOT_READOUTS
        } else {
            Features::default()
        }
    };
    let delegating = FakeDelegatingAdapter {
        held: FakeForwardingAdapter::new("Upper")
            .requiring(required_of("Upper"))
            .through(FakeForwardingAdapter::new("Lower").requiring(required_of("Lower"))),
    };
    FakeScriptDriver::new(FakeGateSet::all(2), async |below| {
        below
            .readouts_of(&[Batch::new(&shots(1), &[FakeGate::Mz(0)])])
            .await?;
        Ok(())
    })
    .through(delegating)
}

/// A simulator of `qubits` qubits offering `features`.
fn simulator_offering(qubits: u32, features: Features) -> FakeSimulatorExecutor {
    FakeSimulatorExecutor::new(FakeGateSet::all(qubits)).with_capabilities(Capabilities {
        features,
        ..Capabilities::default()
    })
}

/// An adapter through another, the upper or the lower one requiring a feature,
/// held by a user's adapter, under a driver, on a simulator offering none: the
/// feature is checked against the executor when composed, before anything runs,
/// whichever adapter requires it. The mismatch names the adapter composition by
/// its name (`"Upper >> Lower"`), which the user's adapter gives, and the
/// executor. On a simulator offering the feature, the same composition runs.
/// One feature serves: how features combine is [`Features`](crate::Features)'
/// rule, tested with it.
#[test]
fn a_feature_required_inside_a_held_adapter_composition_is_checked_before_anything_runs() {
    let cases = [
        HeldRequirement {
            name: "the upper adapter requires it",
            requirer: "Upper",
            named: "Upper >> Lower",
        },
        HeldRequirement {
            name: "the lower adapter requires it",
            requirer: "Lower",
            named: "Upper >> Lower",
        },
    ];

    for case in cases {
        let lacking = simulator_offering(2, Features::default());
        let calls = lacking.calls();
        let composed = through_a_held_pair(case.requirer).on(lacking);
        assert_eq!(
            when_mismatched(composed),
            mismatch(case.named, "FakeSimulatorExecutor"),
            "{}",
            case.name
        );
        let calls = calls.lock().expect("no test panicked holding the log");
        assert!(calls.is_empty(), "{}: nothing ran", case.name);
        let mut runner = through_a_held_pair(case.requirer)
            .on(simulator_offering(2, MID_SHOT_READOUTS))
            .unwrap_or_else(|error| panic!("{}: {error}", case.name));
        run_once(&mut runner, None).unwrap_or_else(|error| panic!("{}: {error}", case.name));
    }
}

/// An adapter composition offers the limit on a call's shots its upper
/// adapter offers on the one its lower adapter offers, so a user's adapter
/// holding it, or a part composed above that adapter, sees the pair's
/// limit; each row reads it through a user's adapter holding the pair. On
/// a device taking one shot per call: two profilers keep it; a
/// splitter, which sends each call in several calls below and offers no
/// limit, lifts it, below a profiler or above one; and a splitter above a
/// decoder offering a limit of two lifts that one too, as the upper
/// adapter has the last word.
#[test]
fn an_adapter_composition_offers_its_upper_adapters_limit_on_its_lower_adapters() {
    let profiler = || FakeForwardingAdapter::<FakeGateSet>::new("Profiler");
    let splitter = || FakeForwardingAdapter::new("Splitter").offering(CallLimits::default());
    let (one, two) = (limit_of(1), limit_of(2));
    let rows = [
        (
            "profiler through profiler",
            profiler().through(profiler()),
            one,
        ),
        (
            "profiler through splitter",
            profiler().through(splitter()),
            CallLimits::default(),
        ),
        (
            "splitter through profiler",
            splitter().through(profiler()),
            CallLimits::default(),
        ),
        (
            "splitter through a decoder taking two",
            splitter().through(FakeForwardingAdapter::new("Decoder").offering(two)),
            CallLimits::default(),
        ),
    ];

    for (grouping, adapter, offered) in rows {
        let users_adapter = FakeDelegatingAdapter { held: adapter };

        assert_eq!(users_adapter.offered_limits(one), offered, "{grouping}");
    }
}

/// A limit of `shots` shots per call, at least one.
fn limit_of(shots: usize) -> CallLimits {
    CallLimits {
        max_shots_per_call: NonZeroUsize::new(shots),
    }
}

/// An adapter through another, called on a three-qubit simulator, then
/// finished, then called on a two-qubit one, as a user may reuse an adapter
/// across executors: the lower adapter's guard checks each call against what
/// it accepts on the executor it now runs on. So a checked call on the third
/// qubit, which ran on three qubits, is refused on two, naming the lower
/// adapter, and never reaches the simulator.
#[test]
fn a_composed_adapter_guards_its_calls_against_each_executor_it_runs_on() {
    let mut adapter = FakeForwardingAdapter::<FakeGateSet>::new("Upper")
        .through(FakeForwardingAdapter::<FakeGateSet>::new("Lower"));
    adapt_and_finish(
        &mut adapter,
        &mut FakeSimulatorExecutor::new(FakeGateSet::all(3)),
        2,
    )
    .expect("three qubits hold the call");

    let mut two_qubits = FakeSimulatorExecutor::new(FakeGateSet::all(2));
    let calls = two_qubits.calls();
    let error =
        adapt_and_finish(&mut adapter, &mut two_qubits, 2).expect_err("two qubits do not hold it");

    assert_eq!(
        (error.kind, error.part.as_str()),
        (ErrorKind::Refused(Retry::Never), "Lower")
    );
    let reached = calls
        .lock()
        .expect("no test panicked holding the log")
        .len();
    assert_eq!(reached, 0, "the refused call reaches nothing");
}

/// Calls `adapter` once on `below` with one shot's `X(qubit)`, `Mz(qubit)`,
/// checked, then finishes it, as a run's end does.
fn adapt_and_finish(
    adapter: &mut impl Adapter<Above = FakeGateSet, Below = FakeGateSet>,
    below: &mut impl Executor<Set = FakeGateSet>,
    qubit: u32,
) -> Result<(), ProtocolError> {
    let one = shots(1);
    let program = [FakeGate::X(qubit), FakeGate::Mz(qubit)];
    let call = [Batch::new(&one, &program).checked()];
    let mut replies = Replies::default();
    let poll = adapter.adapt(
        &mut Context::from_waker(Waker::noop()),
        &call,
        Seed::of_run(Some(0)),
        &mut replies,
        below,
    );
    let Poll::Ready(result) = poll else {
        panic!("a simulator replies at once");
    };
    adapter.finish(below);
    result
}

/// Two runs of one runner on `executor`: the first executes a deterministic
/// program on shot 0 and ends while the call is pending; the second reads
/// fresh shots 0 and 1, a call of another shape, which a call still
/// pending from the first run would refuse. The second run's readouts.
fn second_runs_readouts(executor: impl Executor<Set = FakeGateSet>) -> Vec<bool> {
    let mut runs = 0;
    let script = FakeScriptDriver::new(FakeGateSet::all(2), async move |below| {
        runs += 1;
        let one = shots(1);
        if runs == 1 {
            let call = [Batch::new(&one, &DETERMINISTIC)];
            let seed = below.seed();
            let mut replies = Replies::default();
            let first =
                poll_fn(|cx| Poll::Ready(below.executor().execute(cx, &call, seed, &mut replies)))
                    .await;
            assert!(first.is_pending(), "the device holds the call");
            return Ok(Vec::new());
        }
        Ok(below
            .readouts_of(&[Batch::new(&shots(2), &[FakeGate::Mz(0)])])
            .await?
            .to_vec())
    });
    let mut runner = script
        .on(executor)
        .expect("the script sends what the composition accepts");
    run_once(&mut runner, None).expect("the first run leaves its call pending");
    run_once(&mut runner, None).expect("the second run reads its shot")
}

/// A run ends with a call pending on the join between two adapters
/// composed through each other. The next run begins with none: its call
/// is not taken for the pending one, and gets its own reply (each fresh
/// qubit reads zero). That a finished adapter keeps no call pending is a
/// rule of an adapter on an executor, pinned in
/// `adapter_executor_composition_mut/tests.rs`; this pins that the pair
/// applies it to the adapter below at each run's finish.
#[test]
fn a_run_starts_with_no_call_pending_between_adapters() {
    let processor = FakeDeviceProcessor::start(2);
    let composed = FakeForwardingAdapter::<FakeGateSet>::new("Upper")
        .through(FakeForwardingAdapter::<FakeGateSet>::new("Lower"))
        .on(processor.device(FakeSimulatorExecutor::new(FakeGateSet::all(2))))
        .expect("both forward the gates");

    assert_eq!(second_runs_readouts(composed), [false, false]);
}

/// Takes a licence at its run's first call and frees it when the run
/// finishes, as an adapter that takes a decoder's only seat: while another
/// run holds the licence, it refuses for later.
struct FakeLicensedAdapter {
    /// Its name, which its refusal names.
    name: &'static str,
    /// Whether some run holds the licence.
    licence: Arc<AtomicBool>,
    /// Whether this run took the licence, so that only its taker frees it.
    taken: bool,
}

impl FakeLicensedAdapter {
    /// An adapter named `name` taking `licence` while it runs.
    fn new(name: &'static str, licence: &Arc<AtomicBool>) -> Self {
        Self {
            name,
            licence: Arc::clone(licence),
            taken: false,
        }
    }
}

impl Adapter for FakeLicensedAdapter {
    type Above = FakeGateSet;
    type Below = FakeGateSet;

    fn name(&self) -> &str {
        self.name
    }

    fn accepted_set(&self, below: &FakeGateSet) -> FakeGateSet {
        below.clone()
    }

    fn sent_set(&self, received: &FakeGateSet) -> FakeGateSet {
        received.clone()
    }

    fn adapt(
        &mut self,
        cx: &mut Context<'_>,
        call: &[Batch<'_, FakeGateSet>],
        seed: Seed,
        replies: &mut Replies<FakeGateSet>,
        below: &mut impl Executor<Set = FakeGateSet>,
    ) -> Poll<Result<(), ProtocolError>> {
        if !self.taken {
            if self.licence.swap(true, Ordering::AcqRel) {
                return Poll::Ready(Err(ProtocolError::refused(
                    Retry::Later,
                    "the licence is in use",
                )));
            }
            self.taken = true;
        }
        below.execute(cx, call, seed, replies)
    }

    fn finish(&mut self, _: &mut impl Executor<Set = FakeGateSet>) {
        if std::mem::take(&mut self.taken) {
            self.licence.store(false, Ordering::Release);
        }
    }
}

/// A run's first call through two licensed adapters, one of whose
/// licences another run holds, is refused for later, naming the adapter
/// whose licence is held.
#[test]
fn a_refusal_names_the_adapter_whose_licence_is_held() {
    for held in ["Upper", "Lower"] {
        let (error, _) = run_with_licence_held(held);

        assert_eq!(
            (error.kind, error.part.as_str()),
            (ErrorKind::Refused(Retry::Later), held),
            "{held} held"
        );
    }
}

/// A run whose first call is refused still finishes the adapters that
/// ran: the upper adapter took its licence before the lower one refused,
/// and frees it once the run finishes, so a next run can take it.
#[test]
fn a_run_finishes_an_adapter_that_ran_before_a_lower_one_refused() {
    let (_, [upper, _]) = run_with_licence_held("Lower");

    assert!(!upper.load(Ordering::Acquire), "the upper licence is free");
}

/// The error of a run of one call through an adapter named "Upper" on one
/// named "Lower", each taking a licence of its own, while another run
/// holds the licence of the adapter named `held`; and the two licences,
/// upper first, once the run finished.
fn run_with_licence_held(held: &str) -> (ProtocolError, [Arc<AtomicBool>; 2]) {
    let upper = Arc::new(AtomicBool::new(held == "Upper"));
    let lower = Arc::new(AtomicBool::new(held == "Lower"));
    let composed = FakeLicensedAdapter::new("Upper", &upper)
        .through(FakeLicensedAdapter::new("Lower", &lower))
        .on(FakeSimulatorExecutor::new(FakeGateSet::all(2)))
        .expect("the adapters forward the gates");
    let error = run_script(composed, None, async |below| {
        let one = shots(1);
        below
            .readouts_of(&[Batch::new(&one, &BELL)])
            .await
            .map(|_| ())
    })
    .expect_err("a licence is held elsewhere");
    (error, [upper, lower])
}
