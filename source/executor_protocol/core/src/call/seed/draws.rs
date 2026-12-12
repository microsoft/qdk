//! A stream of random draws from one seed, for a part that needs many
//! values from it (a noise model, a shuffled order).

use super::{GOLDEN_GAMMA, split_mix};

/// The `SplitMix64` stream from a seed: the same seed gives the same draws,
/// on every platform. Made by [`Seed::draws`](crate::Seed::draws).
///
/// `SplitMix64` (Steele, Lea and Flood, 2014) is not cryptographic: it
/// serves simulation, not secrets.
#[derive(Clone, Debug)]
pub struct Draws {
    /// The generator's state: the seed plus the golden gamma once per draw
    /// taken.
    state: u64,
}

impl Draws {
    /// The stream whose state starts at `seed`.
    pub(super) fn new(seed: u64) -> Self {
        Self { state: seed }
    }
}

impl Iterator for Draws {
    type Item = u64;

    /// The next draw: the state, advanced by the golden gamma, then mixed.
    /// The stream never ends.
    #[inline]
    fn next(&mut self) -> Option<u64> {
        let draw = split_mix(self.state);
        self.state = self.state.wrapping_add(GOLDEN_GAMMA);
        Some(draw)
    }

    fn size_hint(&self) -> (usize, Option<usize>) {
        (usize::MAX, None)
    }
}
