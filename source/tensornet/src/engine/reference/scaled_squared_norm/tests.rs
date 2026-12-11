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

/// A ratio is the probability the reads need: the part's squared norm over
/// its whole's, at most 1. The rows:
/// - an all-zero part over a plain whole: exactly 0;
/// - an all-zero part over a whole whose plain sum underflows to 0
///   (2⁻⁶⁰⁰ squared): exactly 0, where the plain sums' 0/0 is NaN;
/// - a part that rounding puts past its whole (1 + 2⁻⁵² over 1): 1;
/// - a part and a whole scaled by different powers of two (2⁻⁵¹⁴ and
///   2⁻⁵¹⁰): the scaled sums' quotient times the scales' ratio squared,
///   2⁻⁸, gives the share 8·1.9² / (8·1.9² + 2⁸).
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
            "zero part over a plain whole",
            squared_norm(&[0.0, 0.0]),
            squared_norm(&[1.0]),
            0.0,
        ),
        (
            "zero part over an underflowed whole",
            squared_norm(&[0.0]),
            squared_norm(&[2f64.powi(-600)]),
            0.0,
        ),
        ("part rounded past its whole", past_one, one, 1.0),
        (
            "part and whole at different scales",
            squared_norm(&many),
            squared_norm(&[&many[..], &[w]].concat()),
            share,
        ),
    ];
    for (scenario, part, whole, expected) in rows {
        let ratio = part.ratio(whole);
        assert!(
            ratio <= 1.0 && (ratio - expected).abs() <= 1e-14 * expected,
            "{scenario}: {ratio}, not {expected}"
        );
    }
}

/// The scale is 2^k with 2^k ≤ x < 2^(k+1). Rows: a value above a power
/// of two, that power itself, one just below the next power,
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
    for (scenario, x, power) in rows {
        assert_eq!(power_of_two_at_most(x), power, "{scenario}");
    }
}
