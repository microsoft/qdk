//! A device whose reply comes after a round trip: it leaves each call
//! pending once, as a device across a link does, and may stream its
//! reply's first part before the rest.
//!
//! The executor last's tests run their calls on it, because a call left
//! pending is where a caller can break the protocol:
//! - a caller drops its wait mid-call, then resumes the call, or starts a
//!   new wait that has lost part of the reply;
//! - a caller makes another call while one is pending;
//! - a run finishes with its call still pending.
//!
//! Streaming stands for a device that sends its readouts as they come.

use std::task::{Context, Poll, ready};

use crate::fakes::{FakeGateSet, FakeSimulatorExecutor};
use crate::{Batch, Capabilities, Executor, ProtocolError, Replies, Seed};

/// Replies to each call at its second `execute`, as a device whose reply
/// comes after a round trip: the first leaves the call pending.
pub struct FakeRoundTripExecutor<E: Executor = FakeSimulatorExecutor> {
    /// What computes its replies.
    device: E,
    /// Whether the call in progress was left pending once.
    waited: bool,
    /// Whether the device streams its reply: it appends the call's first
    /// readout, or its first status when the reply has no readout, before
    /// leaving the call pending.
    streams: bool,
    /// The rest of a streamed reply, appended when the call is ready.
    held: Replies<E::Set>,
}

impl FakeRoundTripExecutor {
    /// A two-qubit device.
    pub fn new() -> Self {
        Self::over(FakeSimulatorExecutor::new(FakeGateSet::all(2)))
    }
}

impl<E: Executor> FakeRoundTripExecutor<E> {
    /// `device`, replying after a round trip.
    pub fn over(device: E) -> Self {
        Self {
            device,
            waited: false,
            streams: false,
            held: Replies::default(),
        }
    }

    /// The same device, streaming its reply.
    pub fn streaming(mut self) -> Self {
        self.streams = true;
        self
    }
}

impl<E: Executor> Executor for FakeRoundTripExecutor<E> {
    type Set = E::Set;

    fn accepted_set(&self) -> &E::Set {
        self.device.accepted_set()
    }

    fn capabilities(&self) -> Capabilities {
        self.device.capabilities()
    }

    fn execute(
        &mut self,
        cx: &mut Context<'_>,
        call: &[Batch<'_, E::Set>],
        seed: Seed,
        replies: &mut Replies<E::Set>,
    ) -> Poll<Result<(), ProtocolError>> {
        if !self.waited {
            self.waited = true;
            if self.streams {
                ready!(self.device.execute(cx, call, seed, &mut self.held))?;
                if self.held.readouts.is_empty() {
                    replies.statuses.extend(self.held.statuses.drain(..1));
                } else {
                    replies.readouts.extend(self.held.readouts.drain(..1));
                }
            }
            cx.waker().wake_by_ref();
            return Poll::Pending;
        }
        self.waited = false;
        if self.streams {
            replies.readouts.append(&mut self.held.readouts);
            replies.statuses.append(&mut self.held.statuses);
            return Poll::Ready(Ok(()));
        }
        self.device.execute(cx, call, seed, replies)
    }
}
