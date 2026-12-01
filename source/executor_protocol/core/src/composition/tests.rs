use serde::{Deserialize, Serialize};

use crate::composition::fakes::{FIXED_SEED, FakeDeviceProcessor, all_on_this_thread};
use crate::fakes::{
    BELL, FakeForwardingAdapter, FakeGate, FakeGateSet, FakeRecords, FakeScriptBelow,
    FakeScriptDriver, FakeSimulatorExecutor, records, run_once, run_script, shots,
};
use crate::prelude::*;
use crate::{
    Adapter, Batch, Driver, Executor, InstructionSet, ProtocolError, Replies, Runner, Seed, ShotId,
    ShotSet,
};
use std::future::poll_fn;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::task::{Context, Poll};

/// Records the seed each call brings, and forwards the call.
struct FakeSeedReadingAdapter {
    /// The seeds read, one per call.
    seen: Arc<Mutex<Vec<Seed>>>,
}

impl Adapter for FakeSeedReadingAdapter {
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
        self.seen.lock().expect("no reader panics").push(seed);
        below.execute(cx, call, seed, replies)
    }
}

/// Where the seed reader sits in a run seeded 7.
#[derive(Clone, Copy, Debug)]
enum ReaderPlace {
    /// Composed directly on the simulator.
    OnTheExecutor,
    /// Composed on a forwarding adapter, on the simulator.
    OnAnAdapter,
}

/// The seed a script reads in one call of a run seeded 7, and the seeds the
/// reader read below it, placed at `place`.
fn seeds_read(place: ReaderPlace) -> (Seed, Vec<Seed>) {
    let seen = Arc::new(Mutex::new(Vec::new()));
    let reader = FakeSeedReadingAdapter {
        seen: Arc::clone(&seen),
    };
    let script = FakeScriptDriver::new(FakeGateSet::all(2), async |below| {
        below.readouts_of(&[Batch::new(&shots(1), &BELL)]).await?;
        Ok(below.seed())
    });
    let simulator = FakeSimulatorExecutor::new(FakeGateSet::all(2));
    let forwarding = FakeForwardingAdapter::new("FakeForwardingAdapter");
    let driver_seed = match place {
        ReaderPlace::OnTheExecutor => {
            let mut runner = script
                .on(reader.on(simulator).expect("the reader forwards the gates"))
                .expect("the script sends what the reader accepts");
            run_once(&mut runner, Some(7))
        }
        ReaderPlace::OnAnAdapter => {
            let mut runner = script
                .through(reader.through(forwarding))
                .on(simulator)
                .expect("the adapters forward the gates");
            run_once(&mut runner, Some(7))
        }
    }
    .expect("the run records");
    let read_below = seen.lock().expect("no reader panics").clone();
    (driver_seed, read_below)
}

/// Every part draws from the run's seed: an adapter that draws noise reads
/// below it the seed the driver reads above it, however many parts sit
/// between it and the executor. Otherwise it would draw the same noise in
/// runs seeded apart.
#[test]
fn an_adapter_reads_the_runs_seed_below_it() {
    for place in [ReaderPlace::OnTheExecutor, ReaderPlace::OnAnAdapter] {
        let (driver_seed, read_below) = seeds_read(place);
        assert_eq!(read_below, [driver_seed], "{place:?}");
    }
}

/// The gates of a streamed program.
const PROGRAM_GATES: usize = 4_096;
/// The gates of each call that streams it.
const CHUNK_GATES: usize = 64;

/// A program as a generator would stream it: never held whole by the sender.
fn long_program() -> impl Iterator<Item = FakeGate> {
    [
        FakeGate::X(0),
        FakeGate::Mz(0),
        FakeGate::H(1),
        FakeGate::Mz(1),
    ]
    .into_iter()
    .cycle()
    .take(PROGRAM_GATES)
}

/// Sends `shots` the long program in calls of [`CHUNK_GATES`], one after
/// another: every readout, chunk after chunk.
async fn streamed(below: &mut FakeScriptBelow<'_, FakeGateSet>, shots: &[ShotId]) -> Vec<bool> {
    let mut program = long_program().peekable();
    let mut chunk = Vec::with_capacity(CHUNK_GATES);
    let mut readouts = Vec::new();
    while program.peek().is_some() {
        chunk.clear();
        chunk.extend(program.by_ref().take(CHUNK_GATES));
        let call = [Batch::new(shots, &chunk)];
        readouts.extend_from_slice(
            below
                .readouts_of(&call)
                .await
                .expect("the executor runs the chunk"),
        );
    }
    readouts
}

/// Each shot's records, from the readouts of a streamed program, whose
/// every chunk holds each shot's readouts in turn.
fn by_shot(chunked: &[bool], shot_count: usize) -> FakeRecords {
    let per_chunk = chunked.len() / (PROGRAM_GATES / CHUNK_GATES);
    let per_shot_in_chunk = per_chunk / shot_count;
    (0..shot_count)
        .map(|shot| {
            chunked
                .chunks(per_chunk)
                .flat_map(|chunk| &chunk[shot * per_shot_in_chunk..][..per_shot_in_chunk])
                .copied()
                .collect()
        })
        .collect()
}

/// Each shot's records when its whole program is one call.
fn one_call_records(set: &FakeGateSet, shots: &[ShotId]) -> FakeRecords {
    let whole: Vec<FakeGate> = long_program().collect();
    run_script(
        FakeSimulatorExecutor::new(set.clone()),
        FIXED_SEED,
        async |below| records(below, &whole, shots).await,
    )
    .expect("the simulator runs")
}

/// A driver may stream a long program to the device in short calls (a
/// generator that never holds the program whole). Shots keep their state
/// from one call to the next, and the run ends none between calls, so the
/// streamed program records what one call holding it records. The program
/// is [`PROGRAM_GATES`] gates, 4,096, sent in calls of [`CHUNK_GATES`], 64:
/// 4,096 / 64 = 64 calls, each on the same four shots.
#[test]
fn a_program_streamed_in_chunks_records_what_one_call_records() {
    let set = FakeGateSet::all(2);
    let shots = shots(4);
    let expected = one_call_records(&set, &shots);
    let device = FakeSimulatorExecutor::new(set.clone());

    let chunked = run_script(device, FIXED_SEED, async |below| {
        Ok(streamed(below, &shots).await)
    })
    .expect("the driver's set fits");

    assert_eq!(by_shot(&chunked, shots.len()), expected);
}

/// How many programs a service streams at once.
const STREAMS: usize = 64;

/// A service streams 64 programs to a device that replies from its own
/// processor. Waiting for a reply blocks no thread, so the 64 streams
/// share the caller's thread, and each has its call in the device at once.
/// Interleaved so, each stream records what one stream alone records.
#[test]
fn streams_sharing_one_thread_are_all_in_the_device_at_once() {
    let set = FakeGateSet::all(2);
    let shots = shots(4);
    let processor = FakeDeviceProcessor::start(STREAMS);
    let mut runners: Vec<_> = (0..STREAMS)
        .map(|_| {
            FakeScriptDriver::new(set.clone(), async |below| Ok(streamed(below, &shots).await))
                .on(processor.device(FakeSimulatorExecutor::new(set.clone())))
                .expect("the driver's set fits")
        })
        .collect();
    // Each stream's script sends its four shots itself, as `FakeScriptDriver`
    // allows: the run's one shot only starts the script.
    let one_shot = ShotSet::ids([0]);
    let streams: Vec<_> = runners
        .iter_mut()
        .map(|runner| runner.run(&one_shot, FIXED_SEED))
        .collect();

    let per_stream = all_on_this_thread(streams);

    assert_eq!(processor.most_held(), STREAMS);
    let alone = run_script(FakeSimulatorExecutor::new(set), FIXED_SEED, async |below| {
        Ok(streamed(below, &shots).await)
    })
    .expect("the driver's set fits");
    assert!(
        per_stream
            .iter()
            .all(|chunked| chunked.as_ref().expect("each stream runs")[0] == alone),
        "each stream records what one stream alone records"
    );
}

/// Each join checks a checked batch against what the part below it accepts, so
/// that an adapter never translates a bad one: parts composed with `on` and
/// `through` are checked once at each adapter's join and once at the executor.
/// A boxed or borrowed (`&mut`) executor, or the executor a driver or an
/// adapter receives as `below`, hides what it holds: composing on one makes it
/// the executor last of its composition, one more join. Each count is the joins
/// seen; each join checks Bell's four instructions once.
#[test]
fn a_checked_batch_is_checked_at_each_join_the_composition_sees() {
    let scenarios: [(&str, usize, RunOn); 9] = [
        ("a driver through one adapter", 2, |device| {
            let (set, ids) = (device.accepted_set().clone(), shots(2));
            let mut runner = FakeScriptDriver::new(set, async |below| {
                below
                    .readouts_of(&[Batch::new(&ids, &BELL).checked()])
                    .await?;
                Ok(())
            })
            .through(FakeForwardingAdapter::new("Profiler"))
            .on(device)
            .expect(FORWARDS);
            run_once(&mut runner, None).expect("Bell is in the set");
        }),
        ("one adapter, on", 2, |device| {
            bell_checked(
                FakeForwardingAdapter::new("Profiler")
                    .on(device)
                    .expect(FORWARDS),
            );
        }),
        ("one adapter, boxed", 3, |device| {
            let composed = FakeForwardingAdapter::new("Profiler").on(boxed(device));
            bell_checked(boxed(composed.expect(FORWARDS)));
        }),
        ("two adapters, through", 3, |device| {
            let composed = FakeForwardingAdapter::new("Profiler")
                .through(FakeForwardingAdapter::new("Logger"))
                .on(device);
            bell_checked(composed.expect(FORWARDS));
        }),
        ("two adapters, each boxed", 5, |device| {
            let lower = FakeForwardingAdapter::new("Logger").on(boxed(device));
            let composed = FakeForwardingAdapter::new("Profiler").on(boxed(lower.expect(FORWARDS)));
            bell_checked(boxed(composed.expect(FORWARDS)));
        }),
        (
            "two adapters, the upper on the lower borrowed",
            4,
            |device| {
                let mut lower = FakeForwardingAdapter::new("Logger")
                    .on(device)
                    .expect(FORWARDS);
                let composed = FakeForwardingAdapter::new("Profiler").on(&mut lower);
                bell_checked(composed.expect(FORWARDS));
            },
        ),
        ("an adapter on the executor below an adapter", 4, |device| {
            bell_checked(FakeComposingOnBelowAdapter.on(device).expect(FORWARDS));
        }),
        (
            "one adapter, on the executor below a runner's driver",
            3,
            |device| {
                run_script(device, None, async |below| {
                    let seed = below.seed();
                    bell_checked_through_a_profiler_on(below.executor(), seed).await
                })
                .expect("Bell is in the set");
            },
        ),
        (
            "two adapters, the upper on the executor below a driver composition's driver",
            4,
            |device| {
                run_script(device, None, async |below| {
                    let (seed, set) = (below.seed(), below.executor().accepted_set().clone());
                    let mut driver = FakeScriptDriver::new(set, async |below| {
                        let seed = below.seed();
                        bell_checked_through_a_profiler_on(below.executor(), seed).await
                    })
                    .through(FakeForwardingAdapter::new("Logger"));
                    driver.drive(&shots(1), seed, &mut below.executor()).await?;
                    Ok(())
                })
                .expect("Bell is in the set");
            },
        ),
    ];

    for (scenario, joins_seen, run) in scenarios {
        let device = FakeCheckCountingExecutor::default();
        let checks = Arc::clone(&device.0.checks);

        run(device);

        assert_eq!(
            checks.load(Ordering::Relaxed),
            BELL.len() * joins_seen,
            "{scenario}"
        );
    }
}

/// Builds a composition on the executor it is given and runs a call on it.
type RunOn = fn(FakeCheckCountingExecutor);

/// Why a forwarding adapter composes on any executor.
const FORWARDS: &str = "the adapter forwards the gates";

/// `executor`, boxed as when composing parts chosen at run time.
fn boxed(
    executor: impl Executor<Set = FakeCheckCountingSet> + 'static,
) -> Box<dyn Executor<Set = FakeCheckCountingSet>> {
    Box::new(executor)
}

/// Runs one call of Bell on two shots, checked, on `executor`.
fn bell_checked(executor: impl Executor<Set = FakeCheckCountingSet>) {
    let ids = shots(2);
    run_script(executor, None, async |below| {
        below
            .readouts_of(&[Batch::new(&ids, &BELL).checked()])
            .await?;
        Ok(())
    })
    .expect("Bell is in the set");
}

/// Runs one call of Bell on two shots, checked, through a profiler
/// composed on `below`, the executor a driver receives.
async fn bell_checked_through_a_profiler_on(
    below: &mut dyn Executor<Set = FakeCheckCountingSet>,
    seed: Seed,
) -> Result<(), ProtocolError> {
    let mut profiled = FakeForwardingAdapter::new("Profiler")
        .on(below)
        .expect(FORWARDS);
    let ids = shots(2);
    let call = [Batch::new(&ids, &BELL).checked()];
    let mut replies = Replies::default();
    poll_fn(|cx| profiled.execute(cx, &call, seed, &mut replies)).await
}

/// An adapter that, at each call, composes a forwarding adapter on the
/// executor it receives as `below`, and sends the call through that
/// composition.
struct FakeComposingOnBelowAdapter;

impl Adapter for FakeComposingOnBelowAdapter {
    type Above = FakeCheckCountingSet;
    type Below = FakeCheckCountingSet;

    fn accepted_set(&self, below: &FakeCheckCountingSet) -> FakeCheckCountingSet {
        below.clone()
    }

    fn sent_set(&self, received: &FakeCheckCountingSet) -> FakeCheckCountingSet {
        received.clone()
    }

    fn adapt(
        &mut self,
        cx: &mut Context<'_>,
        call: &[Batch<'_, FakeCheckCountingSet>],
        seed: Seed,
        replies: &mut Replies<FakeCheckCountingSet>,
        below: &mut impl Executor<Set = FakeCheckCountingSet>,
    ) -> Poll<Result<(), ProtocolError>> {
        let mut composed = FakeForwardingAdapter::new("Forwarding")
            .on(below)
            .expect(FORWARDS);
        composed.execute(cx, call, seed, replies)
    }
}

/// Two qubits' gates, counting the instructions it checks.
#[derive(Clone, Serialize, Deserialize)]
struct FakeCheckCountingSet {
    /// The gates it accepts.
    gates: FakeGateSet,
    /// The instructions it checked, across its clones; not a part of the
    /// set, so not written.
    #[serde(skip)]
    checks: Arc<AtomicUsize>,
}

impl InstructionSet for FakeCheckCountingSet {
    type Instruction = FakeGate;
    type Readout = bool;
    type Status = ();

    fn readouts(&self, gate: &FakeGate) -> usize {
        self.gates.readouts(gate)
    }

    fn check(&self, gate: &FakeGate) -> Result<usize, String> {
        self.checks.fetch_add(1, Ordering::Relaxed);
        self.gates.check(gate)
    }
}

/// Reads every readout of a [`FakeCheckCountingSet`] as `false`.
struct FakeCheckCountingExecutor(FakeCheckCountingSet);

impl Default for FakeCheckCountingExecutor {
    fn default() -> Self {
        Self(FakeCheckCountingSet {
            gates: FakeGateSet::all(2),
            checks: Arc::default(),
        })
    }
}

impl Executor for FakeCheckCountingExecutor {
    type Set = FakeCheckCountingSet;

    fn accepted_set(&self) -> &FakeCheckCountingSet {
        &self.0
    }

    fn execute(
        &mut self,
        _: &mut Context<'_>,
        call: &[Batch<'_, FakeCheckCountingSet>],
        _: Seed,
        replies: &mut Replies<FakeCheckCountingSet>,
    ) -> Poll<Result<(), ProtocolError>> {
        let readouts: usize = call.iter().map(|batch| batch.readouts(&self.0)).sum();
        replies
            .readouts
            .extend(std::iter::repeat_n(false, readouts));
        Poll::Ready(Ok(()))
    }
}
