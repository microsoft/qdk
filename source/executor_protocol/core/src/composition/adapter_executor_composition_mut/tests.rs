use std::num::NonZeroUsize;
use std::sync::OnceLock;
use std::task::{Context, Poll, Waker};

use super::{AdapterCallState, AdapterExecutorCompositionMut, leaving};
use crate::composition::fakes::{FakeAdaptStep, FakeScriptedStepsAdapter};
use crate::fakes::{
    BELL, FakeForwardingAdapter, FakeGateSet, FakeSimulatorExecutor, FakeTellingAdapter,
    FakeTellingExecutor, FakeTold, REPLAY, shots,
};
use crate::protocol_contract::ProtocolContract;
use crate::{
    Adapter, Batch, CallLimits, Capabilities, ErrorKind, Executor, ProtocolError, Replies, Retry,
    Seed,
};

/// The name the adapter on the executor gives its adapter in errors.
const ADAPTER: &str = "Adapter";

/// An adapter and the executor below it, with what an adapter on an
/// executor, borrowed, takes from them, kept across calls as a composition
/// holding them keeps it.
struct FakeHoldingComposition<A: Adapter, C> {
    /// The adapter the calls reach.
    adapter: A,
    /// The executor below the adapter.
    below: C,
    /// The set the adapter accepts on `below`, unless a test narrows it.
    accepted: A::Above,
    /// The adapter on the executor's name, built when first asked.
    name: OnceLock<String>,
    /// The call in progress.
    state: AdapterCallState,
}

impl<A: Adapter, C: Executor<Set = A::Below>> FakeHoldingComposition<A, C> {
    /// `adapter` on `below`, accepting what `adapter` accepts on `below`,
    /// with no call in progress.
    fn new(adapter: A, below: C) -> Self {
        let accepted = adapter.accepted_set(below.accepted_set());
        Self {
            adapter,
            below,
            accepted,
            name: OnceLock::new(),
            state: AdapterCallState::default(),
        }
    }

    /// The adapter on the executor, borrowed for one call, as an adapter
    /// executor composition borrows its parts at each call.
    fn borrowed(&mut self) -> AdapterExecutorCompositionMut<'_, A, C> {
        AdapterExecutorCompositionMut::new(
            &mut self.adapter,
            &mut self.below,
            &self.accepted,
            ADAPTER,
            &self.name,
            &mut self.state,
        )
    }
}

/// A composition whose adapter takes `steps` on a two-qubit simulator.
fn taking(steps: &[FakeAdaptStep]) -> StepsComposition {
    FakeHoldingComposition::new(
        FakeScriptedStepsAdapter::new(steps.iter().copied()),
        FakeSimulatorExecutor::new(FakeGateSet::all(2)),
    )
}

/// A composition of an adapter taking scripted steps on a simulator.
type StepsComposition = FakeHoldingComposition<FakeScriptedStepsAdapter, FakeSimulatorExecutor>;

/// A composition of an adapter and an executor writing down, in `told`,
/// the shots they end and their finish.
fn telling(
    told: &FakeTold,
) -> FakeHoldingComposition<FakeTellingAdapter, FakeTellingExecutor<FakeSimulatorExecutor>> {
    FakeHoldingComposition::new(
        FakeTellingAdapter::new(ADAPTER, told),
        FakeTellingExecutor::new(FakeSimulatorExecutor::new(FakeGateSet::all(2)), told),
    )
}

/// One `execute` of `call` through `executor`, as a caller polls it once.
fn execute(
    executor: &mut impl Executor<Set = FakeGateSet>,
    call: &[Batch<'_, FakeGateSet>],
) -> Poll<Result<(), ProtocolError>> {
    executor.execute(
        &mut Context::from_waker(Waker::noop()),
        call,
        Seed(0),
        &mut Replies::default(),
    )
}

/// The error `poll` ends its call with.
fn error_of(poll: Poll<Result<(), ProtocolError>>) -> ProtocolError {
    match poll {
        Poll::Ready(Err(error)) => error,
        other => panic!("the call ends badly, not with {other:?}"),
    }
}

/// An adapter's `adapt` sees only instructions it accepts: on a call's
/// first `execute`, a checked batch holding one it does not accept is
/// refused for good, naming the adapter and the contract, before the
/// adapter is reached. The adapter here accepts one qubit and Bell uses
/// two; it has no step, so reaching it panics. Which batches are checked is
/// pinned in `protocol_contract/run_time/per_call/tests.rs`.
#[test]
fn a_checked_batchs_instructions_are_checked_before_the_adapter_sees_them() {
    let mut composition = StepsComposition {
        accepted: FakeGateSet::all(1),
        ..taking(&[])
    };
    let ids = shots(1);

    let refusal = error_of(execute(
        &mut composition.borrowed(),
        &[Batch::new(&ids, &BELL).checked()],
    ));

    assert_eq!(
        (refusal.kind, refusal.part.as_str()),
        (ErrorKind::Refused(Retry::Never), ADAPTER)
    );
    assert!(
        ProtocolContract::CheckedInstructions.is_named_in(&refusal.message),
        "{refusal}"
    );
}

/// A caller must call a pending checked call again, unchanged, until it is
/// ready: another call made meanwhile, each time, is refused for good,
/// naming the adapter and the contract, without reaching the adapter; the
/// pending call stays pending, so called again it completes. None of the
/// other call ran, so the refusal stays one. How calls are told
/// apart is pinned in `protocol_contract/run_time/pending_call/tests.rs`.
#[test]
fn another_call_while_one_is_pending_is_refused_and_the_pending_call_completes() {
    let mut composition = taking(&[FakeAdaptStep::ForwardThenWait, FakeAdaptStep::Complete]);
    let (pending_shots, other_shots) = (shots(1), shots(2));
    let pending_call = [Batch::new(&pending_shots, &BELL).checked()];
    let other_call = [Batch::new(&other_shots, &BELL).checked()];
    let mut replies = Replies::default();
    let mut cx = Context::from_waker(Waker::noop());
    assert!(
        composition
            .borrowed()
            .execute(&mut cx, &pending_call, Seed(0), &mut replies)
            .is_pending(),
        "the adapter leaves the call pending"
    );

    for attempt in 1..=2 {
        let refusal = error_of(execute(&mut composition.borrowed(), &other_call));
        assert_eq!(
            (refusal.kind, refusal.part.as_str()),
            (ErrorKind::Refused(Retry::Never), ADAPTER),
            "attempt {attempt}"
        );
        assert!(
            ProtocolContract::OneCallAtATime.is_named_in(&refusal.message),
            "attempt {attempt}: {refusal}"
        );
    }
    let completed = composition
        .borrowed()
        .execute(&mut cx, &pending_call, Seed(0), &mut replies);
    assert!(
        matches!(completed, Poll::Ready(Ok(()))),
        "the pending call completes: {completed:?}"
    );
}

/// A case of the no-call-pending table: how a call left pending ends.
struct Ending {
    /// The case, named in a failing case's message.
    name: &'static str,
    /// The adapter's steps: the pending call's, then the next call's.
    steps: &'static [FakeAdaptStep],
    /// Ends `call`, left pending on the composition's adapter.
    end: fn(&mut StepsComposition, &[Batch<'_, FakeGateSet>]),
}

/// Once a checked call left pending ends, as it completes or fails, or as
/// the composition finishes the adapter at a run's end, no call is pending:
/// a checked call of another shape is a new call, not refused as another call.
#[test]
fn no_call_is_pending_once_the_call_ends_or_the_adapter_finishes() {
    use FakeAdaptStep::{Forward, Refuse, Wait};
    let cases = [
        Ending {
            name: "the call completes",
            steps: &[Wait, Forward, Forward],
            end: |composition, call| {
                assert!(
                    matches!(
                        execute(&mut composition.borrowed(), call),
                        Poll::Ready(Ok(()))
                    ),
                    "the call completes"
                );
            },
        },
        Ending {
            name: "the call fails",
            steps: &[Wait, Refuse, Forward],
            end: |composition, call| {
                error_of(execute(&mut composition.borrowed(), call));
            },
        },
        Ending {
            name: "the adapter finishes",
            steps: &[Wait, Forward],
            end: |composition, _| composition.borrowed().finish_adapter(),
        },
    ];

    for case in cases {
        let mut composition = taking(case.steps);
        let (pending_shots, next_shots) = (shots(1), shots(2));
        let pending_call = [Batch::new(&pending_shots, &BELL).checked()];
        assert!(
            execute(&mut composition.borrowed(), &pending_call).is_pending(),
            "{}: the adapter leaves the call pending",
            case.name
        );
        (case.end)(&mut composition, &pending_call);

        let next = execute(
            &mut composition.borrowed(),
            &[Batch::new(&next_shots, &BELL).checked()],
        );

        assert!(
            matches!(next, Poll::Ready(Ok(()))),
            "{}: {next:?}",
            case.name
        );
    }
}

/// A case of the refusal table: an adapter's steps, and how its last call
/// ends.
struct Refusing {
    /// The case, named in a failing case's message.
    name: &'static str,
    /// The adapter's steps, on one call executed until it ends badly.
    steps: &'static [FakeAdaptStep],
    /// The kind of error the last call ends with.
    kind: ErrorKind,
}

/// A caller retries a call refused for later: once a shot's state may have
/// changed below during the call, a retry could repeat that change, so the
/// refusal is a failure, naming the contract. A change counts from the
/// call's first `execute`, across the `execute`s of a call left pending,
/// and not from an earlier call's. Each adapter here refuses with an error
/// naming no part, so the error names it. What counts as a change below is
/// pinned in `composition/shot_state_change_tracking_executor/tests.rs`;
/// how an error changes once a shot's state may have changed, by
/// [`leaving`] below.
#[test]
fn a_refusal_stays_one_until_a_shot_state_may_have_changed_below() {
    use FakeAdaptStep::{Forward, ForwardThenRefuse, ForwardThenWait, Refuse, Wait};
    let later = ErrorKind::Refused(Retry::Later);
    let cases = [
        Refusing {
            name: "refused before anything ran",
            steps: &[Refuse],
            kind: later,
        },
        Refusing {
            name: "refused once its call below ran",
            steps: &[ForwardThenRefuse],
            kind: ErrorKind::Failed,
        },
        Refusing {
            name: "refused after waiting, nothing below having run",
            steps: &[Wait, Refuse],
            kind: later,
        },
        Refusing {
            name: "refused after waiting, its call below having run",
            steps: &[ForwardThenWait, Refuse],
            kind: ErrorKind::Failed,
        },
        Refusing {
            name: "refused at a call after one that ran below",
            steps: &[Forward, Refuse],
            kind: later,
        },
    ];

    for case in cases {
        let mut composition = taking(case.steps);
        let ids = shots(1);
        let call = [Batch::new(&ids, &BELL)];

        let error = (0..case.steps.len())
            .find_map(|_| match execute(&mut composition.borrowed(), &call) {
                Poll::Ready(Err(error)) => Some(error),
                _ => None,
            })
            .expect("the last step ends the call badly");

        assert_eq!(
            (error.kind, error.part.as_str()),
            (case.kind, ADAPTER),
            "{}",
            case.name
        );
        assert_eq!(
            ProtocolContract::ErrorOnceShotStateMayHaveChanged.is_named_in(&error.message),
            case.kind == ErrorKind::Failed,
            "{}: {error}",
            case.name
        );
    }
}

/// The error the adapter on the executor gives for its adapter's call: once
/// a shot's state may have changed below during the call, a refusal or a
/// mismatch becomes a failure, naming the contract that made it so; while
/// none may have, a refusal stays one.
/// Either way the error names the adapter, unless a part below already named
/// itself. How each kind converts is pinned in `protocol_error/tests.rs`.
#[test]
fn its_error_is_a_failure_once_a_shot_state_may_have_changed_below_and_names_the_adapter() {
    /// An error the adapter's call ended with, and what the adapter on the
    /// executor gives.
    struct Leaving {
        /// The error the call ended with.
        error: ProtocolError,
        /// Whether a shot's state may have changed below during the call.
        shot_state_may_have_changed: bool,
        /// The kind of error the adapter on the executor gives.
        kind: ErrorKind,
        /// The part its error names.
        part: &'static str,
    }
    let busy = || ProtocolError::refused(Retry::Later, "busy");
    let rows = [
        Leaving {
            error: busy(),
            shot_state_may_have_changed: false,
            kind: ErrorKind::Refused(Retry::Later),
            part: "Adapter",
        },
        Leaving {
            error: busy(),
            shot_state_may_have_changed: true,
            kind: ErrorKind::Failed,
            part: "Adapter",
        },
        Leaving {
            error: ProtocolError::mismatch("Device", "calibration lapsed"),
            shot_state_may_have_changed: true,
            kind: ErrorKind::Failed,
            part: "Device",
        },
    ];
    for row in rows {
        let scenario = format!(
            "{:?}, shot_state_may_have_changed: {}",
            row.error.kind, row.shot_state_may_have_changed
        );
        let changed = row.kind != row.error.kind;

        let error = leaving(row.error, row.shot_state_may_have_changed, "Adapter");

        assert_eq!(
            (error.kind, error.part.as_str()),
            (row.kind, row.part),
            "{scenario}"
        );
        assert_eq!(
            ProtocolContract::ErrorOnceShotStateMayHaveChanged.is_named_in(&error.message),
            changed,
            "{scenario}: {error}"
        );
    }
}

/// The adapter on the executor is what a driver composition's driver
/// receives as `below` in its `drive`, and what an adapter composition's
/// upper adapter calls: it shows them the executor's features, and the
/// limit on a call's shots the adapter offers on the executor's. On a
/// device taking one shot per call, a profiler keeps the limit; an adapter
/// sending each call in several calls below offers none.
#[test]
fn it_offers_its_executors_features_and_the_limit_its_adapter_offers() {
    let one_shot = CallLimits {
        max_shots_per_call: NonZeroUsize::new(1),
    };
    let rows = [
        (FakeForwardingAdapter::new("Profiler"), one_shot),
        (
            FakeForwardingAdapter::new("Splitter").offering(CallLimits::default()),
            CallLimits::default(),
        ),
    ];
    for (adapter, limits) in rows {
        let device =
            FakeSimulatorExecutor::new(FakeGateSet::all(2)).with_capabilities(Capabilities {
                features: REPLAY,
                limits: one_shot,
            });
        let mut composition = FakeHoldingComposition::new(adapter, device);

        assert_eq!(
            composition.borrowed().capabilities(),
            Capabilities {
                features: REPLAY,
                limits,
            },
            "{}",
            composition.adapter.name()
        );
    }
}

/// A run ending shots through the adapter on the executor reaches the adapter,
/// which may hold them back or end them below: the adapter here ends them
/// below.
#[test]
fn the_shots_ended_through_it_reach_the_adapter() {
    let told = FakeTold::default();
    let mut composition = telling(&told);

    composition.borrowed().end_shots(&shots(2));

    assert_eq!(
        *told.lock().expect("no test thread panicked"),
        ["Adapter end 0 1", "Executor end 0 1"]
    );
}

/// An adapter above the adapter on the executor, as an adapter
/// composition's upper adapter at its `finish`, may call its `finish`: the
/// call is ignored, as the composition holding them finishes the adapter,
/// then the executor below. Neither is told to finish.
#[test]
fn its_finish_is_ignored() {
    let told = FakeTold::default();
    let mut composition = telling(&told);

    composition.borrowed().finish();

    assert!(
        told.lock().expect("no test thread panicked").is_empty(),
        "neither part is told to finish"
    );
}
