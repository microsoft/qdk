use std::future::poll_fn;
use std::pin::pin;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::task::{Context, Waker};

use crate::fakes::{
    BELL, FakeCoinFlipperExecutor, FakeExclusiveDeviceExecutor, FakeFlip, FakeGateSet,
    FakeHoldingDeviceExecutor, FakeRecords, FakeScriptBelow, FakeSimulatorExecutor, FakeTold,
    records, run_script,
};
use crate::prelude::*;
use crate::protocol_contract::ProtocolContract;
use crate::{
    Batch, Driver, ErrorKind, Executor, ProtocolError, Replies, Retry, Runner, Seed, ShotId,
    ShotSet, block_on, readouts_by_shot,
};

/// Samples the Bell program: each shot's two readouts, random and equal.
struct FakeBellSamplerDriver(FakeGateSet);

impl Driver for FakeBellSamplerDriver {
    type Set = FakeGateSet;
    type Output = Vec<bool>;

    fn sent_set(&self) -> &FakeGateSet {
        &self.0
    }

    async fn drive(
        &mut self,
        shots: &[ShotId],
        seed: Seed,
        below: &mut impl Executor<Set = FakeGateSet>,
    ) -> Result<FakeRecords, ProtocolError> {
        let call = [Batch::new(shots, &BELL)];
        let mut replies = Replies::default();
        poll_fn(|cx| below.execute(cx, &call, seed, &mut replies)).await?;
        Ok(readouts_by_shot(&call, &self.0, replies.reply().readouts)
            .map(|(_, readouts)| readouts.to_vec())
            .collect())
    }
}

/// The Bell sampler composed on `device`.
fn sampler_on(device: impl Executor<Set = FakeGateSet>) -> impl Runner<Output = Vec<bool>> {
    FakeBellSamplerDriver(FakeGateSet::all(2))
        .on(device)
        .expect("the sampler fits the device")
}

/// The Bell sampler on a two-qubit simulator.
fn sampler() -> impl Runner<Output = Vec<bool>> {
    sampler_on(FakeSimulatorExecutor::new(FakeGateSet::all(2)))
}

/// The records of one run of `shots` with `seed`.
fn sampled(
    runner: &mut impl Runner<Output = Vec<bool>>,
    shots: impl IntoIterator<Item = u32>,
    seed: impl Into<Option<u64>>,
) -> FakeRecords {
    block_on(runner.run(&ShotSet::ids(shots), seed)).expect("the run records")
}

/// With a fixed seed, a shot records the same whatever run it comes in.
/// Each case runs shots in pieces, every run with the seed 7 or 42, and
/// concatenates their records in the set's order:
///
/// - a shot of a 32-shot run went wrong, and a developer reruns it alone;
///   a Bell pair records one random bit, so each of the 32 is rerun;
/// - a caller splits a set between two devices, even shots on one and odd
///   on the other;
/// - a caller cuts sixteen shots into jobs of seven, on the smallest
///   executor, a coin flipper: eight flips per shot;
/// - an estimate that has not converged after 1000 shots asks the same
///   runner for 1000 more.
#[test]
fn a_shot_records_the_same_in_any_run_with_the_same_seed() {
    let cases = [
        Pieces {
            case: "each shot rerun alone",
            run: || {
                let alone = (0..32).flat_map(|shot| sampled(&mut sampler(), [shot], 7));
                (alone.collect(), sampled(&mut sampler(), 0..32, 7))
            },
        },
        Pieces {
            case: "evens and odds on two devices",
            run: || {
                let (evens, odds) = (|| (0..32).step_by(2), || (1..32).step_by(2));
                let mut split = sampled(&mut sampler(), evens(), 7);
                split.extend(sampled(&mut sampler(), odds(), 7));
                (
                    split,
                    sampled(&mut sampler(), [evens(), odds()].into_iter().flatten(), 7),
                )
            },
        },
        Pieces {
            case: "jobs of 7 shots",
            run: flips_in_jobs_of_seven,
        },
        Pieces {
            case: "1000 more shots on the same runner",
            run: || {
                let mut rounds = sampler();
                let mut more = sampled(&mut rounds, 0..1000, 7);
                more.extend(sampled(&mut rounds, 1000..2000, 7));
                (more, sampled(&mut sampler(), 0..2000, 7))
            },
        },
    ];

    for Pieces { case, run } in cases {
        let (pieces, whole) = run();
        assert_eq!(pieces, whole, "{case}");
    }
}

/// A case of the replay table: a name, and the records of its shots run
/// in pieces beside those of one run of them all.
struct Pieces {
    /// The case's name.
    case: &'static str,
    /// The records in pieces, then those of one run.
    run: fn() -> (FakeRecords, FakeRecords),
}

/// Sixteen shots' flips, run in jobs of seven shots, beside one run of
/// all sixteen.
fn flips_in_jobs_of_seven() -> (FakeRecords, FakeRecords) {
    let all: Vec<_> = (0..16).map(ShotId).collect();
    let jobs = all.chunks(7).flat_map(flips_of).collect();
    (jobs, flips_of(&all))
}

/// Eight flips of each of `shots`, in one call of a run seeded 42: one
/// record per shot.
fn flips_of(shots: &[ShotId]) -> FakeRecords {
    let flips = run_script(FakeCoinFlipperExecutor::new(), Some(42), async |below| {
        Ok(below
            .readouts_of(&[Batch::new(shots, &[FakeFlip; 8])])
            .await?
            .to_vec())
    })
    .expect("the flipper runs");
    flips.chunks(8).map(<[bool]>::to_vec).collect()
}

/// A run cancelled while its call waits on the device, and a run the
/// device fails, leave the runner as it was: the next run records what a
/// fresh runner records. The cancelled run has another seed: a reply it
/// left held would differ.
#[test]
fn a_runner_reused_after_a_dropped_or_failed_run_records_what_a_fresh_one_records() {
    let device = FakeHoldingDeviceExecutor::new(&FakeTold::default()).holding();
    let (released, broken) = (Arc::clone(&device.released), Arc::clone(&device.broken));
    let mut runner = sampler_on(device);
    let fresh = sampled(&mut sampler(), 0..4, 7);
    let shots = ShotSet::ids(0..4);

    {
        let mut cancelled = pin!(runner.run(&shots, 8));
        let mut cx = Context::from_waker(Waker::noop());
        assert!(cancelled.as_mut().poll(&mut cx).is_pending());
    }
    released.store(true, Ordering::Relaxed);
    let after_drop = sampled(&mut runner, 0..4, 7);
    broken.store(true, Ordering::Relaxed);
    let failed = block_on(runner.run(&shots, 7)).expect_err("the device broke");
    assert!(
        failed.ends_the_run(),
        "the broken device fails the run: {failed}"
    );
    broken.store(false, Ordering::Relaxed);
    let after_failure = sampled(&mut runner, 0..4, 7);

    assert_eq!(after_drop, fresh);
    assert_eq!(after_failure, fresh);
}

/// Without a seed, each run draws its own: a caller that asks twice for
/// fresh samples gets two.
#[test]
fn two_unseeded_runs_draw_different_seeds() {
    let mut runner = sampler();

    let first = sampled(&mut runner, 0..64, None);

    assert_ne!(first, sampled(&mut runner, 0..64, None));
}

/// A fixed seed promises that a rerun records the same: a device that
/// cannot replay serves unseeded runs only, and a seeded run is refused as
/// a mismatch before any call reaches it. What the refusal states is pinned
/// in `protocol_contract/run_time/per_run/tests.rs`.
#[test]
fn a_seeded_run_on_an_executor_that_cannot_replay_is_refused_before_any_call() {
    let mut device = FakeSimulatorExecutor::new(FakeGateSet::all(2));
    device.capabilities.features.replay = false;
    let calls = device.calls();
    let calls_made = || calls.lock().expect("the recorder works").len();
    let mut runner = sampler_on(device);
    let shots = ShotSet::ids(0..4);
    block_on(runner.run(&shots, None)).expect("an unseeded run needs no replay");
    let calls_unseeded = calls_made();

    let refused = block_on(runner.run(&shots, 7)).expect_err("a seeded run needs replay");

    assert_eq!(refused.kind, ErrorKind::Mismatch);
    assert_eq!(calls_made(), calls_unseeded, "no call reached the device");
}

/// Gives a fixed number of records for the whole run, whatever the shots.
struct FakeRecordsPerRunDriver {
    /// The set it sends.
    set: FakeGateSet,
    /// How many copies of the run's records it gives.
    count: usize,
}

impl Driver for FakeRecordsPerRunDriver {
    type Set = FakeGateSet;
    type Output = Vec<bool>;

    fn sent_set(&self) -> &FakeGateSet {
        &self.set
    }

    async fn drive(
        &mut self,
        shots: &[ShotId],
        seed: Seed,
        below: &mut impl Executor<Set = FakeGateSet>,
    ) -> Result<FakeRecords, ProtocolError> {
        let records = records(&mut FakeScriptBelow::new(below, seed), &BELL, shots).await?;
        Ok(vec![records.concat(); self.count])
    }
}

/// A caller pairs each output with its shot: a driver that gives another
/// count fails its run, naming the driver and the contract. Which counts
/// pass is pinned in `composition/terminal_composition/tests.rs`.
#[test]
fn a_driver_giving_other_than_one_output_per_shot_fails_its_run() {
    let mut runner = FakeRecordsPerRunDriver {
        set: FakeGateSet::all(2),
        count: 1,
    }
    .on(FakeSimulatorExecutor::new(FakeGateSet::all(2)))
    .expect("the driver fits");

    let error = block_on(runner.run(&ShotSet::ids(0..4), None)).expect_err("the outputs miscount");

    assert_eq!(
        (error.kind, error.part.as_str()),
        (ErrorKind::Failed, "FakeRecordsPerRunDriver")
    );
    assert!(
        ProtocolContract::OneOutputPerShot.is_named_in(&error.message),
        "{error}"
    );
}

/// A run's parts acquire what they hold at its first call, made once the
/// run is polled: a caller that drops it before (a cancelled request)
/// calls no part, so an exclusive device is never taken.
#[test]
fn a_run_dropped_before_it_is_polled_calls_no_part() {
    let taken = Arc::new(AtomicBool::new(false));
    let mut runner = sampler_on(FakeExclusiveDeviceExecutor::new(&taken));

    drop(runner.run(&ShotSet::ids([0]), 7));

    assert!(!taken.load(Ordering::Acquire));
}

/// A busy device refuses a run's first call, to retry later; the caller
/// gets that refusal as the device gave it, so it may retry the run
/// once the device is free. The device is taken by another run, then
/// freed.
#[test]
fn a_busy_devices_refusal_reaches_the_caller_to_retry_later() {
    let taken = Arc::new(AtomicBool::new(true));
    let mut runner = sampler_on(FakeExclusiveDeviceExecutor::new(&taken));

    let refused =
        block_on(runner.run(&ShotSet::ids([0]), 7)).expect_err("another run holds the device");

    assert_eq!(
        (refused.kind, refused.part.as_str()),
        (
            ErrorKind::Refused(Retry::Later),
            "FakeExclusiveDeviceExecutor"
        )
    );
    taken.store(false, Ordering::Release);
    assert_eq!(sampled(&mut runner, [0], 7).len(), 1);
}
