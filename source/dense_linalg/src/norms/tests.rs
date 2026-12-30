// Copyright (c) Microsoft Corporation.
// Licensed under the MIT License.

//! The tests of the norms.

use crate::norms::phase_of;
use crate::test_utils::c;
use crate::{norm, norm_divided_by, squared_norm};
use num_complex::Complex64;

/// `[1, h, h, h, h]` with `|h|² = 2⁻⁵³`, half of 1's ulp: summed from the
/// first, each rounds away against the 1 (a tie, to even), giving 1; from
/// the last, the four make `2⁻⁵¹`, which 1 keeps.
fn one_then_four_halves_of_an_ulp() -> Vec<Complex64> {
    let h = 2_f64.powi(-27);
    let mut x = vec![c(h, h); 5];
    x[0] = c(1.0, 0.0);
    x
}

/// The squared norm sums the squared moduli from the first element to the
/// last, and the norm is its square root, bit for bit. The rows: no
/// elements (`+0.0`, not `-0.0`); `[3, 4i]`; and
/// [`one_then_four_halves_of_an_ulp`], 1 in that order only.
#[test]
fn the_norm_sums_the_squared_moduli_from_the_first_element_to_the_last() {
    let rows: [(&str, Vec<Complex64>, f64); 3] = [
        ("no elements", Vec::new(), 0.0),
        ("[3, 4i]", vec![c(3.0, 0.0), c(0.0, 4.0)], 25.0),
        ("[1, h, h, h, h]", one_then_four_halves_of_an_ulp(), 1.0),
    ];
    for (scenario, x, expected) in rows {
        let (squared, root) = (squared_norm(&x), norm(&x));
        assert_eq!(
            squared.to_bits(),
            expected.to_bits(),
            "{scenario}: {squared}"
        );
        assert_eq!(
            root.to_bits(),
            expected.sqrt().to_bits(),
            "{scenario}: {root}"
        );
    }
}

/// The norm divided by a divisor about the largest modulus is exact, bit
/// for bit, where the elements' own squares would overflow or vanish. The
/// rows: no elements over 1 (`+0.0`); `[3, 4i]` over 2; `[3, 4i]·2¹⁰⁰⁰`
/// over `2¹⁰⁰⁰` (squares overflow); `[3, 4i]·2⁻¹⁰⁶⁰` over `2⁻¹⁰⁶⁰`
/// (squares vanish); [`one_then_four_halves_of_an_ulp`] over 1, summed
/// from the first.
#[test]
fn the_norm_divided_by_stays_in_range_at_any_scale() {
    let three_four = |scale: f64| vec![c(3.0 * scale, 0.0), c(0.0, 4.0 * scale)];
    // `powi(-1060)` would round its `2¹⁰⁶⁰` to infinity on the way.
    let (large, small) = (2_f64.powi(1000), 2_f64.powi(-530) * 2_f64.powi(-530));
    let rows: [(&str, Vec<Complex64>, f64, f64); 5] = [
        ("no elements", Vec::new(), 1.0, 0.0),
        ("[3, 4i] / 2", three_four(1.0), 2.0, 2.5),
        ("squares that overflow", three_four(large), large, 5.0),
        ("squares that vanish", three_four(small), small, 5.0),
        (
            "[1, h, h, h, h]",
            one_then_four_halves_of_an_ulp(),
            1.0,
            1.0,
        ),
    ];
    for (scenario, x, divisor, expected) in rows {
        let divided = norm_divided_by(&x, divisor);
        assert_eq!(
            divided.to_bits(),
            expected.to_bits(),
            "{scenario}: {divided}"
        );
    }
}

/// The phase `z / |z|` has modulus 1 at any scale, and is 1 for zero (the
/// phase the reflectors and rotations take for it), within `4ε`. The
/// rows: zero; `3 + 4i`; subnormal `t + it` and `3t + it`; and
/// `(1 + i)·2¹⁰²³`.
#[test]
fn the_phase_has_modulus_one_at_any_scale() {
    let t = f64::from_bits(1);
    let top = 2_f64.powi(1023);
    let half_root = 0.5_f64.sqrt();
    let tenth_root = 0.1_f64.sqrt();
    let rows: [(&str, Complex64, Complex64); 5] = [
        ("zero", c(0.0, 0.0), c(1.0, 0.0)),
        ("3 + 4i", c(3.0, 4.0), c(0.6, 0.8)),
        ("t + it", c(t, t), c(half_root, half_root)),
        ("3t + it", c(3.0 * t, t), c(3.0 * tenth_root, tenth_root)),
        ("(1 + i)·2¹⁰²³", c(top, top), c(half_root, half_root)),
    ];
    for (scenario, z, expected) in rows {
        let phase = phase_of(z);
        assert!(
            (phase - expected).norm() <= 4.0 * f64::EPSILON,
            "{scenario}: {phase}, expected {expected}"
        );
    }
}
