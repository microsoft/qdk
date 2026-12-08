// Copyright (c) Microsoft Corporation.
// Licensed under the MIT License.

//! The tests of `ColumnNorms` and `turn_into_reflector`
//! (`kernels::matrixmultiply_householder::householder_reflectors`), on
//! hand-made norms and columns: after step `k`, a later column's squared
//! norm loses its entry in row `k`, and is measured again from the rows
//! below once that leaves it at `√ε` of the norm last measured; a swap of
//! columns carries both norms; a reflector maps its column to
//! `(β, 0, …, 0)` where squares it is made from underflow or overflow,
//! counts in `β` every entry of a long column whose squares underflow,
//! keeps each entry of a tail far below rounding, and leaves a zero tail
//! as it is.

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
/// overflow. Every column here has a nonzero `x[1..]`, so it reflects
/// (`τ ≠ 0`), and `β = −e^{iθ}·‖x‖`, `θ` the phase of `x[0]` (0 when
/// `x[0] = 0`). `H·x` is the reflector applied to a copy of `x`, as a QR
/// step applies it. Rounding of a subnormal is absolute, so each check also
/// allows a few units of the smallest subnormal. Each column:
///
/// - `[2⁻⁵⁴⁰, 2⁻⁵⁴⁰]`: `‖x‖²` underflows to 0;
/// - `[(0.3 + 0.4i)·z, (0.8 − 0.6i)·z]`, `z = 2⁻⁵³⁷`: `‖x‖²` is subnormal,
///   with few bits;
/// - `[2⁻⁴⁹⁵, 2⁻⁵³⁸]`: `‖x‖² = 2⁻⁹⁹⁰` is normal, but the entry below the
///   first, `2⁻⁴³` (1.1e-13) of `‖x‖`, squares to 0;
/// - `[1, 2⁻⁶⁰⁰]`: `‖x‖²` is summed as it is, but `x[1..]`'s square
///   underflows to 0;
/// - `[2⁻³⁰⁰, 2⁻⁹⁰⁰]`: `‖x‖²` underflows, and after scaling, `x[1..]`'s
///   square still does;
/// - `[0, 2⁻⁶⁰⁰]`: `x[0]` is zero, so the scaling must read the tail;
/// - `[2⁻⁵⁰⁰, 2⁻¹⁰²⁰]` and `[2⁻¹⁰²⁰, 2⁻⁵⁰⁰]`: entries more than `2⁵¹²`
///   apart, so a scaling read from the smaller one alone overflows the
///   larger's square; after scaling, the first's tail has the squared
///   norm `2⁻¹⁰⁴⁰`, subnormal but not 0, so it still reflects;
/// - `[2⁶⁰⁰, −2⁶⁰⁰·i]`: `‖x‖²` overflows, a column the QR never meets,
///   since it scales such a matrix first;
/// - `[0.7·2⁵¹², 0.8·2⁵¹²]`: `‖x‖²` overflows, though neither square
///   does;
/// - `[2⁵¹¹, 2⁵¹¹]`: `‖x‖² = 2¹⁰²³` is summed as it is, but
///   `|v₀|² = (|x[0]| + ‖x‖)²` would overflow, so `v` must be made
///   without it;
/// - `[2⁻¹⁰⁶⁰, 2⁻¹⁰⁶⁰]`: `x` is subnormal, as what the QR leaves of a
///   column can be, and `β` is rounded to a subnormal.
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

/// A reflector's `β` counts every entry of a long `x`, even where each
/// entry's square underflows to 0: `β = −‖x‖` to rounding. Here `x[0] = 2⁻⁵¹¹`
/// sits above 16384 entries `2⁻⁵³⁸`, so `‖x‖²`, just above `2⁻¹⁰²²`, is
/// normal, while the entries below the first, each squaring to 0, hold
/// `2⁻⁴⁰` of it together: `‖x‖ = 2⁻⁵¹¹·√(1 + 2⁻⁴⁰)`. A `β` taken from
/// the squares as they are would be `2⁻⁴¹` (2048 ε) short. `H·x` is not
/// checked here: applying `H` to so long a column rounds by about its
/// length times `ε`.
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

/// A reflector keeps an `x[1..]` far below rounding of `‖x‖`, even one
/// whose squares underflow to 0: `H·(β·e₀)` gives back each entry of `x`
/// to rounding of that entry, or to a few units of the smallest subnormal
/// times `‖x‖`, not only to rounding of `‖x‖`. Step `k` of a QR gives
/// back what is left of column `k` as `H·(β·e₀)`, so a dropped tail would
/// lose the column's small entries. Each column:
///
/// - `[1, 2⁻⁶⁰⁰]`: `‖x‖²` is summed as it is, and `x[1..]`'s square
///   underflows to 0;
/// - `[2⁻³⁰⁰, 2⁻⁹⁰⁰]`: `x` is scaled up first, and `x[1..]`'s square
///   still underflows to 0;
/// - `[0.6 + 0.8i, 2⁻⁶⁰⁰·i]`: `x[0]` has a phase, and `x[1..]` has an
///   imaginary part alone;
/// - `[1, 0, 2⁻⁶⁰⁰]`: `x[1..]`'s nonzero entry is past its first;
/// - `[1, 2⁻⁶⁰⁰, 0]`: `x[1..]`'s nonzero entry is before a zero;
/// - `[1, 2⁻¹⁰⁴⁰]`: `x[1..]` is subnormal, and `‖x‖²` is summed as it is;
/// - `[2⁻⁵⁰⁰, 2⁻¹⁰²⁰]`: after scaling, `x[1..]`'s square, `2⁻¹⁰⁴⁰`, is
///   subnormal;
/// - `[2⁵⁰⁰, 3·2⁻⁵⁷⁵]` and `[2¹⁰⁰, 3·2⁻⁹⁷⁵]`: `‖x‖²` is summed as it is,
///   and `v[1]`, `0.75·2⁻¹⁰⁷⁴`, rounds to the smallest subnormal. `H`
///   multiplies that rounding by about `2·‖x‖`, so the entry comes back as
///   `4·2⁻⁵⁷⁵` (or `4·2⁻⁹⁷⁵`), a third too large, yet within a unit of the
///   smallest subnormal times `‖x‖`.
#[test]
fn a_reflector_gives_back_each_entry_of_a_tail_far_below_rounding() {
    let tiny = power_of_two(-600);
    let columns = [
        vec![real(1.0), real(tiny)],
        vec![real(power_of_two(-300)), real(power_of_two(-900))],
        vec![c(0.6, 0.8), c(0.0, tiny)],
        vec![real(1.0), real(0.0), real(tiny)],
        vec![real(1.0), real(tiny), real(0.0)],
        vec![real(1.0), real(subnormal_2_to_minus_1040())],
        vec![real(power_of_two(-500)), real(power_of_two(-1020))],
        vec![real(power_of_two(500)), real(3.0 * power_of_two(-575))],
        vec![real(power_of_two(100)), real(3.0 * power_of_two(-975))],
    ];
    for x in columns {
        let largest = largest_part(&x);
        let norm = norm_divided_by(&x, largest) * largest;
        let mut stored = x.clone();
        let scale = turn_into_reflector(&mut stored);
        let mut beta_e0 = vec![real(0.0); x.len()];
        beta_e0[0] = stored[0];
        let reflector = Reflector {
            first_row: 0,
            vector: &stored,
            scale,
        };
        reflector.reflect_columns(&mut beta_e0, x.len());
        for (i, (back, entry)) in beta_e0.iter().zip(&x).enumerate() {
            let error = (back - entry).norm();
            assert!(
                error <= 1e-13 * entry.norm() + 4.0 * f64::from_bits(1) * norm,
                "{x:?}: entry {i} comes back as {back}, {error:e} away"
            );
        }
    }
}

/// A column whose `x[1..]` is zero gets no reflection: `τ = 0`, so
/// `H = I`, and `β = x[0]`, exactly. A scaling down may round `x[1..]` to
/// zero. These columns are scaled by powers of two that leave `x[0]`
/// normal, which is exact. Each column:
///
/// - `[1, 0]`: `‖x‖²` is summed as it is;
/// - `[2⁻⁶⁰⁰, 0]`: `‖x‖²` underflows, so `x` is scaled up first;
/// - `[2⁶⁰⁰, 2⁻⁶⁰⁰]`: `‖x‖²` overflows, so `x` is scaled down by `2⁻⁶⁰⁰`,
///   which rounds `x[1..]`, `2⁻¹²⁰⁰`, to zero;
/// - `[0, 0]`: a zero column, as the QR leaves of a rank-deficient matrix.
#[test]
fn a_column_whose_tail_is_zero_is_left_as_it_is() {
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

/// `2^exponent`, for the exponents `f64::powi` reaches without
/// overflowing on its way.
fn power_of_two(exponent: i32) -> f64 {
    2_f64.powi(exponent)
}

/// `2⁻¹⁰⁶⁰`, a subnormal: `powi` overflows `2¹⁰⁶⁰` on its way to it.
fn subnormal_2_to_minus_1060() -> f64 {
    power_of_two(-1000) * power_of_two(-60)
}

/// `2⁻¹⁰⁴⁰`, a subnormal, built as [`subnormal_2_to_minus_1060`] is.
fn subnormal_2_to_minus_1040() -> f64 {
    power_of_two(-1000) * power_of_two(-40)
}

/// The complex number `re + 0i`.
fn real(re: f64) -> Complex64 {
    c(re, 0.0)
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
