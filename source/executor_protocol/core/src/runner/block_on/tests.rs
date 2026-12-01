use std::future::poll_fn;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, mpsc};
use std::task::Poll;
use std::thread;
use std::time::Duration;

use futures::channel::oneshot;

use super::block_on;

/// How long a scenario may take before it counts as hung.
const HUNG_AFTER: Duration = Duration::from_secs(10);

/// How long a test's waking thread waits before it wakes the future, so
/// that a poll made without a wake would come first: a claim that the
/// future was not polled needs the wake to come later.
const WAKE_AFTER: Duration = Duration::from_millis(50);

/// A part that waits inside a run (a part relaying calls to another process,
/// which runs its own composition) blocks on its future while its caller
/// blocks on the run; the part's future is woken from another thread.
#[test]
fn a_future_blocked_on_inside_another_completes() {
    let output = block_on(async {
        let (answer, answered) = oneshot::channel();
        let answering = thread::spawn(move || answer.send(41).expect("the receiver waits"));
        let received = block_on(answered).expect("the other thread answers");
        answering.join().expect("the answering thread ends");
        received + 1
    });

    assert_eq!(output, 42);
}

/// A part that waits inside a run wakes the run while it is polled, then
/// blocks on a future of its own. That nested wait parks the thread, which
/// takes the unpark the run's wake left. The run is still polled again at
/// once: its own waker keeps the wake, not the thread.
#[test]
fn a_wake_during_a_poll_outlives_a_nested_wait_that_parks_the_thread() {
    let polls = on_a_worker(|| {
        let mut polls = 0;
        block_on(poll_fn(|context| {
            polls += 1;
            if polls > 1 {
                return Poll::Ready(polls);
            }
            context.waker().wake_by_ref();
            block_on(poll_fn(|_| {
                thread::park();
                Poll::Ready(())
            }));
            Poll::Pending
        }))
    });

    assert_eq!(polls, Some(2), "the wake given during the poll is lost");
}

/// A future is polled again only when its waker was woken since its last
/// poll, so it is not polled for nothing:
/// - a wake that a poll already answered buys no second poll;
/// - something other than the future's waker may unpark the thread parked
///   between polls (a library that unparks threads it does not own, or
///   `std::thread::park` returning spuriously): `block_on` parks again.
///
/// The first poll wakes its own waker, which buys the second poll. The
/// second unparks its own thread before it returns, so the unpark is there
/// before the thread parks; the waker is woken [`WAKE_AFTER`] later, for
/// the third poll.
#[test]
fn a_future_is_polled_again_only_when_woken_since_its_last_poll() {
    let polls = on_a_worker(|| {
        let ready = Arc::new(AtomicBool::new(false));
        let mut waking = None;
        let mut polls = 0;
        let output = block_on(poll_fn(|context| {
            polls += 1;
            if ready.load(Ordering::Acquire) {
                return Poll::Ready(polls);
            }
            if polls == 1 {
                context.waker().wake_by_ref();
            } else if waking.is_none() {
                thread::current().unpark();
                let waker = context.waker().clone();
                let ready = Arc::clone(&ready);
                waking = Some(thread::spawn(move || {
                    thread::sleep(WAKE_AFTER);
                    ready.store(true, Ordering::Release);
                    waker.wake();
                }));
            }
            Poll::Pending
        }));
        waking
            .expect("the second poll starts the waking thread")
            .join()
            .expect("the waking thread ends");
        output
    });

    assert_eq!(polls, Some(3), "the future was polled without a wake");
}

/// Runs `scenario` on a thread of its own and gives its result, or `None` if
/// it takes longer than [`HUNG_AFTER`]. A hung thread is then unparked
/// until it ends, so that a `block_on` that loses a wake fails the test
/// instead of hanging it.
fn on_a_worker<T: Send + 'static>(scenario: impl FnOnce() -> T + Send + 'static) -> Option<T> {
    let (done, finished) = mpsc::channel();
    let worker = thread::spawn(move || {
        // The test may have stopped waiting; the result is then unread.
        let _ = done.send(scenario());
    });
    if let Ok(result) = finished.recv_timeout(HUNG_AFTER) {
        worker
            .join()
            .expect("the scenario ends once it gives its result");
        return Some(result);
    }
    for _ in 0..100 {
        if worker.is_finished() {
            break;
        }
        worker.thread().unpark();
        thread::sleep(Duration::from_millis(10));
    }
    if worker.is_finished() {
        worker.join().expect("the scenario does not panic");
    }
    None
}
