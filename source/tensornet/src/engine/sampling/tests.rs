// Copyright (c) Microsoft Corporation.
// Licensed under the MIT License.

//! The shared sampler, through its public function, on conditional
//! probabilities a test chooses; and the growth of its prefix tree, whose
//! failure no allocation in a test can cause, through the step that takes
//! the reservation's outcome.

use super::{Position, PrefixTree};
use crate::sampling::{SampleOutOfMemory, SplitMix64, sample_by_conditionals};
use std::collections::BTreeSet;

/// The seed whose first uniform is 0, and the seed whose first uniform is
/// 1 − 2⁻⁵³, the largest. The generator's test
/// `a_uniform_reaches_zero_and_its_largest_value` checks both; they sit
/// here, in the module that holds both their users.
pub(super) const SEED_OF_A_ZERO_UNIFORM: u64 = 0x61c8_8646_80b5_83eb;
pub(super) const SEED_OF_THE_LARGEST_UNIFORM: u64 = 0x3162_8af6_7b21_31ab;

/// The error of the tests' conditional probabilities: the sampler's own,
/// or one the probability call returns.
#[derive(Debug, PartialEq)]
enum Error {
    OutOfMemory(SampleOutOfMemory),
    Device,
}

impl From<SampleOutOfMemory> for Error {
    fn from(error: SampleOutOfMemory) -> Self {
        Self::OutOfMemory(error)
    }
}

/// Sites 5 and 3 where site 5 is always One and site 3 always Zero: every
/// shot reads `[true, false]`, in the order the sites are asked for.
#[test]
fn values_are_shot_major_in_the_order_of_the_sites() {
    let values = sample_by_conditionals(&[5, 3], 3, 7, |site, _| {
        Ok::<_, Error>(if site == 5 { 1.0 } else { 0.0 })
    })
    .expect("three shots of two sites fit");
    assert_eq!(values, [true, false, true, false, true, false]);
}

/// With P(One) ½ everywhere, each value is One exactly when the next
/// uniform of the seed's `SplitMix64` stream is below ½, one uniform per
/// value, shot after shot.
#[test]
fn each_value_draws_the_next_uniform_of_the_seed() {
    for seed in [0, 7, u64::MAX] {
        let values = sample_by_conditionals(&[0, 1], 32, seed, |_, _| Ok::<_, Error>(0.5))
            .expect("64 values fit");
        let mut stream = SplitMix64::new(seed);
        let expected: Vec<bool> = (0..64).map(|_| stream.next_uniform() < 0.5).collect();
        assert_eq!(values, expected, "seed {seed}");
    }
}

/// Each probability is asked given the shot's earlier values, in the order
/// of the sites: every prefix of every shot drawn is asked for.
#[test]
fn a_probability_is_asked_given_the_shots_earlier_values() {
    let sites = [2, 0, 1];
    let mut asked = BTreeSet::new();
    let values = sample_by_conditionals(&sites, 50, 11, |site, given: &[(usize, bool)]| {
        asked.insert((site, given.to_vec()));
        Ok::<_, Error>(0.5)
    })
    .expect("150 values fit");
    for shot in values.chunks_exact(sites.len()) {
        for t in 0..sites.len() {
            let given: Vec<_> = sites
                .iter()
                .copied()
                .zip(shot.iter().copied())
                .take(t)
                .collect();
            assert!(
                asked.contains(&(sites[t], given.clone())),
                "P(One) of site {} given {given:?} was not asked",
                sites[t]
            );
        }
    }
}

/// Shots that share a prefix share its probability: 200 shots of two
/// sites ask once for the first site and once per value it drew.
#[test]
fn a_probability_is_asked_once_per_distinct_prefix() {
    let mut asked = Vec::new();
    let values = sample_by_conditionals(&[0, 1], 200, 3, |site, given: &[(usize, bool)]| {
        asked.push((site, given.to_vec()));
        Ok::<_, Error>(0.5)
    })
    .expect("400 values fit");
    let prefixes: BTreeSet<_> = asked.iter().cloned().collect();
    assert_eq!(asked.len(), prefixes.len(), "a prefix was asked twice");
    let first_values: BTreeSet<bool> = values.iter().step_by(2).copied().collect();
    assert_eq!(asked.len(), 1 + first_values.len());
}

/// A value of probability exactly zero is never drawn, even at the
/// extreme uniforms: Zero where P(One) is 0 and the uniform is 0, One
/// where P(One) is 1 and the uniform is the largest. The seeds' uniforms
/// are those extremes, checked first as preconditions: P(One) 2⁻⁵³ draws
/// One from the first, and P(One) 1 − 2⁻⁵³ draws Zero from the second.
#[test]
fn a_value_of_probability_zero_is_never_drawn() {
    let largest = 1.0 - f64::EPSILON / 2.0;
    let draw = |seed, p1| sample_by_conditionals(&[0], 1, seed, |_, _| Ok::<_, Error>(p1));
    assert_eq!(
        draw(SEED_OF_A_ZERO_UNIFORM, 2f64.powi(-53)),
        Ok(vec![true]),
        "precondition: the seed gives the uniform 0"
    );
    assert_eq!(
        draw(SEED_OF_THE_LARGEST_UNIFORM, largest),
        Ok(vec![false]),
        "precondition: the seed gives the uniform 1 − 2⁻⁵³"
    );
    for (seed, p1, expected) in [
        (SEED_OF_A_ZERO_UNIFORM, 0.0, false),
        (SEED_OF_THE_LARGEST_UNIFORM, 1.0, true),
    ] {
        assert_eq!(
            draw(seed, p1),
            Ok(vec![expected]),
            "seed {seed:#x}, P(One) {p1}"
        );
    }
}

/// No sites, or no shots, give no values at once, asking nothing, however
/// many shots.
#[test]
fn no_values_ask_nothing() {
    let mut asked = 0;
    let mut ask = |_, _: &[(usize, bool)]| {
        asked += 1;
        Ok::<_, Error>(0.5)
    };
    assert_eq!(
        sample_by_conditionals(&[], usize::MAX, 1, &mut ask),
        Ok(Vec::new())
    );
    assert_eq!(
        sample_by_conditionals(&[0, 1], 0, 1, &mut ask),
        Ok(Vec::new())
    );
    assert_eq!(asked, 0);
}

/// More values than can be held fail with `SampleOutOfMemory`, not a panic,
/// before any probability is asked, naming the bytes of the values' room
/// in its field and its message: `2^(bits − 1)` shots of two sites, a
/// count that wraps to zero and would otherwise give no values and no
/// error, name `usize::MAX`, more than a `usize` can count; of one site, a
/// count a `usize` holds but no allocation does (more bytes than an
/// `isize`), name that count, one byte per value.
#[test]
fn values_that_cannot_be_held_fail_before_any_probability_is_asked() {
    let shots = usize::MAX / 2 + 1;
    for (sites, bytes) in [(&[0, 1][..], usize::MAX), (&[4], shots)] {
        let result = sample_by_conditionals(sites, shots, 1, |_, _| {
            panic!("no probability is asked of a sample that cannot be held")
        });
        let error = SampleOutOfMemory { bytes };
        assert_eq!(
            result,
            Err::<Vec<bool>, _>(Error::OutOfMemory(error)),
            "{} sites",
            sites.len()
        );
        assert!(error.to_string().contains(&bytes.to_string()), "{error}");
    }
}

/// An error of the probability call is returned as it is, and the draw
/// stops there: a device that fails on its second call is not asked again.
#[test]
fn an_error_of_the_probability_call_stops_the_draw() {
    let mut calls = 0;
    let result = sample_by_conditionals(&[0, 1, 2], 10, 5, |_, _| {
        calls += 1;
        if calls == 2 {
            Err(Error::Device)
        } else {
            Ok(0.5)
        }
    });
    assert_eq!(result, Err(Error::Device));
    assert_eq!(calls, 2);
}

/// A prefix tree given no room for a new prefix's node fails with
/// `SampleOutOfMemory` before it asks the prefix's probability, which the tree
/// could not keep, and keeps no node for the prefix: so the draw fails
/// rather than aborts, and the next shot to reach the prefix asks its
/// probability anew and reads that answer.
#[test]
fn a_prefix_without_room_is_not_asked_nor_kept() {
    let out_of_memory = SampleOutOfMemory { bytes: 96 };
    let mut tree = PrefixTree::default();
    let (start, _) = tree
        .p1_at(Position::Start, || Ok::<_, Error>(0.5))
        .expect("the empty prefix's node fits");
    let after_one = Position::After {
        node: start,
        one: true,
    };
    let refused = tree.add(after_one, Err(out_of_memory), || -> Result<f64, Error> {
        panic!("the probability of a prefix without room was asked")
    });
    assert_eq!(refused, Err(Error::OutOfMemory(out_of_memory)));
    let (_, p1) = tree
        .p1_at(after_one, || Ok::<_, Error>(0.75))
        .expect("the prefix's node fits now");
    assert!(
        p1.total_cmp(&0.75).is_eq(),
        "the prefix kept the probability it had no room for: {p1}"
    );
}
