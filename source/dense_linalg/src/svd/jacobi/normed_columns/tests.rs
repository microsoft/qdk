// Copyright (c) Microsoft Corporation.
// Licensed under the MIT License.

//! The tests of `NormedColumns`, on hand-made columns.

use super::{NormedColumns, updated_norm_sqr};
use crate::Matrix;
use crate::svd::jacobi::SplitComplexColumns;
use crate::svd::jacobi::tests::split_columns;
use crate::test_utils::c;
use num_complex::Complex64;

/// A pair is rotated only when the cosine of its angle exceeds `√n · ε`.
/// Columns `w_p = a·e₀` and `w_q = b·(e₁ + z·e₀)` of length 4 have the
/// exact product `a·b·z` and norms `a` and `b`, so the pair is rotated
/// when `|z|` exceeds `2ε`. The rows:
///
/// - `3ε`, above, where `n · ε` (`4ε`) would not rotate: that threshold
///   left a degenerate 64 × 64 pair coupled by `30ε`, its values `15ε` off;
/// - `2ε`, at the threshold: orthogonal;
/// - `3ε·i`: the product's modulus counts, not its real part;
/// - `2³⁰` and `2⁻³⁰` norms, either way round or alike: the threshold
///   scales with both;
/// - a NaN column, never rotated, so that the rotations end.
#[test]
fn rotates_a_pair_only_above_the_threshold() {
    let eps = f64::EPSILON;
    let (large, small) = (2_f64.powi(30), 2_f64.powi(-30));
    let cases = [
        (1.0, 1.0, c(3.0 * eps, 0.0), true),
        (1.0, 1.0, c(2.0 * eps, 0.0), false),
        (1.0, 1.0, c(0.0, 3.0 * eps), true),
        (large, small, c(3.0 * eps, 0.0), true),
        (small, large, c(3.0 * eps, 0.0), true),
        (small, small, c(3.0 * eps, 0.0), true),
        (large, large, c(2.0 * eps, 0.0), false),
        (f64::NAN, 1.0, c(3.0 * eps, 0.0), false),
    ];
    for (a, b, z, rotated) in cases {
        let columns = two_columns(a, b, z);
        assert_eq!(
            columns.rotation_making_orthogonal(0, 1).is_some(),
            rotated,
            "a {a}, b {b}, z {z}"
        );
    }
}

/// `[a·e₀, b·(e₁ + z·e₀)]`, of length 4.
fn two_columns(a: f64, b: f64, z: Complex64) -> NormedColumns {
    let m = Matrix::from_fn(4, 2, |i, j| match (i, j) {
        (0, 0) => c(a, 0.0),
        (0, 1) => z * b,
        (1, 1) => c(b, 0.0),
        _ => c(0.0, 0.0),
    });
    NormedColumns::new(SplitComplexColumns::new(4, 2, split_columns(&m)))
}

/// An updated squared norm is kept while it is at least half the one
/// before (4), and measured again (7, to tell it apart) below that or
/// when NaN. The rows: 5 (kept), 2 (exactly half, kept), 1.9 and NaN.
#[test]
fn measures_a_norm_again_once_its_update_has_lost_half_of_it() {
    let measured = 7.0;
    let cases = [
        (5.0, 5.0),
        (2.0, 2.0),
        (1.9, measured),
        (f64::NAN, measured),
    ];
    for (updated, kept) in cases {
        assert_eq!(
            updated_norm_sqr(4.0, updated, || measured),
            kept,
            "update {updated}"
        );
    }
}

/// A rotation that leaves a column small keeps its measured norm, not the
/// update, whose digits cancellation took. `w_p = e₀` and
/// `w_q = e₀ + δ·e₁`, for `δ` of 1e-6 to 1e-8, rotate to squared norms
/// `λ₋ ≈ δ²/2` and `λ₊`, the Gram matrix's eigenvalues
/// (`λ₊ = (2 + δ² + √(4 + δ⁴)) / 2`, `λ₋ = δ² / λ₊`). The update of
/// `w_p`'s keeps only `λ₋`'s digits above `ε` (none at 1e-8); its measured
/// norm is within about `ε/δ` (2e-8). Both are checked to `1e-6`.
#[test]
fn a_rotation_that_leaves_a_column_small_keeps_its_measured_norm() {
    for delta in [1e-6, 1e-7, 1e-8] {
        let m = Matrix::from_fn(2, 2, |i, j| match (i, j) {
            (0, _) => c(1.0, 0.0),
            (1, 1) => c(delta, 0.0),
            _ => c(0.0, 0.0),
        });
        let mut columns = NormedColumns::new(SplitComplexColumns::new(2, 2, split_columns(&m)));
        let rotation = columns
            .rotation_making_orthogonal(0, 1)
            .expect("precondition: nearly parallel columns are coupled");
        columns.rotate(0, 1, &rotation);
        let pair = columns.pair(0, 1);
        let larger = (2.0 + delta * delta + (4.0 + delta.powi(4)).sqrt()) / 2.0;
        let smaller = delta * delta / larger;
        for (kept, expected) in [(pair.p_norm_sqr, smaller), (pair.q_norm_sqr, larger)] {
            assert!(
                (kept - expected).abs() <= 1e-6 * expected,
                "δ {delta}: kept {kept:e}, expected {expected:e}"
            );
        }
    }
}
