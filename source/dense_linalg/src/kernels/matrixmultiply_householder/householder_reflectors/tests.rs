// Copyright (c) Microsoft Corporation.
// Licensed under the MIT License.

//! The tests of `ColumnNorms` and `turn_into_reflector`, on hand-made
//! norms and columns.

use super::{ColumnNorms, Reflector, turn_into_reflector};
use crate::norm_divided_by;
use crate::scaling::largest_part;
use crate::test_utils::c;
use num_complex::Complex64;

/// A downdated squared norm is measured again once it falls to `√ε`
/// (`2⁻²⁶`) of the one last measured. Column 1 of a 2 × 2 matrix is
/// reflected to `[entry, 0.5]ᵀ`, so the downdate subtracts `0.25` and a
/// measure gives `0.25`. The rows, by the downdated norm: `0.75`, far
/// above (kept); `2⁻²⁵`, twice `√ε` of 1 (kept); `2⁻²⁶`, `√ε` of 1
/// (measured again); `2⁻²⁵` against a last measured 4, half `√ε` of it
/// (measured again).
#[test]
fn measures_a_norm_again_once_its_downdate_falls_to_sqrt_eps_of_the_last_measured() {
    let measured = 0.25;
    let cases = [
        ((1.0, 1.0), (0.75, 1.0)),
        ((0.25 + 2_f64.powi(-25), 1.0), (2_f64.powi(-25), 1.0)),
        ((0.25 + 2_f64.powi(-26), 1.0), (measured, measured)),
        ((0.25 + 2_f64.powi(-25), 4.0), (measured, measured)),
    ];
    for ((squared, last_measured), after) in cases {
        let mut norms = ColumnNorms {
            squared: vec![1.0, squared],
            last_measured: vec![1.0, last_measured],
        };
        let columns = [c(1.0, 0.0), c(0.0, 0.0), c(0.5, 0.0), c(0.5, 0.0)];
        norms.leave_out_row(&columns, 2, 0);
        assert_eq!(
            (norms.squared[1], norms.last_measured[1]),
            after,
            "squared {squared:e}, last measured {last_measured}"
        );
    }
}

/// A swap of columns carries each one's last measured norm with its
/// squared norm.
#[test]
fn a_swap_carries_each_columns_last_measured_norm() {
    let mut norms = ColumnNorms {
        squared: vec![1.0, 2.0],
        last_measured: vec![3.0, 4.0],
    };
    norms.swap(0, 1);
    assert_eq!(norms.squared, [2.0, 1.0]);
    assert_eq!(norms.last_measured, [4.0, 3.0]);
}

/// A reflector maps its column `x` to `(β, 0, …, 0)`, `β = −e^{iθ}·‖x‖`,
/// to rounding of `‖x‖` plus a few units of the smallest subnormal, where
/// a square in `‖x‖²` or `|v₀|²` would underflow or overflow. The
/// columns, each with a nonzero tail:
///
/// - `[2⁻⁵⁴⁰, 2⁻⁵⁴⁰]`: `‖x‖²` underflows to 0;
/// - `[(0.3 + 0.4i)·z, (0.8 − 0.6i)·z]`, `z = 2⁻⁵³⁷`: `‖x‖²` subnormal;
/// - `[2⁻⁴⁹⁵, 2⁻⁵³⁸]`: `‖x‖²` normal, but the tail squares to 0;
/// - `[1, 2⁻⁶⁰⁰]`: summed as it is, the tail squaring to 0;
/// - `[2⁻³⁰⁰, 2⁻⁹⁰⁰]`: scaled, the tail's square still underflows;
/// - `[0, 2⁻⁶⁰⁰]`: the scaling must read the tail;
/// - `[2⁻⁵⁰⁰, 2⁻¹⁰²⁰]`, either way round: entries more than `2⁵¹²` apart;
/// - `[2⁶⁰⁰, −2⁶⁰⁰·i]` and `[0.7·2⁵¹², 0.8·2⁵¹²]`: `‖x‖²` overflows;
/// - `[2⁵¹¹, 2⁵¹¹]`: `‖x‖²` in range, but `|v₀|²` would overflow;
/// - `[2⁻¹⁰⁶⁰, 2⁻¹⁰⁶⁰]`: subnormal `x` and `β`.
#[test]
fn a_reflector_maps_its_column_to_beta_e0_where_its_squares_are_out_of_range() {
    let z = power_of_two(-537);
    let columns = [
        [real(power_of_two(-540)), real(power_of_two(-540))],
        [c(0.3, 0.4) * z, c(0.8, -0.6) * z],
        [real(power_of_two(-495)), real(power_of_two(-538))],
        [real(1.0), real(power_of_two(-600))],
        [real(power_of_two(-300)), real(power_of_two(-900))],
        [real(0.0), real(power_of_two(-600))],
        [real(power_of_two(-500)), real(power_of_two(-1020))],
        [real(power_of_two(-1020)), real(power_of_two(-500))],
        [real(power_of_two(600)), c(0.0, -power_of_two(600))],
        [real(0.7 * power_of_two(512)), real(0.8 * power_of_two(512))],
        [real(power_of_two(511)), real(power_of_two(511))],
        [
            real(subnormal_2_to_minus_1060()),
            real(subnormal_2_to_minus_1060()),
        ],
    ];
    for x in columns {
        let mut stored = x;
        let scale = turn_into_reflector(&mut stored);
        assert_ne!(scale, 0.0, "{x:?}: x[1..] is not zero, but τ is 0");
        let (error, beta_error, allowed) = reflection_errors(x, &stored, scale);
        assert!(error <= allowed, "{x:?}: H·x is {error:e} from β·e₀");
        assert!(
            beta_error <= allowed,
            "{x:?}: β is {beta_error:e} from −e^{{iθ}}·‖x‖"
        );
    }
}

/// A reflector's `β` counts every entry of a long `x` whose squares
/// underflow: `x[0] = 2⁻⁵¹¹` above 16384 entries `2⁻⁵³⁸`, each squaring to
/// 0, together `2⁻⁴⁰` of `‖x‖²`, gives `β = −2⁻⁵¹¹·√(1 + 2⁻⁴⁰)`. `H·x` is
/// not checked: on so long a column it rounds by about its length times
/// `ε`.
#[test]
fn a_reflector_counts_every_entry_of_a_long_column_whose_squares_underflow() {
    let mut x = vec![real(power_of_two(-538)); 16385];
    x[0] = real(power_of_two(-511));
    let norm = power_of_two(-511) * (1.0 + power_of_two(-40)).sqrt();
    let scale = turn_into_reflector(&mut x);
    assert_ne!(scale, 0.0, "x[1..] is not zero, but τ is 0");
    let error = (x[0] + norm).norm() / norm;
    assert!(
        error <= 4.0 * f64::EPSILON,
        "β is {:e} for ‖x‖ = {norm:e}, {error:e} away",
        x[0]
    );
}

/// A reflector reflects every nonzero tail (`τ ≠ 0`), even one whose
/// squares underflow, as LAPACK's `zlarfg` does. The rows: an imaginary
/// tail under a phased `x[0]`; the nonzero entry past the tail's first;
/// before a zero; a subnormal tail.
#[test]
fn a_reflector_reflects_every_nonzero_tail_even_one_whose_squares_underflow() {
    let tiny = power_of_two(-600);
    let columns = [
        vec![c(0.6, 0.8), c(0.0, tiny)],
        vec![real(1.0), real(0.0), real(tiny)],
        vec![real(1.0), real(tiny), real(0.0)],
        vec![real(1.0), real(subnormal_2_to_minus_1040())],
    ];
    for x in columns {
        let mut stored = x.clone();
        let scale = turn_into_reflector(&mut stored);
        assert_ne!(scale, 0.0, "{x:?}: x[1..] is not zero, but τ is 0");
    }
}

/// A column whose tail is or rounds to zero gets `τ = 0` and `β = x[0]`,
/// exactly. The rows: summed as it is (`[1, 0]`); scaled up
/// (`[2⁻⁶⁰⁰, 0]`); scaled down by `2⁻⁶⁰⁰`, which rounds the tail `2⁻¹²⁰⁰`
/// to zero (`[2⁶⁰⁰, 2⁻⁶⁰⁰]`); the zero column.
#[test]
fn a_column_whose_tail_is_or_rounds_to_zero_is_left_as_it_is() {
    let columns = [
        [real(1.0), real(0.0)],
        [real(power_of_two(-600)), real(0.0)],
        [real(power_of_two(600)), real(power_of_two(-600))],
        [real(0.0), real(0.0)],
    ];
    for x in columns {
        let mut stored = x;
        let scale = turn_into_reflector(&mut stored);
        assert_eq!(scale, 0.0, "{x:?}: x[1..] is zero, but τ is {scale}");
        assert_eq!(stored[0], x[0], "{x:?}: H = I, but β is not x[0]");
    }
}

/// `2^exponent`.
fn power_of_two(exponent: i32) -> f64 {
    2_f64.powi(exponent)
}

/// `2⁻¹⁰⁶⁰`: `powi` overflows `2¹⁰⁶⁰` on its way to it.
fn subnormal_2_to_minus_1060() -> f64 {
    power_of_two(-1000) * power_of_two(-60)
}

/// `2⁻¹⁰⁴⁰`, built as [`subnormal_2_to_minus_1060`] is.
fn subnormal_2_to_minus_1040() -> f64 {
    power_of_two(-1000) * power_of_two(-40)
}

/// The complex number `re + 0i`.
fn real(re: f64) -> Complex64 {
    c(re, 0.0)
}

/// How far `H·x` is from `β·e₀` and `β` from `−e^{iθ}·‖x‖`, relative to
/// `‖x‖`, and the error allowed: `1e-13` plus a few units of the smallest
/// subnormal, since rounding of a subnormal is absolute.
fn reflection_errors(x: [Complex64; 2], stored: &[Complex64; 2], scale: f64) -> (f64, f64, f64) {
    let beta = stored[0];
    let mut reflected = x;
    let reflector = Reflector {
        first_row: 0,
        vector: stored,
        scale,
    };
    reflector.reflect_columns(&mut reflected, x.len());
    let largest = largest_part(&x);
    let norm = norm_divided_by(&x, largest) * largest;
    let residual = [reflected[0] - beta, reflected[1]];
    let error = norm_divided_by(&residual, norm);
    let expected = minus_phase_of_first_times(norm, &x);
    let beta_error = norm_divided_by(&[beta - expected], norm);
    let allowed = 1e-13 + 4.0 * f64::from_bits(1) / norm;
    (error, beta_error, allowed)
}

/// `−e^{iθ}·norm`, where `θ` is the phase of `x[0]`, 0 when `x[0]` is 0.
fn minus_phase_of_first_times(norm: f64, x: &[Complex64]) -> Complex64 {
    let largest = largest_part(&x[..1]);
    if largest == 0.0 {
        return c(-norm, 0.0);
    }
    let direction = x[0] / largest;
    -direction / direction.norm() * norm
}
