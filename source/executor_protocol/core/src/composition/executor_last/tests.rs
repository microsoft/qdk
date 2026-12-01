use super::ExecutorLast;
use crate::block_on;
use crate::composition::ExecutorComposition;
use crate::composition::fakes::{
    DETERMINISTIC, FakeDeviceProcessor, FakeMarkerExecutor, FakeRoundTripExecutor, FakeStatusCount,
};
use crate::fakes::{
    BELL, FakeGate, FakeGateSet, FakeMark, FakeMarkStatus, FakeSimulatorExecutor, shots,
};
use crate::protocol_contract::ProtocolContract;
use crate::{
    Batch, CallLimits, Capabilities, ErrorKind, Executor, InstructionSet, ProtocolError, Replies,
    Retry, Seed, ShotId,
};
use std::future::poll_fn;
use std::num::NonZeroUsize;
use std::task::{Context, Poll, Waker, ready};

/// Executes `call` on `guarded`, seeded 0, appending its reply to
/// `replies`, and waits for it as a caller does while the executor leaves
/// it pending.
fn execute<E: Executor>(
    guarded: &mut ExecutorLast<E>,
    call: &[Batch<'_, E::Set>],
    replies: &mut Replies<E::Set>,
) -> Result<(), ProtocolError> {
    block_on(poll_fn(|cx| guarded.execute(cx, call, Seed(0), replies)))
}

/// The reply to `call`, executed on `executor`, last in its composition.
fn reply_to<E: Executor>(
    executor: E,
    call: &[Batch<'_, E::Set>],
) -> Result<Replies<E::Set>, ProtocolError> {
    let mut replies = Replies::default();
    execute(&mut ExecutorLast::new(executor), call, &mut replies)?;
    Ok(replies)
}

/// The error of `call`, executed on `executor`, last in its composition,
/// which is to end it badly, as `why` says.
fn error_of<E: Executor>(executor: E, call: &[Batch<'_, E::Set>], why: &str) -> ProtocolError {
    let mut replies = Replies::default();
    execute(&mut ExecutorLast::new(executor), call, &mut replies).expect_err(why)
}

/// How a caller calls again a call whose wait it dropped.
#[derive(Clone, Copy, Debug)]
enum Resume {
    /// With `execute`, on the replies as they are.
    WithExecute,
    /// With `execute` on the replies emptied, as a new wait for the call
    /// starts.
    OnEmptiedReplies,
}

/// A device on which a caller drops its wait for a checked call mid-call,
/// once part of the call's reply is in.
#[derive(Clone, Copy, Debug)]
enum DroppedWait {
    /// A checked call on a streaming device, which has appended the first
    /// of the call's nine readouts.
    StreamedCall,
    /// A checked call of marks on a streaming device, which has
    /// appended the first of the call's three statuses.
    StreamedStatuses,
}

impl DroppedWait {
    /// A call on three shots on this device, its wait dropped, then made
    /// again as `resume` says: whether it gave its whole reply, or its
    /// error. Each shot of [`DETERMINISTIC`] reads one, one, zero; each
    /// shot marked 0 reports mark 0.
    fn whole_reply_once_resumed(self, resume: Resume) -> Result<bool, ProtocolError> {
        match self {
            Self::StreamedCall => resumed_after_a_dropped_wait(
                FakeRoundTripExecutor::new().streaming(),
                &DETERMINISTIC,
                resume,
            )
            .map(|replies| replies.readouts == [true, true, false].repeat(3)),
            Self::StreamedStatuses => resumed_after_a_dropped_wait(
                FakeRoundTripExecutor::over(FakeMarkerExecutor::new(0b1)).streaming(),
                &[FakeMark(0)],
                resume,
            )
            .map(|replies| replies.statuses == [FakeMarkStatus(0b1); 3]),
        }
    }
}

/// On `device`, last in its composition, a checked call of `instructions`
/// on three shots, executed once, until part of its reply is in, its wait
/// then dropped, and the call made again as `resume` says: its replies, or
/// its error. Emptied replies then hold less than when the call was left
/// pending, which the call must refuse rather than count from.
fn resumed_after_a_dropped_wait<E: Executor>(
    device: E,
    instructions: &[<E::Set as InstructionSet>::Instruction],
    resume: Resume,
) -> Result<Replies<E::Set>, ProtocolError> {
    let mut guarded = ExecutorLast::new(device);
    let ids = shots(3);
    let call = [Batch::new(&ids, instructions).checked()];
    let mut replies = Replies::default();
    let mut cx = Context::from_waker(Waker::noop());
    assert!(
        guarded
            .execute(&mut cx, &call, Seed(0), &mut replies)
            .is_pending(),
        "the device holds each call once"
    );
    assert!(
        !replies.readouts.is_empty() || !replies.statuses.is_empty(),
        "part of the reply was in when the wait was dropped"
    );
    if let Resume::OnEmptiedReplies = resume {
        replies.clear();
    }
    execute(&mut guarded, &call, &mut replies)?;
    Ok(replies)
}

/// A caller that drops its wait for a call mid-call finishes the call with
/// `execute`, on the replies as they are: the call completes with its whole
/// reply. A new wait empties the replies, so the call, part of whose reply
/// is lost, fails, naming the device and the contract, and saying the
/// replies hold less than when the call was left pending. The reply lost
/// is what a streaming device appended (readouts or statuses) before
/// leaving the call pending.
#[test]
fn a_dropped_wait_is_finished_by_execute_on_the_replies_as_they_are() {
    for dropped in [DroppedWait::StreamedCall, DroppedWait::StreamedStatuses] {
        assert!(
            dropped
                .whole_reply_once_resumed(Resume::WithExecute)
                .unwrap_or_else(|error| panic!("{dropped:?}: the call completes: {error}")),
            "{dropped:?}: the call gives its whole reply"
        );
        let error = dropped
            .whole_reply_once_resumed(Resume::OnEmptiedReplies)
            .expect_err("the call lost part of its reply");
        assert_eq!(
            (error.kind, error.part.as_str()),
            (ErrorKind::Failed, "FakeRoundTripExecutor"),
            "{dropped:?}"
        );
        assert!(
            error.message.contains("hold less")
                && ProtocolContract::OneCallAtATime.is_named_in(&error.message),
            "{dropped:?}: the error says the replies hold less: {error}"
        );
    }
}

/// A caller must call a pending checked call again, unchanged, until it is
/// ready: another call made meanwhile, each time, is refused for good
/// before the executor sees it, naming the executor and the contract; the
/// pending call stays pending, so called again it completes with its own
/// reply, which reads one, one, zero. The adapter's version of the rule is
/// pinned in `composition/adapter_executor_composition_mut/tests.rs`; which
/// calls are another call, in
/// `protocol_contract/run_time/pending_call/tests.rs`.
#[test]
fn another_call_while_one_is_pending_is_refused_and_the_pending_call_completes() {
    let mut guarded = ExecutorLast::new(FakeRoundTripExecutor::new());
    let (pending_shots, other_shots) = (shots(1), [ShotId(10), ShotId(11)]);
    let pending_call = [Batch::new(&pending_shots, &DETERMINISTIC).checked()];
    let other_call = [Batch::new(&other_shots, &[FakeGate::Mz(0)]).checked()];
    let mut replies = Replies::default();
    let mut cx = Context::from_waker(Waker::noop());
    assert!(
        guarded
            .execute(&mut cx, &pending_call, Seed(0), &mut replies)
            .is_pending(),
        "the device holds the first call"
    );

    for attempt in 1..=2 {
        let refusal = execute(&mut guarded, &other_call, &mut Replies::default())
            .expect_err("another call is refused");
        assert_eq!(
            (refusal.kind, refusal.part.as_str()),
            (ErrorKind::Refused(Retry::Never), "FakeRoundTripExecutor"),
            "attempt {attempt}"
        );
        assert!(
            ProtocolContract::OneCallAtATime.is_named_in(&refusal.message),
            "attempt {attempt}: {refusal}"
        );
    }
    execute(&mut guarded, &pending_call, &mut replies).expect("the pending call completes");
    assert_eq!(replies.readouts, [true, true, false]);
}

/// A run's finish ends the call left pending at the executor, as when a
/// run ends with its call in the device: the next run's call, of another
/// shape, is a new call, not refused as another call while one is pending.
/// The adapter's version of the rule is pinned in
/// `composition/adapter_executor_composition_mut/tests.rs`.
#[test]
fn no_call_is_pending_once_the_executor_finishes() {
    let mut guarded = ExecutorLast::new(FakeRoundTripExecutor::new());
    let (pending_shots, next_shots) = (shots(1), shots(2));
    let pending_call = [Batch::new(&pending_shots, &DETERMINISTIC).checked()];
    let next_call = [Batch::new(&next_shots, &BELL).checked()];
    let mut cx = Context::from_waker(Waker::noop());
    assert!(
        guarded
            .execute(&mut cx, &pending_call, Seed(0), &mut Replies::default())
            .is_pending(),
        "the device holds the first call"
    );

    guarded.finish();

    execute(&mut guarded, &next_call, &mut Replies::default())
        .expect("the next call is a new call");
}

/// Drops or repeats the last readout of each call, whether its device
/// replies in the call or later, as a device whose readout line drops a
/// pulse or picks up a spurious one.
struct FakeFaultyReadoutLineExecutor<E> {
    /// The device whose readouts the line carries.
    device: E,
    /// How the line miscounts the readouts of each executed call.
    miscount: Miscount,
}

/// How a [`FakeFaultyReadoutLineExecutor`] miscounts the readouts of each
/// call.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Miscount {
    /// Drops the last readout of each.
    Drops,
    /// Repeats the last readout of each.
    Repeats,
}

impl<E> FakeFaultyReadoutLineExecutor<E> {
    /// The line on `device`, miscounting as `miscount` says.
    fn new(device: E, miscount: Miscount) -> Self {
        Self { device, miscount }
    }

    /// Drops or repeats the last of the readouts written after `before`.
    fn miscount(&self, replies: &mut Replies<FakeGateSet>, before: usize) {
        if replies.readouts.len() > before {
            match self.miscount {
                Miscount::Drops => {
                    replies.readouts.pop();
                }
                Miscount::Repeats => {
                    let last = *replies.readouts.last().expect("a readout was written");
                    replies.readouts.push(last);
                }
            }
        }
    }
}

impl<E: Executor<Set = FakeGateSet>> Executor for FakeFaultyReadoutLineExecutor<E> {
    type Set = FakeGateSet;

    fn name(&self) -> &'static str {
        match self.miscount {
            Miscount::Drops => "lossy readout line",
            Miscount::Repeats => "noisy readout line",
        }
    }

    fn accepted_set(&self) -> &FakeGateSet {
        self.device.accepted_set()
    }

    fn capabilities(&self) -> Capabilities {
        self.device.capabilities()
    }

    fn execute(
        &mut self,
        cx: &mut Context<'_>,
        call: &[Batch<'_, FakeGateSet>],
        seed: Seed,
        replies: &mut Replies<FakeGateSet>,
    ) -> Poll<Result<(), ProtocolError>> {
        let before = replies.readouts.len();
        ready!(self.device.execute(cx, call, seed, replies))?;
        self.miscount(replies, before);
        Poll::Ready(Ok(()))
    }

    fn end_shots(&mut self, shots: &[ShotId]) {
        self.device.end_shots(shots);
    }
}

/// How a call reaches the executor.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Sent {
    /// Whole, as one unchecked batch.
    Unchecked,
    /// Whole, as one checked batch.
    Checked,
    /// Whole, as an unchecked batch beside a checked one.
    Mixed,
}

/// What a call's sender gets: its readouts, or what its error says.
type Replied = Result<Vec<bool>, CallError>;

/// What a call's error says.
#[derive(Debug, PartialEq, Eq)]
struct CallError {
    /// Its kind.
    kind: ErrorKind,
    /// The part it names.
    part: String,
    /// Whether it names the readout count as the contract broken.
    names_the_readout_count: bool,
}

impl CallError {
    /// A failure naming `part`, which broke the readout count.
    fn readout_count_broken_by(part: &str) -> Self {
        Self {
            kind: ErrorKind::Failed,
            part: part.into(),
            names_the_readout_count: true,
        }
    }

    /// What `error` says.
    fn of(error: ProtocolError) -> Self {
        let error = error.into_fields();
        Self {
            names_the_readout_count: ProtocolContract::ReadoutCount.is_named_in(&error.message),
            kind: error.kind,
            part: error.part,
        }
    }
}

/// Two measurements on one shot on `device`, behind a readout line that
/// miscounts as `miscount` says, sent as `sent` says.
fn miscounting(
    device: impl Executor<Set = FakeGateSet>,
    miscount: Miscount,
    sent: Sent,
) -> Replied {
    let measure_both = [FakeGate::Mz(0), FakeGate::Mz(1)];
    let ids = shots(1);
    let whole = [Batch::new(&ids, &measure_both).checked_if(sent == Sent::Checked)];
    let mixed = [
        Batch::new(&ids, &measure_both[..1]),
        Batch::new(&ids, &measure_both[1..]).checked(),
    ];
    let call: &[Batch<'_, FakeGateSet>] = if sent == Sent::Mixed { &mixed } else { &whole };
    reply_to(FakeFaultyReadoutLineExecutor::new(device, miscount), call)
        .map(|replies| replies.readouts)
        .map_err(CallError::of)
}

/// A device that drops a readout, or adds one, would shift every later
/// readout onto the wrong instruction. The readouts of a call holding a
/// checked batch are counted, its unchecked batches' too: the call fails,
/// naming the executor and the contract. An unchecked call is trusted: it
/// runs, replied to with the readouts the device gave, one fewer or one
/// more than the two measured. The count waits for the reply, so each row
/// holds for a device that replies in the call and for one that replies
/// later.
#[test]
fn a_miscounted_readout_fails_a_counted_call_only() {
    let failed = |line| Err(CallError::readout_count_broken_by(line));
    let rows: [(Miscount, Sent, Replied); 5] = [
        (Miscount::Drops, Sent::Checked, failed("lossy readout line")),
        (Miscount::Drops, Sent::Mixed, failed("lossy readout line")),
        (Miscount::Drops, Sent::Unchecked, Ok(vec![false])),
        (
            Miscount::Repeats,
            Sent::Checked,
            failed("noisy readout line"),
        ),
        (Miscount::Repeats, Sent::Unchecked, Ok(vec![false; 3])),
    ];
    let simulator = || FakeSimulatorExecutor::new(FakeGateSet::all(2));
    for (miscount, sent, expected) in rows {
        let processor = FakeDeviceProcessor::start(1);
        let in_call = miscounting(simulator(), miscount, sent);
        let later = miscounting(processor.device(simulator()), miscount, sent);
        assert_eq!(
            in_call, expected,
            "{miscount:?}, replied in the call, {sent:?}"
        );
        assert_eq!(later, expected, "{miscount:?}, replied later, {sent:?}");
    }
}

/// A two-qubit simulator within `limits`.
fn simulator_within(limits: CallLimits) -> FakeSimulatorExecutor {
    let mut simulator = FakeSimulatorExecutor::new(FakeGateSet::all(2));
    simulator.capabilities.limits = limits;
    simulator
}

/// The executor last checks a call's checked batches against the
/// executor's set before the executor sees the call, whether the executor
/// states a limit or not: a batch naming a qubit the set lacks is refused,
/// naming the executor, and the executor gets no call. The refusal itself
/// is pinned in `protocol_contract/run_time/per_call/tests.rs`.
#[test]
fn a_checked_batch_the_executors_set_rejects_is_refused_before_the_executor_sees_it() {
    let ids = shots(2);
    let call = [
        Batch::new(&ids, &[FakeGate::Mz(0)]),
        Batch::new(&ids, &[FakeGate::Mz(7)]).checked(),
    ];
    for max_shots_per_call in [None, NonZeroUsize::new(2)] {
        let simulator = simulator_within(CallLimits { max_shots_per_call });
        let calls = simulator.calls();

        let error = error_of(simulator, &call, "qubit 7 is outside the set");

        assert!(
            matches!(error.kind, ErrorKind::Refused(_)) && error.part == "FakeSimulatorExecutor",
            "{max_shots_per_call:?}: {error}"
        );
        assert_eq!(
            calls.lock().expect("no call panicked").len(),
            0,
            "{max_shots_per_call:?}"
        );
    }
}

/// A call over the executor's limit on shots is refused, never to retry,
/// before the executor sees it, naming the part recorded as keeping the
/// limit (the driver, once composed) and the contract, which points to
/// the facilities' call-splitting adapter. A call within the limit reaches
/// the executor. How a call's shots are counted is pinned in
/// `protocol_contract/run_time/per_call/tests.rs`.
#[test]
fn a_call_over_the_executors_limit_is_refused_naming_the_part_that_keeps_it() {
    let simulator = simulator_within(CallLimits {
        max_shots_per_call: NonZeroUsize::new(2),
    });
    let calls = simulator.calls();
    let mut guarded = ExecutorLast::new(simulator);
    guarded.set_limit_kept_by("Sampler");
    let (three, two) = (shots(3), shots(2));

    let error = execute(
        &mut guarded,
        &[Batch::new(&three, &BELL)],
        &mut Replies::default(),
    )
    .expect_err("three shots are over the limit of two");

    assert_eq!(
        (error.kind, error.part.as_str()),
        (ErrorKind::Refused(Retry::Never), "Sampler")
    );
    assert!(
        ProtocolContract::CallWithinLimit.is_named_in(&error.message),
        "{error}"
    );
    assert!(calls.lock().expect("no call panicked").is_empty());
    execute(
        &mut guarded,
        &[Batch::new(&two, &BELL)],
        &mut Replies::default(),
    )
    .expect("two shots are within the limit");
    assert_eq!(calls.lock().expect("no call panicked").len(), 1);
}

/// Shot 8 is sent mark 0; shot 3, marks 0 and 1: two batches, each
/// checked as `checked` says.
fn marks_statuses(
    marker: FakeMarkerExecutor,
    checked: bool,
) -> Result<Vec<FakeMarkStatus>, ProtocolError> {
    let (first, second) = ([ShotId(8)], [ShotId(3)]);
    let call = [
        Batch::new(&first, &[FakeMark(0)]).checked_if(checked),
        Batch::new(&second, &[FakeMark(0), FakeMark(1)]).checked_if(checked),
    ];
    reply_to(marker, &call).map(|replies| replies.statuses)
}

/// The statuses of a call of one checked batch with no shot, sent mark 0.
fn no_shot_statuses(marker: FakeMarkerExecutor) -> Result<Vec<FakeMarkStatus>, ProtocolError> {
    reply_to(marker, &[Batch::new(&[], &[FakeMark(0)]).checked()]).map(|replies| replies.statuses)
}

/// The statuses of a checked call are counted: an executor that drops one,
/// or adds one, fails the call, naming the executor and the contract; so
/// does one that reports a status for a checked batch with no shot. A whole
/// unchecked call is trusted: it runs, replied to with the statuses the
/// executor gave.
#[test]
fn an_executor_reply_other_than_one_status_per_shot_fails_a_checked_call() {
    let reporting_for_no_shot = FakeMarkerExecutor {
        status_count: FakeStatusCount::OneExtra,
        ..FakeMarkerExecutor::new(0b11)
    };
    let error = no_shot_statuses(reporting_for_no_shot).expect_err("no shot needs no status");
    assert_eq!(
        (error.kind, error.part.as_str()),
        (ErrorKind::Failed, "FakeMarkerExecutor")
    );
    assert!(
        ProtocolContract::OneStatusPerShot.is_named_in(&error.message),
        "{error}"
    );

    for status_count in [FakeStatusCount::OneShort, FakeStatusCount::OneExtra] {
        for checked in [false, true] {
            let miscounting = FakeMarkerExecutor {
                status_count,
                ..FakeMarkerExecutor::new(0b11)
            };
            let scenario = format!("{status_count:?}, checked: {checked}");

            match marks_statuses(miscounting, checked) {
                Ok(statuses) => {
                    assert!(!checked, "{scenario}: the statuses miscount");
                    assert_ne!(statuses.len(), 2, "{scenario}: the executor's statuses");
                }
                Err(error) => {
                    assert!(checked, "{scenario}: an unchecked call is trusted: {error}");
                    assert_eq!(
                        (error.kind, error.part.as_str()),
                        (ErrorKind::Failed, "FakeMarkerExecutor"),
                        "{scenario}"
                    );
                    assert!(
                        ProtocolContract::OneStatusPerShot.is_named_in(&error.message),
                        "{scenario}: {error}"
                    );
                }
            }
        }
    }
}
