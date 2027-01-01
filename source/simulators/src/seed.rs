// Copyright (c) Microsoft Corporation.
// Licensed under the MIT License.

//! Seeds for simulation random number generators.
//!
//! [`Seed`] is opaque: pass it down unchanged, derive per-shot or per-evaluation seeds with
//! [`Seed::shot`] / [`Seed::evaluation`], and create each generator with [`Seed::rng`] and its
//! [`RngRole`].

use rand::{Rng as _, SeedableRng as _, rngs::StdRng};

#[cfg(test)]
mod tests;

/// Purpose of a generator. Values are hashed into every key, so changing them alters seeded output.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RngRole {
    Measurement = 0,
    Noise = 1,
    Classical = 2,
}

/// Opaque seed for a simulation, shot, or evaluation.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Seed(u64);

const RNG_DOMAIN: [u8; 8] = *b"qdk-rand";
const SEED_DOMAIN: [u8; 8] = *b"qdk-seed";

const SHOT: u64 = 0;
const EVALUATION: u64 = 1;

fn key(domain: [u8; 8], seed: u64, kind: u64, index: u64) -> [u8; 32] {
    let mut key = [0; 32];
    key[..8].copy_from_slice(&domain);
    key[8..16].copy_from_slice(&seed.to_le_bytes());
    key[16..24].copy_from_slice(&kind.to_le_bytes());
    key[24..32].copy_from_slice(&index.to_le_bytes());
    key
}

impl Seed {
    /// A seed chosen by the user.
    #[must_use]
    pub fn new(seed: u64) -> Self {
        Self(seed)
    }

    /// A seed drawn from system entropy, for runs that weren't given one.
    #[must_use]
    pub fn system() -> Self {
        Self(rand::rng().next_u64())
    }

    /// The seed of shot `shot` of a run.
    #[must_use]
    pub fn shot(self, shot: u64) -> Self {
        self.derive(SHOT, shot)
    }

    /// The seed of evaluation `n` in a long-lived session, such as successive `eval` calls.
    #[must_use]
    pub fn evaluation(self, n: u64) -> Self {
        self.derive(EVALUATION, n)
    }

    /// Creates the generator for `role`.
    #[must_use]
    pub fn rng(self, role: RngRole) -> StdRng {
        StdRng::from_seed(key(RNG_DOMAIN, self.0, role as u64, 0))
    }

    fn derive(self, kind: u64, index: u64) -> Self {
        Self(StdRng::from_seed(key(SEED_DOMAIN, self.0, kind, index)).next_u64())
    }
}

impl From<u64> for Seed {
    fn from(seed: u64) -> Self {
        Self::new(seed)
    }
}

/// Returns whether any value repeats across the first 64 draws of `rngs`.
#[doc(hidden)]
#[must_use]
pub fn share_draws<R: rand::Rng>(rngs: impl IntoIterator<Item = R>) -> bool {
    const DRAWS: usize = 64;
    let mut seen = rustc_hash::FxHashSet::default();
    rngs.into_iter()
        .any(|mut rng| (0..DRAWS).any(|_| !seen.insert(rng.next_u64())))
}
