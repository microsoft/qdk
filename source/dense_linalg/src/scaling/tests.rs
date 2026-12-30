// Copyright (c) Microsoft Corporation.
// Licensed under the MIT License.

//! The tests of `PowerOfTwoScaling`.

use super::PowerOfTwoScaling;
use crate::test_utils::c;

/// There is a scaling only for a largest entry that is finite, nonzero and
/// outside `[2⁻¹⁰⁰, 2¹⁰⁰]`. For an infinite one, the power of two would be
/// 0, turning that entry into NaN and every other into 0.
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
