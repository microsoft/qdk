// Copyright (c) Microsoft Corporation.
// Licensed under the MIT License.

//! [`checked`]: the checks every SVD answer passes before [`Svd::of`]
//! returns it, whose doc states them. The rotations' answer passes
//! through the kernels' QR and products, so it is checked against the
//! matrix itself. The checks cost three more products, each at most of
//! the matrix's size.
//!
//! [`Svd::of`]: crate::Svd::of

use crate::kernels::Kernels;
use crate::matrix::{Matrix, MatrixRef};
use crate::norms::norm_divided_by;
use crate::scaling::largest_part;
use crate::svd::{Svd, SvdError, is_zero_matrix};

/// The SVD `answer` of `a` when it is one, its factors give back `a`
/// ([`reconstructs`]) and its singular vectors are orthonormal
/// ([`is_orthonormal`]). Else [`SvdError::DidNotConverge`] for `None`, and
/// [`SvdError::FailedChecks`] otherwise.
pub(crate) fn checked<K: Kernels>(a: MatrixRef<'_>, answer: Option<Svd>) -> Result<Svd, SvdError> {
    let (rows, cols) = (a.rows(), a.cols());
    let svd = answer.ok_or(SvdError::DidNotConverge { rows, cols })?;
    if reconstructs::<K>(a, &svd) && is_orthonormal::<K>(a, &svd) {
        Ok(svd)
    } else {
        Err(SvdError::FailedChecks { rows, cols })
    }
}

/// The threshold on the test ratios of an SVD, [`reconstructs`]'s and
/// [`is_orthonormal`]'s: LAPACK's SVD tests (`zdrvbd`) accept ratios below
/// 50. The ratios are ours, not LAPACK's: each divides by `max(m, n)`, in
/// the Frobenius norm. LAPACK's divide by one side, in the 1-norm: the
/// reconstruction's `‖A − U·diag(S)·V†‖₁ / (‖A‖₁ · n · ε)` (`zbdt01`), and
/// each factor's `‖I − U†U‖₁ / (k · ε)`, `k` the length of its vectors
/// (`zunt01`). The two need not agree: an error held in one column can
/// pass ours and fail LAPACK's. The bounds grow with the matrix's size,
/// and the reconstruction's with `A`'s norm, as a backward-stable SVD's
/// errors do.
const TEST_RATIO: f64 = 50.0;

/// Whether `svd`'s factors give back `a`: `‖A − U·diag(S)·V†‖_F` at most
/// [`TEST_RATIO`] `· max(m, n) · ε · ‖A‖_F`, never when a factor is not
/// finite. Both sides are computed on `A` and `S` divided by `A`'s largest
/// real or imaginary part, so that `‖A‖_F²` lies in `[1, 2·m·n]` and
/// neither underflows nor overflows. The zero matrix, as in LAPACK's
/// `zbdt01`, needs a product exactly zero: its squares could underflow.
fn reconstructs<K: Kernels>(a: MatrixRef<'_>, svd: &Svd) -> bool {
    let scale = largest_part_or_one(a);
    let us = u_times_values(svd, scale);
    let product = K::product(us.view(), svd.v_adjoint.view());
    if is_zero_matrix(a) {
        return is_zero_matrix(product.view());
    }
    let error = distance(a, &product, scale);
    let norm = norm_divided_by(a.elements(), scale);
    error <= rounding_bound(a) * norm
}

/// The largest of the real and imaginary parts of `a`'s entries, in
/// magnitude, or 1 for the zero matrix.
fn largest_part_or_one(a: MatrixRef<'_>) -> f64 {
    let largest = largest_part(a.elements());
    if largest > 0.0 { largest } else { 1.0 }
}

/// `U·diag(S / scale)`.
fn u_times_values(svd: &Svd, scale: f64) -> Matrix {
    let (rows, rank) = (svd.u.rows(), svd.singular_values.len());
    let u = svd.u.elements();
    Matrix::from_fn(rows, rank, |i, j| {
        u[i + rows * j] * (svd.singular_values[j] / scale)
    })
}

/// `‖A / scale − product‖_F`.
fn distance(a: MatrixRef<'_>, product: &Matrix, scale: f64) -> f64 {
    a.elements()
        .iter()
        .zip(product.elements())
        .map(|(x, y)| (x / scale - y).norm_sqr())
        .sum::<f64>()
        .sqrt()
}

/// [`TEST_RATIO`] `· max(m, n) · ε` for the `m × n` matrix `a`.
fn rounding_bound(a: MatrixRef<'_>) -> f64 {
    #[expect(clippy::cast_precision_loss, reason = "a matrix dimension")]
    let size = a.rows().max(a.cols()) as f64;
    TEST_RATIO * size * f64::EPSILON
}

/// Whether `svd`'s singular vectors are orthonormal: `‖U†U − I‖_F` and
/// `‖V†V − I‖_F` each at most [`rounding_bound`], never when a vector is
/// not finite.
fn is_orthonormal<K: Kernels>(a: MatrixRef<'_>, svd: &Svd) -> bool {
    let bound = rounding_bound(a);
    let u = svd.u.view();
    let v_adjoint = svd.v_adjoint.view();
    distance_from_identity(&K::product(u.adjoint().view(), u)) <= bound
        && distance_from_identity(&K::product(v_adjoint, v_adjoint.adjoint().view())) <= bound
}

/// `‖G − I‖_F` of the square matrix `g`.
fn distance_from_identity(g: &Matrix) -> f64 {
    let n = g.rows();
    g.elements()
        .iter()
        .enumerate()
        .map(|(at, x)| {
            let one = if at % n == at / n { 1.0 } else { 0.0 };
            (x - one).norm_sqr()
        })
        .sum::<f64>()
        .sqrt()
}

#[cfg(test)]
mod tests;
