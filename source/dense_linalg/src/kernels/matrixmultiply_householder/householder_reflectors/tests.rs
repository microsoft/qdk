// Copyright (c) Microsoft Corporation.
// Licensed under the MIT License.

//! The tests of `ColumnNorms` and `turn_into_reflector`
//! (`kernels::matrixmultiply_householder::householder_reflectors`), on
//! hand-made norms and columns: after step `k`, a later column's squared
//! norm loses its entry in row `k`, and is measured again from the rows
//! below once that leaves it at `√ε` of the norm last measured; a swap of
//! columns carries both norms; a reflector maps its column to
//! `(β, 0, …, 0)` where squares it is made from underflow or overflow.

use super::{ColumnNorms, Reflector, turn_into_reflector};
use crate::norm_divided_by;
use crate::scaling::largest_part;
use crate::test_utils::c;
use num_complex::Complex64;

/// Column 1 of a 2 × 2 matrix, with its squared norm `squared` and the one
/// last measured, `last_measured`, after step 0 has reflected it to
/// `[entry, 0.5]ᵀ`. The rows below row 0 hold `0.5`, of squared norm
/// `0.25`, which a measure gives. `√ε` is `2⁻²⁶`. Each case: the norms
/// before, the entry, and the norms after:
///
/// - `1`, less `0.5²`, is `0.75`, far above `2⁻²⁶`: kept;
/// - `0.25 + 2⁻²⁵`, less `0.5²`, is `2⁻²⁵`, twice `√ε` of 1: kept;
/// - `0.25 + 2⁻²⁶`, less `0.5²`, is `2⁻²⁶`, `√ε` of 1: measured again,
///   `0.25`, which becomes the norm last measured;
/// - `0.25 + 2⁻²⁵` again, against a norm last measured of 4, of which
///   `2⁻²⁵` is half `√ε`: measured again.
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

/// Columns 0 and 1 swapped, as a pivot is swapped into place: each keeps
/// its norm last measured with its squared norm, so that the next downdate
/// of each is tested against its own.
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

/// A reflector maps its column `x` to `(β, 0, …, 0)`, to rounding of
/// `‖x‖`, where a square in `‖x‖²` or in `|v₀|²` would underflow or
/// overflow. Each row states the reflector it must get. A row whose
/// `x[1..]` is not zero, its squared norm as computed after any scaling
/// not 0 either, reflects (`τ ≠ 0`), and `β = −e^{iθ}·‖x‖`, `θ` the phase
/// of `x[0]` (0 when `x[0] = 0`). A row whose `x[1..]` is zero gives
/// `H = I` (`τ = 0`) and `β = x[0]`, exactly: those rows are scaled up or
/// not at all, and a power of two that leaves every part normal is
/// exact. `H·x` is the reflector applied to a copy of `x`,
/// as a QR step applies it. Rounding of a subnormal is absolute, so each
/// check also allows a few units of the smallest subnormal. Each column:
///
/// - `[2⁻⁵⁴⁰, 2⁻⁵⁴⁰]`: `‖x‖²` underflows to 0;
/// - `[(0.3 + 0.4i)·z, (0.8 − 0.6i)·z]`, `z = 2⁻⁵³⁷`: `‖x‖²` is subnormal,
///   with few bits;
/// - `[2⁻⁴⁹⁵, 2⁻⁵³⁸]`: `‖x‖² = 2⁻⁹⁹⁰` is normal, but the entry below the
///   first, `2⁻⁴³` (1.1e-13) of `‖x‖`, squares to 0;
/// - `[0, 2⁻⁶⁰⁰]`: `x[0]` is zero, so the scaling must read the tail;
/// - `[2⁻⁵⁰⁰, 2⁻¹⁰²⁰]` and `[2⁻¹⁰²⁰, 2⁻⁵⁰⁰]`: entries more than `2⁵¹²`
///   apart, so a scaling read from the smaller one alone overflows the
///   larger's square; the first's tail, `2⁻⁵²⁰` of `‖x‖`, is far below
///   rounding, yet not zero, so it still reflects;
/// - `[2⁶⁰⁰, −2⁶⁰⁰·i]`: `‖x‖²` overflows, a column the QR never meets,
///   since it scales such a matrix first;
/// - `[0.7·2⁵¹², 0.8·2⁵¹²]`: `‖x‖²` overflows, though neither square
///   does;
/// - `[2⁵¹¹, 2⁵¹¹]`: `‖x‖² = 2¹⁰²³` is summed as it is, but
///   `|v₀|² = (|x[0]| + ‖x‖)²` overflows;
/// - `[2⁻¹⁰⁶⁰, 2⁻¹⁰⁶⁰]`: `x` is subnormal, as what the QR leaves of a
///   column can be, and `β` is rounded to a subnormal;
/// - `[2⁻⁶⁰⁰, 0]`: no reflection is needed, and `‖x‖²` underflows;
/// - `[0, 0]`: a zero column, as the QR leaves of a rank-deficient matrix.
#[test]
fn a_reflector_maps_its_column_to_beta_e0_where_its_squares_are_out_of_range() {
    use Expected::{Identity, Reflection};
    let p = |exponent| 2_f64.powi(exponent);
    let z = p(-537);
    // `powi` overflows `2¹⁰⁶⁰` on its way to `2⁻¹⁰⁶⁰`.
    let subnormal = p(-1000) * p(-60);
    let columns = [
        ([c(p(-540), 0.0), c(p(-540), 0.0)], Reflection),
        ([c(0.3, 0.4) * z, c(0.8, -0.6) * z], Reflection),
        ([c(p(-495), 0.0), c(p(-538), 0.0)], Reflection),
        ([c(0.0, 0.0), c(p(-600), 0.0)], Reflection),
        ([c(p(-500), 0.0), c(p(-1020), 0.0)], Reflection),
        ([c(p(-1020), 0.0), c(p(-500), 0.0)], Reflection),
        ([c(p(600), 0.0), c(0.0, -p(600))], Reflection),
        ([c(0.7 * p(512), 0.0), c(0.8 * p(512), 0.0)], Reflection),
        ([c(p(511), 0.0), c(p(511), 0.0)], Reflection),
        ([c(subnormal, 0.0), c(subnormal, 0.0)], Reflection),
        ([c(p(-600), 0.0), c(0.0, 0.0)], Identity),
        ([c(0.0, 0.0), c(0.0, 0.0)], Identity),
    ];
    for (x, expected) in columns {
        let mut stored = x;
        let scale = turn_into_reflector(&mut stored);
        let beta = stored[0];
        if expected == Identity {
            assert_eq!(scale, 0.0, "{x:?}: x[1..] is zero, but τ is {scale}");
            assert_eq!(beta, x[0], "{x:?}: H = I, but β is not x[0]");
            continue;
        }
        assert_ne!(scale, 0.0, "{x:?}: x[1..] is not zero, but τ is 0");
        let (error, beta_error, allowed) = reflection_errors(x, &stored, scale);
        assert!(error <= allowed, "{x:?}: H·x is {error:e} from β·e₀");
        assert!(
            beta_error <= allowed,
            "{x:?}: β is {beta_error:e} from −e^{{iθ}}·‖x‖"
        );
    }
}

/// The reflector a column of the table above must get.
#[derive(Clone, Copy, PartialEq)]
enum Expected {
    /// `τ ≠ 0`: `x[1..]`'s squared norm, as computed, is not 0.
    Reflection,
    /// `τ = 0`, `H = I`: `x[1..]` is zero.
    Identity,
}

/// For the reflector `stored`, `scale` made from `x`: how far `H·x` is
/// from `β·e₀` and `β` from `−e^{iθ}·‖x‖`, relative to `‖x‖`, and the
/// error allowed, `1e-13` plus a few units of the smallest subnormal.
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
