use std::task::{Context, Poll, Waker};

use crate::fakes::{BELL, FakeGateSet, FakeHoldingDeviceExecutor, FakeTold, shots};
use crate::{Batch, Capabilities, Executor, Replies, Seed};

/// A boxed executor, as a composition of parts chosen at run time holds one,
/// and a borrowed one (`&mut`), as a driver or an adapter receives its
/// `below`, each act as the executor they hold: every method gives the held
/// executor's answer or reaches it. The held executor answers none of the
/// defaults, so a forgotten forward shows.
#[test]
fn a_boxed_or_borrowed_executor_acts_as_the_one_it_holds() {
    let holdings: [(&str, Holding); 2] = [
        ("boxed", |held| {
            let boxed: Box<dyn Executor<Set = FakeGateSet>> = Box::new(held);
            answers_after_a_run(boxed)
        }),
        ("borrowed", |mut held| answers_after_a_run(&mut held)),
    ];

    for (holding, answers_through_it) in holdings {
        let told = FakeTold::default();
        let held = FakeHoldingDeviceExecutor::new(&told);

        let answers = answers_through_it(held);

        assert_eq!(answers, held_answers(), "{holding}: answers");
        let received = told.lock().expect("no test thread panicked").clone();
        assert_eq!(received, RECEIVED, "{holding}: calls received");
    }
}

/// Holds an executor, in a box or borrowed, and returns its answers
/// through the holder after a run.
type Holding = fn(FakeHoldingDeviceExecutor) -> Answers;

/// The calls the held executor receives from `answers_after_a_run`, as it
/// writes them down.
const RECEIVED: [&str; 3] = ["execute 2 shots", "end 0 1", "finish"];

/// The held executor's own answers, each one no default gives.
fn held_answers() -> Answers {
    Answers {
        name: FakeHoldingDeviceExecutor::NAME.to_owned(),
        set: FakeGateSet::all(2),
        capabilities: FakeHoldingDeviceExecutor::CAPABILITIES,
    }
}

/// An executor's answer to each method that answers.
#[derive(Debug, PartialEq)]
struct Answers {
    /// Its `name`.
    name: String,
    /// Its `accepted_set`.
    set: FakeGateSet,
    /// Its `capabilities`.
    capabilities: Capabilities,
}

/// `executor`'s answers, after it runs a call of two shots, ends them,
/// and finishes the run.
fn answers_after_a_run(mut executor: impl Executor<Set = FakeGateSet>) -> Answers {
    let ids = shots(2);
    let mut replies = Replies::default();
    let executed = executor.execute(
        &mut Context::from_waker(Waker::noop()),
        &[Batch::new(&ids, &BELL)],
        Seed(0),
        &mut replies,
    );
    assert!(
        matches!(executed, Poll::Ready(Ok(()))),
        "the call completes at once"
    );
    executor.end_shots(&ids);
    executor.finish();
    Answers {
        name: executor.name().to_owned(),
        set: executor.accepted_set().clone(),
        capabilities: executor.capabilities(),
    }
}
