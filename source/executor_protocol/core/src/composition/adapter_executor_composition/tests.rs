use crate::composition::fakes::{DETERMINISTIC, FIXED_SEED};
use crate::composition::{AdapterExecutorComposition, ExecutorLast};
use crate::fakes::{
    BELL, FakeDelegatingExecutor, FakeExclusiveDeviceExecutor, FakeForwardingAdapter, FakeGateSet,
    FakeRecords, FakeSimulatorExecutor, FakeTellingExecutor, FakeTold, REPLAY, records, run_script,
    shots,
};
use crate::prelude::*;
use crate::{
    Adapter, Batch, CallLimits, Capabilities, ErrorKind, Executor, ProtocolError, Replies, Retry,
    Seed, ShotId,
};
use std::num::NonZeroUsize;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::task::{Context, Poll};

/// An adapter on an executor, used as an executor, is named by its parts,
/// top to bottom, so an error naming it says which parts it holds, however
/// deep the executor sits.
#[test]
fn an_adapter_on_an_executor_is_named_by_its_parts_top_to_bottom() {
    let profiler_on =
        || AdapterExecutorComposition::new(FakeForwardingAdapter::new("Profiler"), simulator());

    assert_eq!(profiler_on().name(), "Profiler >> FakeSimulatorExecutor");
    assert_eq!(
        AdapterExecutorComposition::new(FakeForwardingAdapter::new("Logger"), profiler_on()).name(),
        "Logger >> Profiler >> FakeSimulatorExecutor"
    );
}

/// An adapter on an executor, used as an executor, offers the executor's
/// features, and the limits the adapter offers given the executor's: a
/// profiler keeps the executor's limit of one shot per call; an adapter
/// sending each call in several calls below offers no limit.
#[test]
fn an_adapter_on_an_executor_offers_its_executors_features_and_the_limits_it_offers() {
    let rows = [
        (FakeForwardingAdapter::new("Profiler"), one_shot()),
        (
            FakeForwardingAdapter::new("Splitter").offering(CallLimits::default()),
            CallLimits::default(),
        ),
    ];
    for (adapter, limits) in rows {
        let device =
            FakeSimulatorExecutor::new(FakeGateSet::all(2)).with_capabilities(Capabilities {
                features: REPLAY,
                limits: one_shot(),
            });

        let composition = AdapterExecutorComposition::new(adapter, ExecutorLast::new(device));

        assert_eq!(
            composition.capabilities(),
            Capabilities {
                features: REPLAY,
                limits,
            },
            "{}",
            composition.name()
        );
    }
}

/// A limit of one shot per call.
fn one_shot() -> CallLimits {
    CallLimits {
        max_shots_per_call: NonZeroUsize::new(1),
    }
}

/// A call over the executor's limit is refused at the executor, never to
/// retry, naming the part above that was to keep calls within it. Through
/// a profiler, which keeps the executor's limit, that part is the driver
/// whose calls it forwards; through an adapter that offers no limit, it is
/// that adapter, which was to send each call within the limit below, also
/// when a profiler sits between it and the executor. The driver sends two
/// shots in one call to a device taking one.
#[test]
fn a_call_over_the_limit_names_the_part_above_that_was_to_keep_it() {
    let device = || {
        FakeSimulatorExecutor::new(FakeGateSet::all(2)).with_capabilities(Capabilities {
            limits: one_shot(),
            ..Capabilities::default()
        })
    };
    let profiler = || FakeForwardingAdapter::new("Profiler");
    let splitter = || FakeForwardingAdapter::new("Splitter").offering(CallLimits::default());
    let forwards = "the adapter forwards the gates";
    let rows = [
        (
            "through a profiler",
            over_the_limit(profiler().on(device()).expect(forwards)),
            "FakeScriptDriver",
        ),
        (
            "through a splitter",
            over_the_limit(splitter().on(device()).expect(forwards)),
            "Splitter",
        ),
        (
            "through a splitter on a profiler",
            over_the_limit(
                splitter()
                    .on(profiler().on(device()).expect(forwards))
                    .expect(forwards),
            ),
            "Splitter",
        ),
    ];
    for (scenario, error, keeper) in rows {
        assert_eq!(
            (error.kind, error.part.as_str()),
            (ErrorKind::Refused(Retry::Never), keeper),
            "{scenario}"
        );
    }
}

/// A call within the executor's limit passes, even over a lower limit an
/// adapter above it offers: the guard holds a call to the executor's limit
/// alone. The driver sends two shots in one call through a decoder
/// offering a limit of one to a device taking two.
#[test]
fn a_call_within_the_executors_limit_passes_over_a_lower_limit_offered_above() {
    let device = FakeSimulatorExecutor::new(FakeGateSet::all(2)).with_capabilities(Capabilities {
        limits: CallLimits {
            max_shots_per_call: NonZeroUsize::new(2),
        },
        ..Capabilities::default()
    });
    let decoder = FakeForwardingAdapter::new("Decoder").offering(one_shot());
    let composed = decoder.on(device).expect("the adapter forwards the gates");

    two_shots_in_a_run_of_one(composed).expect("two shots are within the device's limit");
}

/// The error of a driver's run of one shot on `composed` that sends two
/// shots in one call, over the limit of one below.
fn over_the_limit(composed: impl Executor<Set = FakeGateSet>) -> ProtocolError {
    two_shots_in_a_run_of_one(composed).expect_err("two shots are over the device's limit")
}

/// A driver's run of one shot on `composed` that sends two shots in one
/// call.
fn two_shots_in_a_run_of_one(
    composed: impl Executor<Set = FakeGateSet>,
) -> Result<FakeRecords, ProtocolError> {
    run_script(composed, None, async |below| {
        records(below, &BELL, &shots(2)).await
    })
}

/// A two-qubit simulator, alone as an executor composition.
fn simulator() -> ExecutorLast<FakeSimulatorExecutor> {
    ExecutorLast::new(FakeSimulatorExecutor::new(FakeGateSet::all(2)))
}

/// The readouts of `call`, run once on `executor` with a fixed seed.
fn readouts_of(
    executor: impl Executor<Set = FakeGateSet>,
    call: &[Batch<'_, FakeGateSet>],
) -> Result<Vec<bool>, ProtocolError> {
    run_script(executor, FIXED_SEED, async |below| {
        Ok(below.readouts_of(call).await?.to_vec())
    })
}

/// An adapter on an executor, used as an executor, as when a user's
/// executor holds it to log its calls, passes the end of a run down to its
/// own executor:
/// the device frees the shots' state when the run ends them, and frees
/// itself when the run finishes, so the next run may take it.
#[test]
fn an_adapter_on_an_executor_passes_the_end_of_a_run_down() {
    let taken = Arc::new(AtomicBool::new(false));
    let device = FakeExclusiveDeviceExecutor::new(&taken);
    let held = device.simulator.held_states();
    let composition = FakeForwardingAdapter::new("Profiler")
        .on(device)
        .expect("the adapter forwards the gates");

    let ids = shots(2);
    readouts_of(
        FakeDelegatingExecutor(composition),
        &[Batch::new(&ids, &BELL)],
    )
    .expect("the device is free");

    assert_eq!(held.load(Ordering::Relaxed), 0, "shots held");
    assert!(!taken.load(Ordering::Acquire), "device taken");
}

/// Holds back the shots it is told to end, to end them below together, as
/// an adapter that keeps the shots of a group until the group is done.
#[derive(Default)]
struct FakeHoldingAdapter {
    /// The shots ended above and not yet ended below.
    owed: Vec<ShotId>,
}

impl Adapter for FakeHoldingAdapter {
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
        below.execute(cx, call, seed, replies)
    }

    fn end_shots(&mut self, shots: &[ShotId], _: &mut impl Executor<Set = FakeGateSet>) {
        self.owed.extend_from_slice(shots);
    }

    fn finish(&mut self, below: &mut impl Executor<Set = FakeGateSet>) {
        below.end_shots(&std::mem::take(&mut self.owed));
    }
}

/// A run ends with two live shots, which an adapter holds back: its finish
/// ends them below, and the executor is told to end them before it is told
/// that the run finished, so it can release their state.
#[test]
fn an_adapter_ends_below_at_its_finish_the_shots_it_owes_before_the_executor_finishes() {
    let told = FakeTold::default();
    let executor = FakeTellingExecutor::new(FakeSimulatorExecutor::new(FakeGateSet::all(2)), &told);
    let composed = FakeHoldingAdapter::default()
        .on(executor)
        .expect("the adapter forwards the gates");

    run_script(composed, None, async |below| {
        records(below, &DETERMINISTIC, &shots(2)).await
    })
    .expect("the program runs");

    assert_eq!(
        *told.lock().expect("no test thread panicked"),
        ["Executor end 0 1", "Executor finish"]
    );
}
