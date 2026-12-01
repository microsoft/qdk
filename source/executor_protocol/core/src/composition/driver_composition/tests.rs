use crate::composition::associativity_test_scenarios::{
    Grouping, HeldRequirement, OneByOne, associativity_test_scenarios, mismatch, when_mismatched,
};
use crate::fakes::{
    FakeForwardingAdapter, FakeGate, FakeGateSet, FakeScriptDriver, FakeSimulatorExecutor,
    MID_SHOT_READOUTS, run_once, shots,
};
use crate::prelude::*;
use crate::{
    Adapter, Batch, Capabilities, Driver, ErrorKind, Executor, Features, ProtocolError, Runner,
    Seed, ShotId,
};

/// A caller reads the failed part off the error to know whom to fix: a
/// driver that cannot go on, as an interpreter whose program divides by
/// zero, sent through an adapter, fails its run naming the driver, not the
/// adapter.
#[test]
fn a_drivers_own_failure_names_the_driver_not_its_adapter() {
    let error = FakeScriptDriver::new(FakeGateSet::all(2), async |_| {
        Err::<(), _>(ProtocolError::failed("the program divides by zero"))
    })
    .named("Driver")
    .through(FakeForwardingAdapter::new("Adapter"))
    .on(FakeSimulatorExecutor::new(FakeGateSet::all(2)))
    .and_then(|mut runner| run_once(&mut runner, None))
    .expect_err("the driver fails");

    assert_eq!(
        (error.kind, error.part.as_str()),
        (ErrorKind::Failed, "Driver")
    );
}

/// A user's driver that delegates every method to a driver it holds, as
/// one that times or logs another does: the protocol drives the held driver
/// as any driver, through its `drive`, and the delegating driver states the
/// features the held driver requires.
struct FakeDelegatingDriver<D> {
    /// The driver it runs.
    held: D,
}

impl<D: Driver> Driver for FakeDelegatingDriver<D> {
    type Set = D::Set;
    type Output = D::Output;

    fn sent_set(&self) -> &D::Set {
        self.held.sent_set()
    }

    fn drive(
        &mut self,
        shots: &[ShotId],
        seed: Seed,
        below: &mut impl Executor<Set = D::Set>,
    ) -> impl Future<Output = Result<Vec<D::Output>, ProtocolError>> {
        self.held.drive(shots, seed, below)
    }

    fn name(&self) -> &str {
        self.held.name()
    }

    fn required_features(&self) -> Features {
        self.held.required_features()
    }
}

/// A driver through an adapter, held by a user's driver: a driver
/// composition is a driver, so it is driven as one.
struct HeldByAUsersDriver;

impl Grouping for HeldByAUsersDriver {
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
        FakeDelegatingDriver {
            held: driver.through(adapter),
        }
        .on(executor)
    }
}

/// A driver composition is a driver: held by a user's driver, as one that
/// times or logs it, it runs each scenario as its parts composed one by one
/// do. An error names the part that made it; a refusal stays one
/// only while nothing of its call ran, in this call and this run; and the
/// run ends its shots through the adapter, then finishes it, even when its
/// future is dropped mid-call.
#[test]
fn a_driver_composed_through_an_adapter_runs_as_its_parts_one_by_one_when_driven() {
    for scenario in associativity_test_scenarios(&OneByOne) {
        assert_eq!(
            scenario.observed, scenario.expected,
            "one by one: {}",
            scenario.name
        );
    }
    for scenario in associativity_test_scenarios(&HeldByAUsersDriver) {
        assert_eq!(
            scenario.observed, scenario.expected,
            "held by a user's driver: {}",
            scenario.name
        );
    }
}

/// A driver making one call, named `"Driver"`, through an adapter named
/// `"Adapter"`, the one named `requirer` requiring mid-shot readouts, the
/// two held by a user's driver.
fn a_held_pair(requirer: &str) -> impl Driver<Set = FakeGateSet> {
    let required_of = |part| {
        if part == requirer {
            MID_SHOT_READOUTS
        } else {
            Features::default()
        }
    };
    let driver = FakeScriptDriver::new(FakeGateSet::all(2), async |below| {
        below
            .readouts_of(&[Batch::new(&shots(1), &[FakeGate::Mz(0)])])
            .await?;
        Ok(())
    })
    .named("Driver")
    .requiring(required_of("Driver"))
    .through(FakeForwardingAdapter::new("Adapter").requiring(required_of("Adapter")));
    FakeDelegatingDriver { held: driver }
}

/// A driver through an adapter, one of the two requiring a feature, held by
/// a user's driver, on a simulator offering none: the feature is checked
/// against the executor when composed, before anything runs, whichever part
/// requires it. The mismatch names the driver composition by its name
/// (`"Driver >> Adapter"`), which the user's driver gives, and the
/// executor. How
/// features combine is [`Features`](crate::Features)' rule, tested with it.
#[test]
fn a_feature_required_inside_a_held_driver_composition_is_checked_before_anything_runs() {
    let cases = [
        HeldRequirement {
            name: "the driver requires it",
            requirer: "Driver",
            named: "Driver >> Adapter",
        },
        HeldRequirement {
            name: "the adapter requires it",
            requirer: "Adapter",
            named: "Driver >> Adapter",
        },
    ];

    for case in cases {
        let lacking = FakeSimulatorExecutor::new(FakeGateSet::all(2))
            .with_capabilities(Capabilities::default());
        let calls = lacking.calls();
        let composed = a_held_pair(case.requirer).on(lacking);
        assert_eq!(
            when_mismatched(composed),
            mismatch(case.named, "FakeSimulatorExecutor"),
            "{}",
            case.name
        );
        let calls = calls.lock().expect("no test panicked holding the log");
        assert!(calls.is_empty(), "{}: nothing ran", case.name);
    }
}
