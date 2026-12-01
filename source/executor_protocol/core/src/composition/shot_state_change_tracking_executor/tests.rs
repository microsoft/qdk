use std::num::NonZeroUsize;
use std::sync::Arc;
use std::task::{Context, Poll, Waker};

use super::ShotStateChangeTrackingExecutor;
use crate::fakes::{FakeMark, FakeMarkSet, FakeTold, REPLAY, shots};
use crate::{
    Batch, CallLimits, Capabilities, Executor, ProtocolError, Replies, Retry, Seed, ShotId,
};

/// The executor below an adapter, as the adapter receives it, acts as
/// itself: its set, name and capabilities are the adapter's to read, and
/// the adapter's calls and ends of shots reach it. It answers none of the
/// defaults, so a forgotten forward shows. A finish stops there: the
/// composition finishes the executor after the adapter, so a finish passed
/// on would finish it twice.
#[test]
fn the_executor_below_an_adapter_acts_as_itself_but_ignores_finish() {
    let told = FakeTold::default();
    let mut below = FakeAnsweringExecutor::new(Poll::Ready(Ok(())), &told);
    let mut shot_state_may_have_changed = false;
    let mut received =
        ShotStateChangeTrackingExecutor::new(&mut below, &mut shot_state_may_have_changed);
    let ids = shots(2);

    assert!(
        execute(&mut received, &ids).is_ready(),
        "the call completes"
    );
    received.end_shots(&ids);
    received.finish();

    assert_eq!(
        (
            received.name(),
            received.accepted_set().marks,
            received.capabilities()
        ),
        (
            FakeAnsweringExecutor::NAME,
            FakeAnsweringExecutor::MARKS,
            FakeAnsweringExecutor::CAPABILITIES,
        )
    );
    assert_eq!(
        *told.lock().expect("no test thread panicked"),
        ["execute 2 shots", "end 0 1"]
    );
}

/// An adapter's refusal becomes a failure once a shot's state may have
/// changed below during its call, since no caller may retry what ran. The
/// executor below the adapter, as the adapter receives it, notes such a
/// change when a call below is replied to or fails, or shots are ended; not
/// when a call below is refused or meets a mismatch (both say nothing ran),
/// nor while it is pending.
#[test]
fn a_shot_state_change_below_is_noted_once_a_call_below_completes_or_fails_or_shots_end() {
    let scenarios = [
        Scenario::executing("replied to", Poll::Ready(Ok(())), true),
        Scenario::executing(
            "failed",
            Poll::Ready(Err(ProtocolError::failed("the device's power glitched"))),
            true,
        ),
        Scenario::executing(
            "refused",
            Poll::Ready(Err(ProtocolError::refused(
                Retry::Later,
                "the device is busy",
            ))),
            false,
        ),
        Scenario::executing(
            "a mismatch",
            Poll::Ready(Err(ProtocolError::mismatch("", "the calibration lapsed"))),
            false,
        ),
        Scenario::executing("pending", Poll::Pending, false),
        Scenario {
            name: "two shots ended",
            adapter_does: |below| below.end_shots(&shots(2)),
            ..Scenario::executing("", Poll::Ready(Ok(())), true)
        },
        Scenario {
            name: "no shot ended",
            adapter_does: |below| below.end_shots(&[]),
            ..Scenario::executing("", Poll::Ready(Ok(())), false)
        },
    ];

    for Scenario {
        name,
        answer,
        adapter_does,
        shot_state_may_have_changed: expected,
    } in scenarios
    {
        let mut below = FakeAnsweringExecutor::new(answer, &FakeTold::default());
        let mut shot_state_may_have_changed = false;

        adapter_does(&mut ShotStateChangeTrackingExecutor::new(
            &mut below,
            &mut shot_state_may_have_changed,
        ));

        assert_eq!(shot_state_may_have_changed, expected, "{name}");
    }
}

/// A scenario of the shot-state-change table: what the executor below
/// answers, what the adapter does with it, and whether a shot's state may
/// have changed below.
struct Scenario {
    /// The scenario's name.
    name: &'static str,
    /// What the executor below answers a call.
    answer: Poll<Result<(), ProtocolError>>,
    /// What the adapter does with the executor below it.
    adapter_does: fn(&mut ShotStateChangeTrackingExecutor<'_, FakeAnsweringExecutor>),
    /// Whether the executor below notes that a shot's state may have
    /// changed.
    shot_state_may_have_changed: bool,
}

impl Scenario {
    /// An adapter executing a call of two shots, which the executor below
    /// answers with `answer`.
    fn executing(
        name: &'static str,
        answer: Poll<Result<(), ProtocolError>>,
        shot_state_may_have_changed: bool,
    ) -> Self {
        Self {
            name,
            answer,
            adapter_does: |below| {
                let _ = execute(below, &shots(2));
            },
            shot_state_may_have_changed,
        }
    }
}

/// Executes one batch on `shots` through `executor`.
fn execute(
    executor: &mut impl Executor<Set = FakeMarkSet>,
    shots: &[ShotId],
) -> Poll<Result<(), ProtocolError>> {
    let marks = [FakeMark(2)];
    executor.execute(
        &mut Context::from_waker(Waker::noop()),
        &[Batch::new(shots, &marks)],
        Seed(0),
        &mut Replies::default(),
    )
}

/// An executor below that answers every call with one answer, and every
/// other method with a value no default gives, writing down the calls it
/// receives, so that a forward falling back to a default shows.
struct FakeAnsweringExecutor {
    /// The set it accepts.
    set: FakeMarkSet,
    /// Its answer to every call.
    answer: Poll<Result<(), ProtocolError>>,
    /// Where it writes down the calls it receives.
    told: FakeTold,
}

impl FakeAnsweringExecutor {
    /// The name it gives, unlike its type's name, the default.
    const NAME: &str = "Below";

    /// Its capabilities: a feature and a limit, where the default has
    /// neither.
    const CAPABILITIES: Capabilities = Capabilities {
        features: REPLAY,
        limits: CallLimits {
            max_shots_per_call: NonZeroUsize::new(2),
        },
    };

    /// The marks of the set it accepts.
    const MARKS: u8 = 0b100;

    /// An executor answering every call with `answer`, writing down the
    /// calls it receives in `told`.
    fn new(answer: Poll<Result<(), ProtocolError>>, told: &FakeTold) -> Self {
        Self {
            set: FakeMarkSet { marks: Self::MARKS },
            answer,
            told: Arc::clone(told),
        }
    }

    /// Writes `what` down.
    fn tell(&self, what: String) {
        self.told
            .lock()
            .expect("no test thread panicked")
            .push(what);
    }
}

impl Executor for FakeAnsweringExecutor {
    type Set = FakeMarkSet;

    fn accepted_set(&self) -> &FakeMarkSet {
        &self.set
    }

    fn execute(
        &mut self,
        _: &mut Context<'_>,
        call: &[Batch<'_, FakeMarkSet>],
        _: Seed,
        _: &mut Replies<FakeMarkSet>,
    ) -> Poll<Result<(), ProtocolError>> {
        let shots: usize = call.iter().map(|batch| batch.shots.len()).sum();
        self.tell(format!("execute {shots} shots"));
        self.answer.clone()
    }

    fn name(&self) -> &str {
        Self::NAME
    }

    fn capabilities(&self) -> Capabilities {
        Self::CAPABILITIES
    }

    fn end_shots(&mut self, shots: &[ShotId]) {
        let ids: Vec<_> = shots.iter().map(|shot| shot.0.to_string()).collect();
        self.tell(format!("end {}", ids.join(" ")));
    }

    fn finish(&mut self) {
        self.tell("finish".to_owned());
    }
}
