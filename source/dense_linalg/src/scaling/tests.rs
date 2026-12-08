// Copyright (c) Microsoft Corporation.
// Licensed under the MIT License.

//! The tests of `PowerOfTwoScaling` (`scaling`): there is a scaling only
//! for a largest entry that is finite, nonzero and far from 1. The QRs and
//! the SVD's scenarios check what the scaling does to their factors.

use super::PowerOfTwoScaling;
use crate::test_utils::c;

/// There is a scaling only where it is needed and can bring the largest
/// entry near 1: for a largest entry that is finite, nonzero and outside
/// `[2⁻¹⁰⁰, 2¹⁰⁰]`. `Qr::of` and a reflector ask for one on any entries,
/// infinite ones included. For an infinite entry, the power of two would
/// be 0, which turns that entry into NaN and every other entry into 0.
#[test]
fn there_is_a_scaling_only_for_a_finite_nonzero_largest_entry_far_from_one() {
    let (tiny, huge) = (2_f64.powi(-600), 2_f64.powi(600));
    let rows = [
        ("zero", vec![c(0.0, 0.0)], false),
        ("1", vec![c(1.0, 0.0)], false),
        ("2⁻⁶⁰⁰", vec![c(tiny, 0.0)], true),
        ("2⁶⁰⁰", vec![c(0.0, huge)], true),
        (
            "an infinite entry beside 2⁶⁰⁰",
            vec![c(f64::INFINITY, 0.0), c(huge, 0.0)],
            false,
        ),
    ];
    for (scenario, elements, has_a_scaling) in rows {
        assert_eq!(
            PowerOfTwoScaling::of(&elements).is_some(),
            has_a_scaling,
            "{scenario}"
        );
    }
}
