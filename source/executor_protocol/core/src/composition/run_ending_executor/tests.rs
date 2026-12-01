use std::future::poll_fn;
use std::panic::{self, AssertUnwindSafe};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::task::{Context, Poll, Waker, ready};

use super::RunEndingExecutor;
use crate::composition::fakes::{FIXED_SEED, FakeEndRecordingExecutor, FakeEnded};
use crate::fakes::{
    BELL, FakeExclusiveDeviceExecutor, FakeForwardingAdapter, FakeGate, FakeGateSet,
    FakeScriptBelow, FakeSimulatorExecutor, FakeTellingExecutor, FakeTold, run_script, shots,
};
use crate::prelude::*;
use crate::{Adapter, Batch, ErrorKind, Executor, ProtocolError, Replies, Seed, ShotId};

/// A run's `end_shots` reaches its executor: the device frees the state of
/// the ended shots it held, which restart; the shots not ended continue.
/// Which ids a run holds, and so tells its composition to end, is pinned in
/// `composition/run_ending_executor/live_shots/tests.rs`.
#[test]
fn ending_shots_frees_their_state_and_only_theirs() {
    let prepared = [0, 1, 2];
    let ended = [1, 5];
    let simulator = FakeSimulatorExecutor::new(FakeGateSet::all(1));
    let held = simulator.held_states();

    let scenario = async |below: &mut FakeScriptBelow<'_, FakeGateSet>| {
        prepare_ones(below, &prepared).await;
        let before = held.load(Ordering::Relaxed);

        let ended_ids: Vec<_> = ended.iter().copied().map(ShotId).collect();
        below.end_shots(&ended_ids);

        assert_eq!(
            held.load(Ordering::Relaxed),
            before - 1,
            "only shot 1 was held"
        );
        let shots: Vec<_> = prepared.iter().copied().map(ShotId).collect();
        let readouts = below
            .readouts_of(&[Batch::new(&shots, &[FakeGate::Mz(0)])])
            .await
            .expect("each shot can continue or restart");
        assert!(
            readouts
                .iter()
                .copied()
                .eq(shots.iter().map(|id| !ended.contains(&id.0)))
        );
        Ok(())
    };
    run_script(simulator, None, scenario).expect("the set fits");
    assert_eq!(held.load(Ordering::Relaxed), 0);
}

/// A driver that finishes the executor below mid-run would end it while
/// its run still sends calls: the run finishes it when it ends, after
/// ending its shots, so a `finish` made through the run is ignored. The
/// executor below still runs the next call, and is finished once, at the
/// run's end.
/// The adapter's version of the rule is pinned in
/// `composition/shot_state_change_tracking_executor/tests.rs`.
#[test]
fn a_finish_made_through_a_run_is_ignored_until_the_run_ends() {
    let told = FakeTold::default();
    let device = FakeTellingExecutor::new(FakeSimulatorExecutor::new(FakeGateSet::all(2)), &told);
    let mut run = RunEndingExecutor::new(device, Executor::finish);

    assert!(execute_bell(&mut run, 0).is_ready(), "the first call runs");
    run.finish();
    assert!(
        execute_bell(&mut run, 1).is_ready(),
        "the parts below still run the next call"
    );
    let told_mid_run = told.lock().expect("no test thread panicked").clone();
    drop(run);

    assert!(
        told_mid_run.is_empty(),
        "nothing was finished mid-run: {told_mid_run:?}"
    );
    assert_eq!(
        *told.lock().expect("no test thread panicked"),
        ["Executor end 0 1", "Executor finish"]
    );
}

/// Executes Bell on `shot`, seeded 0, through `executor`, once.
fn execute_bell(
    executor: &mut impl Executor<Set = FakeGateSet>,
    shot: u32,
) -> Poll<Result<(), ProtocolError>> {
    executor.execute(
        &mut Context::from_waker(Waker::noop()),
        &[Batch::new(&[ShotId(shot)], &BELL)],
        Seed(0),
        &mut Replies::default(),
    )
}

/// Prepares a one on qubit 0 of each shot of `prepared`, in one call.
async fn prepare_ones(below: &mut FakeScriptBelow<'_, FakeGateSet>, prepared: &[u32]) {
    let prepare_one = [FakeGate::Reset(0), FakeGate::X(0)];
    let ids: Vec<_> = prepared.iter().copied().map(ShotId).collect();
    below
        .readouts_of(&[Batch::new(&ids, &prepare_one)])
        .await
        .expect("each prepared shot holds a one");
}

/// Gives its first call a fault, then runs every later call.
struct FakeFaultAtFirstCallExecutor {
    /// What runs the calls after the first.
    simulator: FakeSimulatorExecutor,
    /// The first call's fault, until it is given.
    fault: Option<ProtocolError>,
}

impl FakeFaultAtFirstCallExecutor {
    /// A two-qubit device whose first call meets `fault`.
    fn new(fault: ProtocolError) -> Self {
        Self {
            simulator: FakeSimulatorExecutor::new(FakeGateSet::all(2)),
            fault: Some(fault),
        }
    }
}

impl Executor for FakeFaultAtFirstCallExecutor {
    type Set = FakeGateSet;

    fn accepted_set(&self) -> &FakeGateSet {
        self.simulator.accepted_set()
    }

    fn execute(
        &mut self,
        cx: &mut Context<'_>,
        call: &[Batch<'_, FakeGateSet>],
        seed: Seed,
        replies: &mut Replies<FakeGateSet>,
    ) -> Poll<Result<(), ProtocolError>> {
        match self.fault.take() {
            Some(fault) => Poll::Ready(Err(fault)),
            None => self.simulator.execute(cx, call, seed, replies),
        }
    }
}

/// A run keeps the failure that ended it: after a power glitch fails a
/// call, the device's state is unknown, so every later call of the run
/// gets the same failure, naming the same part. A profiler passing the
/// calls through changes nothing. Which errors end a run is pinned in
/// `composition/run_ending_executor/run_failure/tests.rs`.
#[test]
fn a_failure_is_given_to_every_later_call_of_the_run() {
    let glitch = ProtocolError::failed("the device's power glitched");
    let device = || FakeFaultAtFirstCallExecutor::new(glitch.clone());
    let profiled = FakeForwardingAdapter::new("ProfilerAdapter")
        .on(device())
        .expect("a profiler fits any device");
    for (above, (first, later)) in [
        ("nothing", first_and_later_errors(device())),
        ("a profiler", first_and_later_errors(profiled)),
    ] {
        assert_eq!(first.kind, ErrorKind::Failed, "{above} above");
        assert_eq!(
            later.map(|later| (later.kind, later.part.clone())),
            Some((first.kind, first.part.clone())),
            "{above} above"
        );
    }
}

/// Runs two one-shot calls on `executor`: the first call's error, and the
/// later call's, if any.
fn first_and_later_errors(
    executor: impl Executor<Set = FakeGateSet>,
) -> (ProtocolError, Option<ProtocolError>) {
    run_script(executor, None, async |below| {
        let first = below
            .readouts_of(&[Batch::new(&shots(1), &BELL)])
            .await
            .expect_err("the first call meets the fault");
        let later = below
            .readouts_of(&[Batch::new(&shots(1), &BELL)])
            .await
            .err();
        Ok((first, later))
    })
    .expect("the script catches the errors")
}

/// A run ends, at its end, the shots its calls reached, also when it does
/// not end as its script does. Each scenario sends shot 0, then shot 1:
///
/// - a run ends with shot 1's call pending, past the device: both shots
///   are ended, replied to or not;
/// - an adapter panics in `adapt` after shot 1's call reached the device:
///   the run unwinds, and still ends both shots.
///
/// Which calls leave their shots to be ended, each once, is pinned in
/// `composition/run_ending_executor/live_shots/tests.rs`.
#[test]
fn a_run_ends_the_shots_its_calls_reached_however_it_ends() {
    let scenarios = [
        Ends {
            scenario: "ended with a call pending",
            run: ended_with_a_call_pending,
            ended: &[0, 1],
        },
        Ends {
            scenario: "an adapter panics after sending",
            run: panicking_after_sending,
            ended: &[0, 1],
        },
    ];

    for Ends {
        scenario,
        run,
        ended,
    } in scenarios
    {
        let simulator = FakeSimulatorExecutor::new(FakeGateSet::all(2));
        let held = simulator.held_states();
        let ends = FakeEnded::default();

        run(FakeEndRecordingExecutor::new(simulator, &ends));

        let mut told = ends.take().concat();
        told.sort_unstable();
        assert_eq!(told, ended, "{scenario}");
        assert_eq!(held.load(Ordering::Relaxed), 0, "{scenario}");
    }
}

/// A scenario of the shot-ending table: what it does to a device, and the
/// shots the run tells it to end.
struct Ends {
    /// The scenario's name.
    scenario: &'static str,
    /// What it does with the device.
    run: fn(FakeEndRecordingExecutor),
    /// The shots the run ends.
    ended: &'static [u32],
}

/// Ends with shot 0 replied to and shot 1's call pending in an adapter,
/// past the device.
fn ended_with_a_call_pending(device: FakeEndRecordingExecutor) {
    let stalling = FakeStallingAdapter::on_shot(ShotId(1))
        .on(device)
        .expect("the adapter forwards the gates");
    run_script(stalling, FIXED_SEED, async |below| {
        below
            .readouts_of(&[Batch::new(&[ShotId(0)], &BELL)])
            .await
            .expect("the device now holds the shot");
        assert!(
            poll_once(below, &[Batch::new(&[ShotId(1)], &BELL)])
                .await
                .is_pending()
        );
        Ok(())
    })
    .expect("the sets fit");
}

/// Executes `call` once on the executor `below` holds: what it returned.
async fn poll_once(
    below: &mut FakeScriptBelow<'_, FakeGateSet>,
    call: &[Batch<'_, FakeGateSet>],
) -> Poll<Result<(), ProtocolError>> {
    let seed = below.seed();
    let mut replies = Replies::default();
    poll_fn(|cx| Poll::Ready(below.executor().execute(cx, call, seed, &mut replies))).await
}

/// Forwards each call below, and leaves a call on `stalled` pending once
/// the part below has run it, as an adapter waiting on a decoder that
/// never answers.
struct FakeStallingAdapter {
    /// The shot whose calls it leaves pending; every shot when `None`.
    stalled: Option<ShotId>,
}

impl FakeStallingAdapter {
    /// Leaves pending the calls on `shot`.
    fn on_shot(shot: ShotId) -> Self {
        Self {
            stalled: Some(shot),
        }
    }

    /// Leaves every call pending.
    fn on_every_shot() -> Self {
        Self { stalled: None }
    }
}

impl Adapter for FakeStallingAdapter {
    type Above = FakeGateSet;
    type Below = FakeGateSet;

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
        ready!(below.execute(cx, call, seed, replies))?;
        let stalls = self
            .stalled
            .is_none_or(|shot| call.iter().any(|batch| batch.shots.contains(&shot)));
        if stalls {
            Poll::Pending
        } else {
            Poll::Ready(Ok(()))
        }
    }
}

/// Shot 0 is replied to, then an adapter panics having sent shot 1 below.
fn panicking_after_sending(device: FakeEndRecordingExecutor) {
    let composed = FakePanickingAfterSendingAdapter
        .on(device)
        .expect("the adapter forwards the gates");
    let unwound = panic::catch_unwind(AssertUnwindSafe(|| {
        run_script(composed, FIXED_SEED, async |below| {
            below
                .readouts_of(&[Batch::new(&[ShotId(0)], &BELL)])
                .await
                .expect("the adapter forwards shot 0");
            below
                .readouts_of(&[Batch::new(&[ShotId(1)], &BELL)])
                .await
                .map(<[bool]>::to_vec)
        })
    }));
    assert!(unwound.is_err(), "the adapter panics on shot 1");
}

/// Forwards each call, and panics in `adapt` once a call on shot 1 has
/// reached the part below, as an adapter with a bug in its bookkeeping.
struct FakePanickingAfterSendingAdapter;

impl Adapter for FakePanickingAfterSendingAdapter {
    type Above = FakeGateSet;
    type Below = FakeGateSet;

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
        ready!(below.execute(cx, call, seed, replies))?;
        assert!(
            !call.iter().any(|batch| batch.shots.contains(&ShotId(1))),
            "the adapter's bookkeeping broke on shot 1"
        );
        Poll::Ready(Ok(()))
    }
}

/// How a run on an exclusive device ends, after its first call took the
/// device.
#[derive(Clone, Copy, Debug)]
enum RunEnding {
    /// The run ends with its call still pending.
    CallPending,
    /// An adapter fails while building the call's reply.
    AdapterFails,
    /// An adapter panics while building the call's reply.
    AdapterPanics,
}

impl RunEnding {
    /// Runs one call on an exclusive device, which `taken` marks while a
    /// run holds it, ending the run as this says.
    fn run_on(self, taken: &Arc<AtomicBool>) {
        let device = FakeExclusiveDeviceExecutor::new(taken);
        let fault = match self {
            Self::CallPending => {
                let stalling = FakeStallingAdapter::on_every_shot()
                    .on(device)
                    .expect("the adapter forwards the gates");
                run_script(stalling, None, async |below| {
                    let call = [Batch::new(&[ShotId(5)], &[FakeGate::Mz(0)])];
                    assert!(poll_once(below, &call).await.is_pending());
                    Ok(())
                })
                .expect("the device accepts the call");
                return;
            }
            Self::AdapterFails => CalibrationFault::Missing,
            Self::AdapterPanics => CalibrationFault::Panic,
        };
        let composed = FakeUncalibratedAdapter(fault)
            .on(device)
            .expect("compatible gate sets");
        let ran = panic::catch_unwind(AssertUnwindSafe(|| {
            run_script(composed, None, async |below| {
                below
                    .readouts_of(&[Batch::new(&shots(1), &BELL)])
                    .await
                    .map(<[bool]>::to_vec)
            })
        }));
        assert!(!matches!(ran, Ok(Ok(_))), "calibration cannot complete");
    }
}

/// How an adapter's first reply goes wrong.
#[derive(Clone, Copy, Debug)]
enum CalibrationFault {
    Missing,
    Panic,
}

/// A detector that sends its first call below, then finds while building
/// the reply that its calibration fails, as its fault says.
struct FakeUncalibratedAdapter(CalibrationFault);

impl Adapter for FakeUncalibratedAdapter {
    type Above = FakeGateSet;
    type Below = FakeGateSet;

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
        ready!(below.execute(cx, call, seed, replies))?;
        match self.0 {
            CalibrationFault::Missing => Poll::Ready(Err(ProtocolError::failed(
                "the detector has no calibration",
            ))),
            CalibrationFault::Panic => panic!("broken calibration"),
        }
    }
}

/// An exclusive device is taken at a run's first call, and refuses another
/// run's call while taken. A run that ends after its call took the device
/// hands it back however it ends: with its call still pending, or with an
/// adapter above the device failing or panicking on its first reply.
#[test]
fn a_run_releases_the_device_it_acquired_however_it_ends() {
    for ending in [
        RunEnding::CallPending,
        RunEnding::AdapterFails,
        RunEnding::AdapterPanics,
    ] {
        let taken = Arc::new(AtomicBool::new(false));

        ending.run_on(&taken);

        let next = run_script(
            FakeExclusiveDeviceExecutor::new(&taken),
            None,
            async |below| {
                below
                    .readouts_of(&[Batch::new(&shots(1), &BELL)])
                    .await
                    .map(<[bool]>::to_vec)
            },
        );
        assert!(
            next.is_ok(),
            "the next run's call takes the device after {ending:?}"
        );
    }
}
