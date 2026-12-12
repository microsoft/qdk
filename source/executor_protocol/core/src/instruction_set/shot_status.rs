//! An instruction set's per-shot status: what happened to a shot as a
//! whole, which no instruction's readout carries. An executor appends a
//! status for each shot of each batch to its reply, and the driver reads it
//! beside the shot's readouts.
//!
//! For instance:
//! - Qodec rejects a shot when an instruction raises a flag that its
//!   call's selection refuses, and the run's caller then discards,
//!   retries or fails that shot. The flags themselves are the
//!   instruction's readouts.
//! - Neutral-atom experiments detect atom loss with fast erasure images,
//!   taken in each experimental run (Scholl et al., Nature 2023, Fig. 4a:
//!   "single-shot atom fluorescence images" and "three separate images
//!   for a given experimental run").
//!
//! An instruction set with no status uses `()`, and pays nothing for it.

use serde::Serialize;
use serde::de::DeserializeOwned;

/// An instruction set's result for one shot of one batch, even if the
/// batch read nothing: what happened to the shot, such as a rejection or
/// an atom lost.
///
/// An executor of an instruction set that reports statuses gives one per
/// shot of each batch; the composition checks that count
/// ([`Replies`](crate::Replies)). Each status comes from the call that ran
/// its batch. A status read back from a serde value equals the one written
/// ([`InstructionSet`](crate::InstructionSet)).
pub trait ShotStatus: Clone + Default + Serialize + DeserializeOwned + 'static {
    /// Whether the instruction set reports statuses; `()` reports none, and
    /// the composition then neither stores nor counts them.
    const REPORTED: bool = true;
}

impl ShotStatus for () {
    const REPORTED: bool = false;
}
