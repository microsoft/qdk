// Copyright (c) Microsoft Corporation.
// Licensed under the MIT License.

//! The squared norm's own rules, beyond what the reference's projection and
//! conditional tests show: its scale is a power of two, a ratio past 1
//! answers 1, and the root of a ratio below `MIN_POSITIVE` keeps its
//! precision.

use super::{ScaledSquaredNorm, power_of_two_at_most};
use num_complex::Complex64;

/// A ratio of a part over its whole can exceed 1 only by rounding, and a
/// probability is at most 1. Two plain sums one unit in the last place
/// apart, 1 + 2⁻⁵² over 1, stand for that rounding.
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

/// The scale is 2^k with 2^k ≤ x < 2^(k+1), so that dividing by it is
/// exact and the scaled squares keep their precision. Rows: a value above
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

/// The root by which a projection divides its kept amplitudes keeps its
/// precision where the ratio of two plain sums is below
/// [`f64::MIN_POSITIVE`], which only a whole far above 1 gives (no state
/// the reference builds has one). A part t² with t = 2.7223…·10⁻⁸, so
/// t² = 1.5·2⁻¹⁰⁷⁴·10³⁰⁸, over a whole of 10³⁰⁸: neither sum is small,
/// but their ratio, about 1.5·2⁻¹⁰⁷⁴, rounds to a whole multiple of
/// 2⁻¹⁰⁷⁴. The root is t/10¹⁵⁴, the ratio of the roots; the root of the
/// rounded ratio is 25% off.
#[test]
fn the_root_of_a_ratio_below_min_positive_keeps_its_precision() {
    let (large, small) = (1e154, 2.722_312_378_772_630_5e-8);
    let part = ScaledSquaredNorm::new(small * small, [c(small)].into_iter());
    let whole = ScaledSquaredNorm::new(
        large * large + small * small,
        [c(large), c(small)].into_iter(),
    );
    let root = part.root_of_ratio(whole);
    let expected = small / large;
    assert!(
        (root - expected).abs() <= 1e-12 * expected,
        "the root is {root}, not {expected}"
    );
}

/// The real amplitude `re`.
fn c(re: f64) -> Complex64 {
    Complex64::new(re, 0.0)
}
