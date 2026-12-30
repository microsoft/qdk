// Copyright (c) Microsoft Corporation.
// Licensed under the MIT License.

//! The tests of `SettledPairs`.

use super::SettledPairs;

/// A rotation of columns 1 and 2 unsettles every pair holding either, the
/// rotated pair included, and no other.
#[test]
fn unsettles_every_pair_of_a_rotated_column_and_no_other() {
    let pairs = [(0, 1), (0, 2), (0, 3), (1, 2), (1, 3), (2, 3)];
    let mut settled = SettledPairs::new(4);
    for (p, q) in pairs {
        settled.settle(p, q);
    }
    settled.unsettle_pairs_of(1, 2);
    for (p, q) in pairs {
        assert_eq!(settled.contains(p, q), (p, q) == (0, 3), "({p}, {q})");
    }
}

/// A pair found orthogonal after its rotation is settled.
#[test]
fn settles_a_pair_found_orthogonal_after_its_rotation() {
    let mut settled = SettledPairs::new(3);
    assert!(!settled.contains(0, 1), "no pair is settled at first");
    settled.unsettle_pairs_of(0, 1);
    settled.settle(0, 1);
    assert!(settled.contains(0, 1));
}
