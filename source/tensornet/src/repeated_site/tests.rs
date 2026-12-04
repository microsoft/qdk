// Copyright (c) Microsoft Corporation.
// Licensed under the MIT License.

//! The promise of [`first_repeated_site`]: the first site named a second
//! time, on lists short enough to compare pairwise and on longer ones.

use super::{LONGEST_LIST_COMPARED_PAIRWISE, first_repeated_site};

/// `0..length`, the sites of a list with no repeat, followed by `tail`.
fn distinct_then(length: usize, tail: &[usize]) -> Vec<usize> {
    (0..length).chain(tail.iter().copied()).collect()
}

/// Each row's answer is the site whose second naming comes first, which is
/// not the site named earliest: in `[3, 1, 2, 1, 3]`, 1 is named a second
/// time before 3 is. The rows run on both sides of
/// [`LONGEST_LIST_COMPARED_PAIRWISE`]: the short ones by comparing pairs,
/// the long ones through a set.
#[test]
fn the_first_site_named_a_second_time_is_found() {
    let longest_pairwise = LONGEST_LIST_COMPARED_PAIRWISE;
    let rows = [
        ("empty", vec![], None),
        ("distinct, short", vec![4, 0, 2], None),
        ("repeats, short", vec![3, 1, 2, 1, 3], Some(1)),
        (
            "repeats, the longest compared pairwise",
            distinct_then(longest_pairwise - 2, &[7, 2]),
            Some(7),
        ),
        (
            "distinct, long",
            distinct_then(longest_pairwise + 4, &[]),
            None,
        ),
        (
            "repeats, one past the longest compared pairwise",
            distinct_then(longest_pairwise - 1, &[7, 2]),
            Some(7),
        ),
        (
            "repeats, long",
            distinct_then(2 * longest_pairwise, &[9, 0, 9]),
            Some(9),
        ),
    ];
    for (scenario, sites, expected) in rows {
        assert_eq!(
            first_repeated_site(sites.iter().copied()),
            expected,
            "{scenario}: {sites:?}"
        );
    }
}
