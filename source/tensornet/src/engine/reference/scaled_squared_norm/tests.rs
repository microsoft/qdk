// Copyright (c) Microsoft Corporation.
// Licensed under the MIT License.

//! The squared norm's own rules, beyond what the reference's projection and
//! conditional tests show: a ratio is the part's share of its whole, at
//! most 1, and the scale is a power of two.

use super::{ScaledSquaredNorm, power_of_two_at_most};
use num_complex::Complex64;

/// The squared norm of `amplitudes`, real, from their plain sum of squares.
fn squared_norm(amplitudes: &[f64]) -> ScaledSquaredNorm {
    let amplitudes = amplitudes.iter().map(|&a| Complex64::new(a, 0.0));
    ScaledSquaredNorm::new(amplitudes.clone().map(|a| a.norm_sqr()).sum(), amplitudes)
}

/// A ratio is the part's squared norm over its whole's, as a probability:
/// 0 for a part of amplitudes all 0, over a plain whole or a scaled one; 1
/// where rounding puts it past 1, which it can by up to about 2n units in
/// the last place for n amplitudes (1 + 2⁻⁵² over 1 stands for any); and
/// the share to rounding for a part of many amplitudes, scaled, over a
/// whole just above 2⁻¹⁰²⁰. That part, eight of 1.9·2⁻⁵¹⁴, scales to
/// 8·1.9² ≈ 28.9, and its whole adds 2⁻⁵¹⁰, so the share is
/// 8·1.9² / (8·1.9² + 2⁸). Scaled alike, the two give it; a plain whole
/// there would put the quotient of the sums past `f64::MAX`.
#[test]
fn a_ratio_is_the_parts_share_of_the_whole_at_most_one() {
    let past_one = ScaledSquaredNorm {
        scaled: 1.0 + f64::EPSILON,
        scale: None,
    };
    let one = ScaledSquaredNorm {
        scaled: 1.0,
        scale: None,
    };
    let (a, w) = (1.9 * 2f64.powi(-514), 2f64.powi(-510));
    let many = [a; 8];
    let share = 8.0 * 1.9f64.powi(2) / (8.0 * 1.9f64.powi(2) + 256.0);
    let rows = [
        (
            "0 over 1",
            squared_norm(&[0.0, 0.0]),
            squared_norm(&[1.0]),
            0.0,
        ),
        (
            "0 over 2⁻¹²⁰⁰",
            squared_norm(&[0.0]),
            squared_norm(&[2f64.powi(-600)]),
            0.0,
        ),
        ("past 1", past_one, one, 1.0),
        (
            "many small over 2⁻¹⁰²⁰",
            squared_norm(&many),
            squared_norm(&[&many[..], &[w]].concat()),
            share,
        ),
    ];
    for (scene, part, whole, expected) in rows {
        let ratio = part.ratio(whole);
        assert!(
            ratio <= 1.0 && (ratio - expected).abs() <= 1e-14 * expected,
            "{scene}: {ratio}, not {expected}"
        );
    }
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
