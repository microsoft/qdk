//! A call's id, given by the part that makes the call, so that the part
//! receiving it tells its calls in flight apart.
//!
//! It exists so that a part may take more than one call at a time
//! ([`CallLimits::max_calls_in_flight`]): each `submit` names the call it
//! starts, and a call left `Pending` is collected by a `collect` with its
//! id. Without it, a second call in flight could not be told from the
//! first one collected.
//!
//! The cases that need it:
//! - a program learns an instruction on one qubit while a call on another
//!   qubit of the same shot waits for its decoder, and sends it at once
//!   rather than wait for that call's reply;
//! - a device that queues several jobs takes a call while its earlier ones
//!   wait in its queue, and each is collected under its own id (the
//!   facilities' queued executor).
//!
//! [`CallLimits::max_calls_in_flight`]:
//!     crate::CallLimits::max_calls_in_flight

/// A call's id, given by its caller. A caller's calls in flight have
/// distinct ids. A caller with one call in flight may give every call the
/// same id, such as `CallId::default()`.
///
/// An id is free again:
/// - once its call is `Ready`;
/// - or once the part's `finish` forgets it.
///
/// A panic during a call frees no id: it fails the run (CALL-7).
///
/// A call under a pending call's id that the composition's check stops
/// does not free the id, which stays the pending call's:
/// - another call is refused;
/// - the pending call, made again on replies holding less, fails; made
///   again as it was left, it can still complete
///   ([`Executor::submit`](crate::Executor::submit) says who keeps that
///   failure).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct CallId(pub u64);
