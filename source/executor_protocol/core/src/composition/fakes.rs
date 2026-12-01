//! The fakes only the compositions' tests use: devices and adapters whose
//! calls take several polls, a device recording the shots it is told to
//! end, and one marking shots.
//!
//! The compositions' tests compose them with the shared fakes of
//! `crate::fakes`, to check how a composition carries a call across polls
//! and ends a run's shots:
//! - a device whose reply comes after a round trip, so that the executor
//!   last sees a call left pending, resumed, dropped, or followed by another
//!   ([`FakeRoundTripExecutor`]);
//! - a device whose replies come from its own processor thread, so that
//!   runs sharing one thread each have a call in the device at once
//!   ([`FakeDeviceProcessor`]);
//! - adapters whose calls take a test's scripted steps, or are recorded
//!   locally, so that an adapter on an executor converts each outcome
//!   ([`FakeScriptedStepsAdapter`], [`FakeLocalRecordAdapter`]);
//! - a device that records the shots it is told to end, so that a run's
//!   tests see which shots it ends, and in how many calls
//!   ([`FakeEndRecordingExecutor`]);
//! - a device that marks shots, whose reply may hold one status too few
//!   or too many, so that the executor last fails a miscounted reply
//!   ([`FakeMarkerExecutor`]).
//!
//! Also here: [`FIXED_SEED`] and [`DETERMINISTIC`], for runs whose records
//! a test compares, and [`all_on_this_thread`], which polls many runs
//! together on one thread.

mod end_recording_executor;
mod local_record_adapter;
mod marker_executor;
mod queued_device_executor;
mod round_trip_executor;
mod scripted_steps_adapter;

use std::future::poll_fn;
use std::pin::Pin;
use std::task::Poll;

pub use end_recording_executor::{FakeEndRecordingExecutor, FakeEnded};
pub use local_record_adapter::FakeLocalRecordAdapter;
pub use marker_executor::{FakeMarkerExecutor, FakeStatusCount};
pub use queued_device_executor::FakeDeviceProcessor;
pub use round_trip_executor::FakeRoundTripExecutor;
pub use scripted_steps_adapter::{FakeAdaptStep, FakeScriptedStepsAdapter};

use crate::fakes::FakeGate;

/// The seed of runs whose records a test compares: a run without one
/// draws its own, and two such runs differ.
pub const FIXED_SEED: Option<u64> = Some(0);

/// A program with no randomness, so that any composition records the same.
pub const DETERMINISTIC: [FakeGate; 6] = [
    FakeGate::X(0),
    FakeGate::Cx(0, 1),
    FakeGate::Mz(0),
    FakeGate::Mz(1),
    FakeGate::Reset(0),
    FakeGate::Mz(0),
];

/// Runs `futures` together on the calling thread, as one task: each wake
/// polls every future not yet finished. Returns their outputs in order.
/// It waits with the `futures` crate's `block_on`, not this crate's
/// [`block_on`], so these runs also show that a run works under another
/// executor.
///
/// [`block_on`]: crate::block_on
pub fn all_on_this_thread<F: Future>(futures: Vec<F>) -> Vec<F::Output> {
    let mut running: Vec<Pin<Box<F>>> = futures.into_iter().map(Box::pin).collect();
    let mut outputs: Vec<Option<F::Output>> = running.iter().map(|_| None).collect();
    futures::executor::block_on(poll_fn(|cx| {
        for (future, output) in running.iter_mut().zip(&mut outputs) {
            if output.is_none()
                && let Poll::Ready(done) = future.as_mut().poll(cx)
            {
                *output = Some(done);
            }
        }
        if outputs.iter().all(Option::is_some) {
            Poll::Ready(())
        } else {
            Poll::Pending
        }
    }));
    outputs
        .into_iter()
        .map(|output| output.expect("every future finished"))
        .collect()
}
