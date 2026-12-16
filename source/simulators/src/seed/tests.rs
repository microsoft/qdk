// Copyright (c) Microsoft Corporation.
// Licensed under the MIT License.

use super::{RngRole, Seed};
use expect_test::expect;
use rand::{Rng, SeedableRng as _, rngs::StdRng};
use rustc_hash::FxHashSet;
use std::fmt::Write as _;

const ROLES: [RngRole; 3] = [RngRole::Measurement, RngRole::Noise, RngRole::Classical];

/// Identical or offset streams repeat a value within the window; independent ones almost never do.
fn share_draws(rngs: impl IntoIterator<Item = impl Rng>) -> bool {
    let mut seen = FxHashSet::default();
    rngs.into_iter()
        .any(|mut rng| (0..64).any(|_| !seen.insert(rng.next_u64())))
}

#[test]
fn share_draws_detects_offset_copies_of_a_stream() {
    let mut offset = StdRng::seed_from_u64(0);
    for _ in 0..3 {
        offset.next_u64();
    }
    assert!(share_draws([StdRng::seed_from_u64(0), offset]));
}

#[test]
fn generators_of_a_seed_and_its_shots_and_evaluations_are_independent() {
    for value in [0, 1, 2, 42, u64::MAX] {
        let seed = Seed::new(value);
        let seeds = [
            seed,
            seed.shot(0),
            seed.shot(1),
            seed.evaluation(0),
            seed.evaluation(1),
        ];
        // Includes the generator a component gets if it seeds with the raw value directly.
        let rngs = std::iter::once(StdRng::seed_from_u64(value)).chain(
            seeds
                .into_iter()
                .flat_map(|seed| ROLES.map(|role| seed.rng(role))),
        );
        assert!(!share_draws(rngs), "streams of seed {value} share draws");
    }
}

#[test]
fn nearby_seeds_shots_and_evaluations_get_distinct_seeds() {
    let mut distinct = FxHashSet::default();
    for value in 0..4 {
        let seed = Seed::new(value);
        for n in 0..256 {
            for derived in [seed.shot(n), seed.evaluation(n)] {
                assert!(
                    distinct.insert(derived.0),
                    "{derived:?} from seed {value} repeats another derived seed"
                );
            }
        }
    }
}

#[test]
fn derived_values_are_stable() {
    // `StdRng` may change its algorithm in a new `rand` release, which would change every seeded
    // result. If that is intended, update with `UPDATE_EXPECT=1`.
    let seed = Seed::new(0);
    let mut actual = String::new();
    for role in ROLES {
        let value = seed.rng(role).next_u64();
        writeln!(actual, "{role:?}: {value:#018x}").expect("writing should succeed");
    }
    writeln!(actual, "shot(1): {:#018x}", seed.shot(1).0).expect("writing should succeed");
    writeln!(actual, "evaluation(1): {:#018x}", seed.evaluation(1).0)
        .expect("writing should succeed");
    expect![[r#"
        Measurement: 0x72fae05582314244
        Noise: 0x5e4ce32efbcbdb5b
        Classical: 0x003e953485dd14ee
        shot(1): 0xc357f2d22ebb5ca0
        evaluation(1): 0xc39f6466afce1570
    "#]]
    .assert_eq(&actual);
}
