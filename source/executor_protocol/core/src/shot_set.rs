//! The shots of a run, which [`Runner::run`](crate::Runner::run) and
//! [`Driver::drive`](crate::Driver::drive) take.
//!
//! It exists so that every run's shots are valid before it starts: at
//! least one, and each shot once. Every driver then relies on it, and none
//! checks it. Without it, an empty run would have no answer, and a shot
//! named twice would get two outputs.
//!
//! The cases that need it:
//! - a caller runs a program's shots, `ShotSet::ids(0..1000)`;
//! - a debugger reruns one shot alone, `ShotSet::ids([17])`, with the full
//!   run's seed;
//! - a shot set sent to another process is read back with the same rules.
//!
//! How Rust shapes it: **a `SmallVec` with room for one shot inline**, so
//! a shot set of one shot, as a rerun's, allocates nothing.

use std::collections::BTreeSet;

use serde::de::Error as _;
use serde::{Deserialize, Deserializer, Serialize, Serializer};
use smallvec::SmallVec;

use crate::ShotId;

/// The shots of a run, in the caller's order: at least one, and each shot
/// once (a run's shots and its seed, SHOT-3, `docs/rules.md`).
///
/// A run gives one output per shot, in this order, so a caller can rerun
/// one shot alone, or split a shot set across runs with one seed and join
/// their outputs. A set of one shot allocates nothing.
///
/// As a serde value, a shot set is written as its ids, in order; reading one
/// back refuses what [`ids`](Self::ids) refuses.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct ShotSet(SmallVec<[ShotId; 1]>);

impl ShotSet {
    /// The shots `ids`, in their order: `ids(0..4)`, `ids([2, 5, 6, 11])`,
    /// or two ranges joined, `ids([0..4, 8..10].into_iter().flatten())`.
    ///
    /// # Panics
    ///
    /// When `ids` is empty, which no run has an answer for, or names a shot
    /// twice, which would give that shot two outputs.
    #[must_use]
    #[track_caller]
    pub fn ids(ids: impl IntoIterator<Item = u32>) -> Self {
        let shots: SmallVec<[ShotId; 1]> = ids.into_iter().map(ShotId).collect();
        if let Some(fault) = fault_of(&shots) {
            panic!("{fault}");
        }
        Self(shots)
    }

    /// How many shots the shot set holds: at least one.
    #[must_use]
    #[expect(
        clippy::len_without_is_empty,
        reason = "a shot set is never empty, so `is_empty` would always be false"
    )]
    pub fn len(&self) -> usize {
        self.0.len()
    }

    /// The shots, in the caller's order.
    pub fn iter(&self) -> impl Iterator<Item = ShotId> + '_ {
        self.0.iter().copied()
    }

    /// The shots, in the caller's order, as a batch takes them
    /// ([`Batch::new`](crate::Batch::new)).
    #[must_use]
    pub fn as_slice(&self) -> &[ShotId] {
        &self.0
    }
}

// Written by hand, not derived: a derived `Deserialize` would accept an
// empty list or a repeated shot, which `ids` refuses.
impl Serialize for ShotSet {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.collect_seq(self.iter().map(|shot| shot.0))
    }
}

impl<'de> Deserialize<'de> for ShotSet {
    /// Reads the ids, refusing what [`ShotSet::ids`] refuses.
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let shots: SmallVec<[ShotId; 1]> = Vec::<u32>::deserialize(deserializer)?
            .into_iter()
            .map(ShotId)
            .collect();
        match fault_of(&shots) {
            Some(fault) => Err(D::Error::custom(fault)),
            None => Ok(Self(shots)),
        }
    }
}

/// Why `shots` cannot be a shot set: they are empty, or name a shot twice.
/// One rule for both ways of making a set, from ids and from a serde value.
fn fault_of(shots: &[ShotId]) -> Option<String> {
    if shots.is_empty() {
        return Some("a shot set needs at least one shot".to_owned());
    }
    first_repeat(shots).map(|shot| format!("shot {} is named twice in a shot set", shot.0))
}

/// The first of `items`, in their order, that an earlier one equals. Linear,
/// with no allocation, when the items increase, as ranges do.
fn first_repeat<T: Ord + Copy>(items: &[T]) -> Option<T> {
    if items.is_sorted_by(|a, b| a < b) {
        return None;
    }
    let mut seen = BTreeSet::new();
    items.iter().copied().find(|&item| !seen.insert(item))
}

#[cfg(test)]
mod tests;
