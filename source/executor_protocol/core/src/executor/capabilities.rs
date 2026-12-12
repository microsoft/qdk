//! What an executor offers the driver and adapters composed on it: the
//! features it gives, its limit on a call's shots, and its limit on calls
//! in flight. Composing checks the features a driver or adapter requires
//! against this offer, so a mismatch is refused before any shot runs,
//! naming the parts at fault.
//!
//! Cases that need each:
//! - features: a debugger that reruns one shot needs an executor that
//!   replays; a program with classical feedback needs one that gives
//!   readouts mid-shot ([`Features`] gives the cases);
//! - the limit: a quantum computer reached through a cloud service may take
//!   at most a set number of shots in one job, and each device states its
//!   own (Amazon Braket's quotas, for instance). A driver that sends more
//!   in one call is refused; to run on such a device, the driver composes
//!   the facilities' call-splitting adapter ([`CallLimits`]). A service
//!   that states no such limit keeps the default, no limit: Azure Quantum,
//!   for instance, bounds a subscription's use over time, not one job's
//!   shots, so its executor offers no limit and refuses a call once the
//!   quota is spent ([`Executor::submit`](crate::Executor::submit));
//! - the calls in flight: a program that learns an instruction on one
//!   qubit while a call on another qubit waits for its decoder sends it at
//!   once, as a second call in flight, to an executor that takes more than
//!   one; every other executor takes one call at a time, the default.

use std::num::NonZeroU32;

use serde::{Deserialize, Serialize};

use crate::Features;

/// What an executor offers the parts composed on it: its features and its
/// limits on its calls ([`Executor::capabilities`] says when it is read).
/// The default has no feature, no limit on a call's shots, and one call in
/// flight.
///
/// The protocol may declare more features and limits. Each new one
/// defaults to what parts written before it assume (no feature, no limit,
/// or one call at a time, as for `max_calls_in_flight`), and a value
/// written without it reads back as that default. A part that builds these
/// values from their defaults (`..Default::default()`) keeps compiling.
///
/// [`Executor::capabilities`]: crate::Executor::capabilities
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Capabilities {
    /// The features it offers.
    pub features: Features,
    /// Its limits on its calls.
    pub limits: CallLimits,
}

/// An executor's limits on its calls: on a call's shots, and on its calls
/// in flight. The composition refuses a call over either: over the shots
/// limit before the executor, over the calls-in-flight limit at every join.
///
/// A call that holds more shots than `max_shots_per_call` is refused
/// before it reaches the executor, naming the part above that was to keep
/// the limit: the driver, or the adapter nearest the executor that offers
/// a limit of its own on a call's shots
/// ([`Adapter::offered_limits`](crate::Adapter::offered_limits)); every
/// other adapter keeps the limit below. A driver whose calls hold more
/// shots than an executor takes composes the facilities' call-splitting
/// adapter, which sends each call as several calls of whole shots and
/// offers no limit above.
///
/// Every other limit is the executor's to check
/// ([`Executor::submit`](crate::Executor::submit)). An executor cannot
/// run a shot too large for it in pieces unless it offers
/// [`Features::mid_shot_readouts`](crate::Features::mid_shot_readouts), so
/// that its caller can send the shot over several calls.
///
/// `max_calls_in_flight` is the most calls a caller may leave `Pending` at
/// once, each with its own [`CallId`](crate::CallId): one, the default,
/// for an executor that takes one call at a time.
/// [`Executor::submit`](crate::Executor::submit) gives the laws such an
/// executor keeps. A caller never makes more; the composition refuses one
/// over the limit.
///
/// Both limits are 32-bit counts, so that a part in another process reads
/// the limits it is sent as they were written, whatever the width of
/// either side's `usize`. As a serde value, a count of zero is refused when
/// read; limits read without `max_calls_in_flight`, as a part written
/// before that limit existed sends them, take one call at a time.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct CallLimits {
    /// The most shots in one `Executor::submit`, counting each distinct
    /// [`ShotId`](crate::ShotId) once, however many of the call's batches
    /// hold it; `None`, the default, for no limit. It is never zero, which
    /// would leave no room for any work; beware that `NonZeroU32::new(0)`
    /// is `None`, no limit.
    pub max_shots_per_call: Option<NonZeroU32>,
    /// The most calls in flight at once, each with its own
    /// [`CallId`](crate::CallId); one, the default, takes one call at a
    /// time.
    #[serde(default = "one_call")]
    pub max_calls_in_flight: NonZeroU32,
}

impl Default for CallLimits {
    /// No limit on a call's shots, and one call at a time.
    fn default() -> Self {
        Self {
            max_shots_per_call: None,
            max_calls_in_flight: one_call(),
        }
    }
}

/// One call in flight: the default limit.
fn one_call() -> NonZeroU32 {
    NonZeroU32::MIN
}

#[cfg(test)]
mod tests;
