use std::future::Future;
use std::iter;
use std::pin::pin;
use std::task::{Context, Poll, Waker};

use super::submit_and_collect;
use crate::fakes::{FakeCoinSet, FakeFlip};
use crate::{Batch, CallId, Executor, ProtocolError, Replies, Seed, ShotId};

/// The id the tests' calls go under: not the default, so that a call
/// collected under another id shows.
const ID: CallId = CallId(7);

/// A driver awaits one call with `submit_and_collect`: the call is
/// submitted once, then collected under the same id until it is ready, and
/// its reply is appended after what `replies` already held. The rows
/// partition how a call ends: answered at its submit (no collect), at its
/// first collect, and after collects that answered `Pending` (two here).
#[test]
fn a_call_is_submitted_once_then_collected_under_its_id_until_ready() {
    let rows: [(&str, Answer, Vec<Asked>); 3] = [
        (
            "answered at its submit",
            Answer::AtSubmit,
            vec![Asked::Submit(ID, 1)],
        ),
        (
            "answered at its first collect",
            Answer::AfterPendingCollects(0),
            vec![Asked::Submit(ID, 1), Asked::Collect(ID)],
        ),
        (
            "answered after two pending collects",
            Answer::AfterPendingCollects(2),
            vec![
                Asked::Submit(ID, 1),
                Asked::Collect(ID),
                Asked::Collect(ID),
                Asked::Collect(ID),
            ],
        ),
    ];
    let (shots, flips) = ([ShotId(0), ShotId(1)], [FakeFlip]);
    let call = [Batch::new(&shots, &flips)];
    for (row, answer, expected) in rows {
        let mut executor = RecordingExecutor::answering(answer);
        let mut replies = Replies::default();
        replies.readouts.push(false);

        poll_until_ready(submit_and_collect(
            &mut executor,
            ID,
            &call,
            Seed(3),
            &mut replies,
        ));

        assert_eq!(executor.asked, expected, "{row}");
        assert_eq!(
            replies.readouts,
            [false, true, true],
            "{row}: one readout per shot, after the one held before"
        );
    }
}

/// A driver that stops awaiting a call, as a run cut short does, drops the
/// future: the call stays in flight below, for the caller to collect or for
/// the run's end to abandon. Dropping it asks the executor nothing.
#[test]
fn a_call_dropped_before_ready_stays_in_flight() {
    let (shots, flips) = ([ShotId(0)], [FakeFlip]);
    let call = [Batch::new(&shots, &flips)];
    let mut executor = RecordingExecutor::answering(Answer::AfterPendingCollects(1));
    let mut replies = Replies::default();
    {
        let mut future = pin!(submit_and_collect(
            &mut executor,
            ID,
            &call,
            Seed(3),
            &mut replies,
        ));
        let mut cx = Context::from_waker(Waker::noop());
        assert!(
            future.as_mut().poll(&mut cx).is_pending(),
            "the submit leaves the call in flight"
        );
    }

    assert_eq!(executor.asked, [Asked::Submit(ID, 1)]);
    assert!(replies.readouts.is_empty(), "no reply was appended");
}

/// The polls after which a call that is not ready counts as stuck: the
/// tests' calls take at most four.
const MAX_POLLS: usize = 16;

/// Polls `future` until it is ready, as a runtime does after each wake,
/// and expects the call to reply within [`MAX_POLLS`] polls.
fn poll_until_ready(future: impl Future<Output = Result<(), ProtocolError>>) {
    let mut future = pin!(future);
    let mut cx = Context::from_waker(Waker::noop());
    for _ in 0..MAX_POLLS {
        if let Poll::Ready(result) = future.as_mut().poll(&mut cx) {
            result.expect("the call replies");
            return;
        }
    }
    panic!("the call is not ready after {MAX_POLLS} polls");
}

/// When [`RecordingExecutor`] answers a call.
#[derive(Clone, Copy)]
enum Answer {
    /// At its submit, with no collect.
    AtSubmit,
    /// At a collect, after this many collects answered `Pending`.
    AfterPendingCollects(usize),
}

/// What [`RecordingExecutor`] was asked, in order.
#[derive(Debug, PartialEq)]
enum Asked {
    /// A submit, under its call's id, with the number of the call's
    /// batches.
    Submit(CallId, usize),
    /// A collect, under its call's id.
    Collect(CallId),
    /// An end of shots.
    EndShots,
    /// The run's finish.
    Finish,
}

/// An executor that records what it is asked, and answers its one call in
/// flight as [`Answer`] says, with one readout, `true`, per shot. It keeps
/// no waker: the tests poll again without waiting for a wake.
struct RecordingExecutor {
    /// When it answers the call in flight; counts down the pending collects.
    answer: Answer,
    /// The shots of the call in flight, one readout each.
    shots: usize,
    /// What it was asked, in order.
    asked: Vec<Asked>,
}

impl RecordingExecutor {
    /// An executor that answers each call as `answer` says.
    fn answering(answer: Answer) -> Self {
        Self {
            answer,
            shots: 0,
            asked: Vec::new(),
        }
    }

    /// Appends the reply to the call in flight: one readout per shot.
    fn reply(&self, replies: &mut Replies<FakeCoinSet>) {
        replies.readouts.extend(iter::repeat_n(true, self.shots));
    }
}

impl Executor for RecordingExecutor {
    type Set = FakeCoinSet;

    fn accepted_set(&self) -> &FakeCoinSet {
        &FakeCoinSet
    }

    fn submit(
        &mut self,
        _: &mut Context<'_>,
        id: CallId,
        call: &[Batch<'_, FakeCoinSet>],
        _: Seed,
        replies: &mut Replies<FakeCoinSet>,
    ) -> Poll<Result<(), ProtocolError>> {
        self.asked.push(Asked::Submit(id, call.len()));
        self.shots = call.iter().map(|batch| batch.shots.len()).sum();
        if let Answer::AtSubmit = self.answer {
            self.reply(replies);
            return Poll::Ready(Ok(()));
        }
        Poll::Pending
    }

    fn collect(
        &mut self,
        _: &mut Context<'_>,
        id: CallId,
        replies: &mut Replies<FakeCoinSet>,
    ) -> Poll<Result<(), ProtocolError>> {
        self.asked.push(Asked::Collect(id));
        if let Answer::AfterPendingCollects(left @ 1..) = &mut self.answer {
            *left -= 1;
            return Poll::Pending;
        }
        self.reply(replies);
        Poll::Ready(Ok(()))
    }

    fn end_shots(&mut self, _: &[ShotId]) {
        self.asked.push(Asked::EndShots);
    }

    fn finish(&mut self) {
        self.asked.push(Asked::Finish);
    }
}
