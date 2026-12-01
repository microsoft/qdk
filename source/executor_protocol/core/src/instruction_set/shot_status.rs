//! A set's per-shot status: what readouts cannot carry (a leak, a
//! rejection), reported shot by shot. An executor appends a status for each
//! shot of each batch to its reply, and the driver reads it beside the
//! shot's readouts.
//!
//! For instance, Qodec's runtime flags are instructions with no readout:
//! their only result is a condition the shot met, such as a rejection by
//! the device. A set with no status uses `()`, and pays nothing for it.

use serde::Serialize;
use serde::de::DeserializeOwned;

/// A set's result for one shot of one batch, even if the batch read
/// nothing: a device's flag, such as a leak or a rejection.
///
/// An executor of a set that reports statuses gives one per shot of each
/// batch; the composition checks that count ([`Replies`](crate::Replies)).
/// Each status comes from the call that ran its batch. A status read back
/// from a serde value equals the one written
/// ([`InstructionSet`](crate::InstructionSet)).
pub trait ShotStatus: Clone + Default + Serialize + DeserializeOwned + 'static {
    /// Whether the set reports statuses; `()` reports none, and the
    /// composition then neither stores nor counts them.
    const REPORTED: bool = true;
}

impl ShotStatus for () {
    const REPORTED: bool = false;
}
