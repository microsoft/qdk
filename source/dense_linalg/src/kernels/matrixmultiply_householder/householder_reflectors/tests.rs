// Copyright (c) Microsoft Corporation.
// Licensed under the MIT License.

//! The tests of `ColumnNorms` and `turn_into_reflector`
//! (`kernels::matrixmultiply_householder::householder_reflectors`), on
//! hand-made norms and columns: after step `k`, a later column's squared
//! norm loses its entry in row `k`, and is measured again from the rows
//! below once that leaves it at `√ε` of the norm last measured; a swap of
//! columns carries both norms; a reflector maps its column to
//! `(β, 0, …, 0)` where the column's squared norm underflows or overflows.

use super::{ColumnNorms, Reflector, turn_into_reflector};
use crate::norm_divided_by;
use crate::scaling::largest_part;
use crate::test_utils::c;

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

/// A reflector maps its column `x` to `(β, 0, …, 0)`, `|β| = ‖x‖`, to
/// rounding of `‖x‖`, where a square in `‖x‖²` or in `|v₀|²` would
/// underflow or overflow. `H·x` is the reflector applied to a copy of `x`,
/// as a QR step applies it. Each column:
///
/// - `[2⁻⁵⁴⁰, 2⁻⁵⁴⁰]`: `‖x‖²` underflows to 0;
/// - `[(0.3 + 0.4i)·z, (0.8 − 0.6i)·z]`, `z = 2⁻⁵³⁷`: `‖x‖²` is subnormal,
///   with few bits;
/// - `[2⁻⁴⁹⁵, 2⁻⁵³⁸]`: `‖x‖² = 2⁻⁹⁹⁰` is normal, but the entry below the
///   first, `2⁻⁴³` (1.1e-13) of `‖x‖`, squares to 0;
/// - `[0, 2⁻⁶⁰⁰]`: `x[0]` is zero, so the scaling must read the tail;
/// - `[2⁻⁵⁰⁰, 2⁻¹⁰²⁰]` and `[2⁻¹⁰²⁰, 2⁻⁵⁰⁰]`: entries more than `2⁵¹²`
///   apart, so a scaling read from the smaller one alone overflows the
///   larger's square;
/// - `[2⁶⁰⁰, −2⁶⁰⁰·i]`: `‖x‖²` overflows, a column the QR never meets,
///   since it scales such a matrix first;
/// - `[0.7·2⁵¹², 0.8·2⁵¹²]`: `‖x‖²` overflows, though neither square
///   does;
/// - `[2⁵¹¹, 2⁵¹¹]`: `‖x‖² = 2¹⁰²³` is summed as it is, but
///   `|v₀|² = (|x[0]| + ‖x‖)²` overflows;
/// - `[2⁻⁶⁰⁰, 0]`: no reflection is needed, so `β` is `x[0]`.
#[test]
fn a_reflector_maps_its_column_to_beta_e0_where_its_squares_are_out_of_range() {
    let p = |exponent| 2_f64.powi(exponent);
    let z = p(-537);
    let columns = [
        [c(p(-540), 0.0), c(p(-540), 0.0)],
        [c(0.3, 0.4) * z, c(0.8, -0.6) * z],
        [c(p(-495), 0.0), c(p(-538), 0.0)],
        [c(0.0, 0.0), c(p(-600), 0.0)],
        [c(p(-500), 0.0), c(p(-1020), 0.0)],
        [c(p(-1020), 0.0), c(p(-500), 0.0)],
        [c(p(600), 0.0), c(0.0, -p(600))],
        [c(0.7 * p(512), 0.0), c(0.8 * p(512), 0.0)],
        [c(p(511), 0.0), c(p(511), 0.0)],
        [c(p(-600), 0.0), c(0.0, 0.0)],
    ];
    for x in columns {
        let mut stored = x;
        let scale = turn_into_reflector(&mut stored);
        let beta = stored[0];
        let mut reflected = x;
        let reflector = Reflector {
            first_row: 0,
            vector: &stored,
            scale,
        };
        reflector.reflect_columns(&mut reflected, x.len());
        let largest = largest_part(&x);
        let norm = norm_divided_by(&x, largest) * largest;
        let residual = [reflected[0] - beta, reflected[1]];
        let error = norm_divided_by(&residual, norm);
        assert!(error <= 1e-13, "{x:?}: H·x is {error:e} from β·e₀");
        let beta_error = (beta.norm() / norm - 1.0).abs();
        assert!(beta_error <= 1e-13, "{x:?}: |β| is {beta_error:e} from ‖x‖");
    }
}
