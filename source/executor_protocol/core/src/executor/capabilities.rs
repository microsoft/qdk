//! What an executor offers the driver and adapters composed on it: the
//! features it gives, and its limit on a call's shots. Composing checks the
//! features a driver or adapter requires against this offer, so a mismatch
//! is refused before any shot runs, naming the parts at fault.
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
//!   quota is spent ([`Executor::execute`](crate::Executor::execute)).

use std::num::NonZeroUsize;

use serde::{Deserialize, Serialize};

use crate::Features;

/// What an executor offers the parts composed on it: its features and its limit
/// on a call's shots ([`Executor::capabilities`] says when it is read). The
/// default has no feature and no limit.
///
/// [`Executor::capabilities`]: crate::Executor::capabilities
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Capabilities {
    /// The features it offers.
    pub features: Features,
    /// Its limit on a call's shots.
    pub limits: CallLimits,
}

/// An executor's limit on a call's shots, which the composition checks on
/// each call.
///
/// A call that holds more shots than `max_shots_per_call` is refused
/// before it reaches the executor, naming the part above that was to keep
/// the limit: the driver, or the adapter nearest the executor that offers
/// a limit of its own
/// ([`Adapter::offered_limits`](crate::Adapter::offered_limits)); every
/// other adapter keeps the limit below. A driver whose calls hold more
/// shots than an executor takes composes the facilities' call-splitting
/// adapter, which sends each call as several calls of whole shots and
/// offers no limit above.
///
/// Every other limit is the executor's to check
/// ([`Executor::execute`](crate::Executor::execute)). An executor cannot
/// run a shot too large for it in pieces unless it offers
/// [`Features::mid_shot_readouts`](crate::Features::mid_shot_readouts), so
/// that its caller can send the shot over several calls.
///
/// As a serde value, a limit is a 64-bit count, or none for no limit, so
/// that a reader whose `usize` is narrower than the writer's reads no limit
/// as no limit; a count past its `usize` is no limit there either, since no
/// call it can make holds that many shots. A count of zero is refused when
/// read.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct CallLimits {
    /// The most shots in one `Executor::execute`, counting each distinct
    /// [`ShotId`](crate::ShotId) once, however many of the call's batches
    /// hold it; `None`, the default, for no limit. It is never zero, which
    /// would leave no room for any work; beware that `NonZeroUsize::new(0)`
    /// is `None`, no limit.
    #[serde(with = "shot_limit_as_u64")]
    pub max_shots_per_call: Option<NonZeroUsize>,
}

/// A shot limit as a serde value: `Option<u64>`, `None` for no limit, as
/// [`CallLimits`] says.
mod shot_limit_as_u64 {
    use std::num::{NonZeroU64, NonZeroUsize};

    use serde::{Deserialize, Deserializer, Serialize, Serializer};

    #[expect(
        clippy::trivially_copy_pass_by_ref,
        clippy::ref_option,
        reason = "serde's `with` passes the field by reference"
    )]
    pub(super) fn serialize<S: Serializer>(
        limit: &Option<NonZeroUsize>,
        serializer: S,
    ) -> Result<S::Ok, S::Error> {
        let written = limit.map(|count| NonZeroU64::try_from(count).unwrap_or(NonZeroU64::MAX));
        written.serialize(serializer)
    }

    pub(super) fn deserialize<'de, D: Deserializer<'de>>(
        deserializer: D,
    ) -> Result<Option<NonZeroUsize>, D::Error> {
        let read = Option::<NonZeroU64>::deserialize(deserializer)?;
        Ok(limit_read(read))
    }

    /// The limit a reader reads for `read`, of its `usize` type: no limit
    /// for a count past it. Generic so that the tests can read as a reader
    /// whose `usize` is narrower than theirs.
    pub(super) fn limit_read<N: TryFrom<NonZeroU64>>(read: Option<NonZeroU64>) -> Option<N> {
        read.and_then(|count| N::try_from(count).ok())
    }
}

#[cfg(test)]
mod tests;
