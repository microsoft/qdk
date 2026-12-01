//! The run's seed, sent with each call, from which each part draws each
//! shot's randomness. A part that draws from the seed and the shot's id,
//! not from the shot's place in the call, gives a shot the same draws
//! whatever call it lands in, and in any run with the same seed. This
//! serves:
//! - a noise model: a shot's faults do not depend on the shots beside it,
//!   nor on how the shots are split into calls;
//! - a debugger that reruns one shot alone: it gets the readouts the shot
//!   gave in the full run;
//! - a caller that adds shots until an estimate converges: runs with one
//!   seed give what one larger run would give.
//!
//! A part with a second source of randomness, such as a noise model above
//! a simulator, derives its own seed ([`Seed::derive`]), so its draws are
//! unrelated to the simulator's. [`Draws`] is a stream from one seed, for a
//! part that needs many values.

mod draws;

pub use draws::Draws;

use serde::{Deserialize, Serialize};

use crate::ShotId;

/// The run's seed, sent with each call. A part that draws a shot's
/// randomness from the seed and the shot's id ([`shot`](Self::shot)), not
/// from the shot's place in the call, gives that shot the same draws
/// wherever it lands in a call, and in any run with the same seed.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Seed(pub u64);

impl Seed {
    /// The seed of a run: the caller's, or a drawn one when the caller fixes
    /// none, so that two unseeded runs differ.
    pub(crate) fn of_run(fixed: Option<u64>) -> Self {
        Self(fixed.unwrap_or_else(drawn))
    }

    /// A seed unrelated to this one and to its draws, for a second source
    /// of randomness, such as a noise model. The seed is mixed before
    /// `namespace` joins it; otherwise namespace 0 would give the first
    /// value of [`draws`](Self::draws).
    #[must_use]
    pub fn derive(self, namespace: u64) -> Self {
        Self(split_mix(split_mix(self.0) ^ namespace))
    }

    /// The seed of shot `id`'s randomness: the same whichever call the shot
    /// comes in, and wherever in it.
    #[must_use]
    pub fn shot(self, id: ShotId) -> u64 {
        split_mix(self.0 ^ split_mix(u64::from(id.0)))
    }

    /// The `SplitMix64` stream from this seed, for a part that needs many
    /// draws. A noise model, for instance, takes a shot's draws from
    /// `Seed(seed.shot(id)).draws()`.
    #[must_use]
    pub fn draws(self) -> Draws {
        Draws::new(self.0)
    }
}

/// A seed for a run that fixes none. It mixes three sources, so that two
/// runs differ:
/// - the standard library's random hasher keys, which differ between
///   processes where the platform gives random numbers;
/// - the time the process first drew a seed, where there is a clock;
/// - a count of the seeds drawn, so that two draws of one process differ
///   whatever the hasher's keys do: the standard library does not promise
///   new keys for each `RandomState`.
///
/// The clock is read once: a read costs about half a microsecond on some
/// systems, more than a short run's own work. On wasm32 no clock is read,
/// so unseeded runs differ across processes only where the platform gives
/// random numbers; a caller that needs them to differ there passes its own
/// seed.
fn drawn() -> u64 {
    use std::hash::{BuildHasher, Hasher};
    use std::sync::atomic::{AtomicU64, Ordering};
    static DRAWN: AtomicU64 = AtomicU64::new(0);
    let mut hasher = std::hash::RandomState::new().build_hasher();
    hasher.write_u64(DRAWN.fetch_add(1, Ordering::Relaxed));
    #[cfg(not(target_arch = "wasm32"))]
    hasher.write_u128(first_draw_time());
    hasher.finish()
}

/// The time, in ns since the Unix epoch, at which the process first drew a
/// seed; 0 when the clock reads before the epoch.
#[cfg(not(target_arch = "wasm32"))]
fn first_draw_time() -> u128 {
    static FIRST: std::sync::OnceLock<u128> = std::sync::OnceLock::new();
    *FIRST.get_or_init(|| {
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |since| since.as_nanos())
    })
}

/// The `SplitMix64` generator's step between states: 2^64 over the golden
/// ratio, odd, so the states run through every `u64` before repeating.
const GOLDEN_GAMMA: u64 = 0x9E37_79B9_7F4A_7C15;

/// One step of the `SplitMix64` generator: mixes `value` so that nearby
/// inputs give unrelated outputs.
#[must_use]
fn split_mix(value: u64) -> u64 {
    let mut z = value.wrapping_add(GOLDEN_GAMMA);
    z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    z ^ (z >> 31)
}

#[cfg(test)]
mod tests;
