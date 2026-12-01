//! How a caller with no async runtime waits for a future, such as a run.
//!
//! A run is a future ([`Runner::run`](crate::Runner::run)), so a caller with
//! an async runtime, such as a service serving many runs, awaits it beside
//! its other work. Many callers have none, and should not need one as a
//! dependency:
//! - a program called through a C interface, which waits for its answer;
//! - the far end of a link, which runs each call it receives on its thread;
//! - a test, or a tool run from the command line.
//!
//! It exists so that these callers wait for a run with one call, and the
//! core depends on no async runtime.
//!
//! How Rust shapes it:
//! - **A future does nothing until polled.** Rust's futures are lazy:
//!   someone must call `poll` until it returns `Ready`, and the standard
//!   library leaves that loop to the caller. [`block_on`] is that loop,
//!   in a few lines.
//! - **Parking between polls.** A future that returns `Pending` promises
//!   to wake its waker once it can progress. This waker unparks the
//!   waiting thread, which sleeps meanwhile rather than spinning.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::task::{Context, Poll, Wake, Waker};
use std::thread::Thread;

/// Polls `future` on this thread until it is ready, parking the thread
/// between polls until the future's waker is woken, from any thread.
///
/// A wake that comes before the thread parks, even during the poll, is not
/// lost: the flag it sets makes the thread poll again at once. A spurious
/// unpark is harmless: the thread parks again. Each call has a waker of its
/// own, so a part may itself block on a future inside a run.
pub fn block_on<F: Future>(future: F) -> F::Output {
    let thread_waker = Arc::new(ThreadWaker {
        thread: std::thread::current(),
        woken: AtomicBool::new(false),
    });
    let waker = Waker::from(Arc::clone(&thread_waker));
    let mut context = Context::from_waker(&waker);
    let mut future = std::pin::pin!(future);
    loop {
        if let Poll::Ready(output) = future.as_mut().poll(&mut context) {
            return output;
        }
        while !thread_waker.woken.swap(false, Ordering::Acquire) {
            std::thread::park();
        }
    }
}

/// A waker that marks itself woken, then unparks one thread.
struct ThreadWaker {
    /// The thread that polls the future, parked between polls.
    thread: Thread,
    /// Set by a wake, cleared by the thread before it polls again.
    woken: AtomicBool,
}

impl Wake for ThreadWaker {
    fn wake(self: Arc<Self>) {
        self.wake_by_ref();
    }

    fn wake_by_ref(self: &Arc<Self>) {
        self.woken.store(true, Ordering::Release);
        self.thread.unpark();
    }
}

#[cfg(test)]
mod tests;
