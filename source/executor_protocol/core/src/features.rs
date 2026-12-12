//! The [`Features`] an executor offers and the drivers and adapters above
//! it require, checked against each other when the parts are composed.
//!
//! It exists so that a part that relies on a guarantee beyond running
//! instructions is refused, when composed, on an executor that does not
//! give it, rather than run and give wrong results. Without it, a debugger
//! that reruns a shot on an executor that does not replay would show
//! readouts the full run never gave.
//!
//! The cases that need it are each feature's: [`Features::replay`] (a
//! debugger's rerun, a reproducible run) and
//! [`Features::mid_shot_readouts`] (classical feedback, a debugger stepping
//! a shot).
//!
//! The rest of the file: the two operations the composition checks use,
//! the features two parts require together and those an offer lacks.

use serde::{Deserialize, Serialize};

/// The composition's features: guarantees an executor may give beyond
/// running instructions, which some drivers and adapters rely on. Currently
/// replay or mid-shot readouts, each present or not.
///
/// An executor states those it offers
/// ([`Capabilities::features`](crate::Capabilities::features)); a driver or
/// an adapter, those it requires of the executor below it
/// ([`Driver::required_features`](crate::Driver::required_features),
/// [`Adapter::required_features`](crate::Adapter::required_features)).
/// Adapters keep every feature when they meet its conditions
/// ([`replay`](Self::replay) says when an adapter that reorders
/// instructions keeps it), so a requirement is met when the composition's
/// executor offers it. Composing is refused otherwise, naming the part that
/// requires the feature and the executor.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Features {
    /// A fresh shot rerun with the same setup, id, seed and program gives:
    /// - exactly the same readouts, each at its program position;
    /// - statuses that each mean the same.
    ///
    /// It holds for a shot rerun alone too, and across every schedule the
    /// order law of [`Executor::submit`](crate::Executor::submit)
    /// permits, given each part's stated preconditions: `submit`'s
    /// grouping and interleaving rule says when an adapter that reorders
    /// instructions keeps replay. A part may impose the order replay needs
    /// (a merging adapter fixes the order of independent steps); its
    /// callers need not reproduce its submits or collects. For instance:
    /// - a debugger reruns one shot alone and gets the readouts it gave in
    ///   the full run, so a fault seen once can be examined again;
    /// - a run with a fixed seed is reproducible, so a caller can add shots
    ///   until an estimate converges and get what one larger run would give.
    pub replay: bool,
    /// A shot's readouts reach the caller while the shot is live, so the
    /// caller may choose the shot's next instructions from them and send
    /// them in a later call. For instance:
    /// - a program with classical feedback measures a qubit, then flips it
    ///   back only if it read one;
    /// - a debugger steps a shot one instruction at a time and shows each
    ///   readout as it comes.
    pub mid_shot_readouts: bool,
}

impl Features {
    /// The features either of `self` and `other` holds: what two parts,
    /// one on the other, require together.
    #[must_use]
    pub fn union(self, other: Self) -> Self {
        Self {
            replay: self.replay || other.replay,
            mid_shot_readouts: self.mid_shot_readouts || other.mid_shot_readouts,
        }
    }

    /// The name of each feature `self` holds that `offered` lacks.
    pub fn missing_from(self, offered: Self) -> impl Iterator<Item = &'static str> {
        [
            ("replay", self.replay && !offered.replay),
            (
                "mid_shot_readouts",
                self.mid_shot_readouts && !offered.mid_shot_readouts,
            ),
        ]
        .into_iter()
        .filter_map(|(name, missing)| missing.then_some(name))
    }
}

#[cfg(test)]
mod tests;
