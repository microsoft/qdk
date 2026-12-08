// Copyright (c) Microsoft Corporation.
// Licensed under the MIT License.

//! The squared norm's own rules, beyond what the reference's projection and
//! conditional tests show: its scale is a power of two, and a ratio past 1
//! answers 1.

use super::{ScaledSquaredNorm, power_of_two_at_most};

/// A ratio of a part over its whole can exceed 1 only by rounding, by up
/// to about 2n units in the last place for n amplitudes, and a probability
/// is at most 1. The smallest excess, 1 + 2⁻⁵² over 1, stands for any.
#[test]
fn a_ratio_past_one_answers_one() {
    let part = ScaledSquaredNorm {
        scaled: 1.0 + f64::EPSILON,
        scale: None,
    };
    let whole = ScaledSquaredNorm {
        scaled: 1.0,
        scale: None,
    };
    assert_eq!(part.ratio(whole), 1.0);
}

/// The scale is 2^k with 2^k ≤ x < 2^(k+1), so that dividing by it adds
/// no rounding and the largest scaled part is in [1, 2). Rows: a value above
/// a power of two, that power itself, one just below the next power,
/// `MIN_POSITIVE`, a subnormal above a power of two, and the smallest
/// subnormal.
#[test]
fn the_scale_is_the_power_of_two_at_most_the_largest_part() {
    let smallest = f64::from_bits(1);
    let rows = [
        ("3", 3.0, 2.0),
        ("2⁻⁶⁰⁰", 2f64.powi(-600), 2f64.powi(-600)),
        ("1 − 2⁻⁵³", 1.0 - f64::EPSILON / 2.0, 0.5),
        ("MIN_POSITIVE", f64::MIN_POSITIVE, f64::MIN_POSITIVE),
        ("3·2⁻¹⁰⁷⁴", 3.0 * smallest, 2.0 * smallest),
        ("2⁻¹⁰⁷⁴", smallest, smallest),
    ];
    for (scene, x, power) in rows {
        assert_eq!(power_of_two_at_most(x), power, "{scene}");
    }
}
