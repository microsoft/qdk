// Copyright (c) Microsoft Corporation.
// Licensed under the MIT License.

//! [`Kernels`]: the steps that set the crate's speed (the product, the thin
//! QR, the column-pivoted QR and the application of its `Q`), behind one
//! trait, so that replacing their implementation changes none of the SVD's
//! rules, which are computed on top of them.

mod matrixmultiply_householder;

use crate::matrix::{Matrix, MatrixRef};
use crate::qr::Qr;
use num_complex::Complex64;

/// The implementation of [`Kernels`] the public API computes with.
pub(crate) type DefaultKernels = self::matrixmultiply_householder::MatrixmultiplyHouseholder;

/// The steps that set the crate's speed, each on the calling thread.
pub(crate) trait Kernels {
    /// What [`Kernels::q_kept_times`] needs of a column-pivoted QR to apply
    /// its `Q` (for instance, its reflectors).
    type Q;

    /// The product `a·b`, within [`Matrix::product`]'s bound. `a.cols()`
    /// equals `b.rows()`, and the product's element count fits `usize`.
    fn product(a: MatrixRef<'_>, b: MatrixRef<'_>) -> Matrix;

    /// The thin QR decomposition of `a`, each column to rounding of its own
    /// norm ([`Qr::of`] says for which columns), at the scales [`Qr::of`]'s
    /// scaling leaves. `a` has elements.
    fn qr(a: MatrixRef<'_>) -> Qr;

    /// Up to rounding, the thin column-pivoted QR decomposition `a·P = Q·R`
    /// of `a`, at the scales the SVD's scaling leaves
    /// ([`PowerOfTwoScaling`]): entries far below the largest may be
    /// rounded to 0. `a` has elements.
    ///
    /// The SVD's trim reads the rank from `R`, so the pivot of each step is
    /// the remaining column of largest norm: `|R_kk| ≥ ‖R[k.., j]‖` for
    /// every `j > k`, to within about `√ε/2` of the pivot times a factor
    /// growing with the rows (the allowance a norm downdate may need).
    /// Columns whose squared norms underflow, far below rounding at those
    /// scales, may come in any order among themselves.
    ///
    /// [`PowerOfTwoScaling`]: crate::scaling::PowerOfTwoScaling
    fn pivoted_qr(a: MatrixRef<'_>) -> PivotedQr<Self::Q>;

    /// `Q_kept·x`, column-major, with as many rows as `qr`'s `A`. `Q_kept`
    /// is the columns `kept` (increasing) of `qr`'s `Q`. `x` is
    /// `kept.len() × rank`, column-major.
    fn q_kept_times(
        qr: &PivotedQr<Self::Q>,
        kept: &[usize],
        x: &[Complex64],
        rank: usize,
    ) -> Vec<Complex64>;
}

/// A thin column-pivoted QR decomposition `A·P = Q·R` of a `rows × cols`
/// matrix `A`, `R` being `min(rows, cols) × cols`, upper trapezoidal.
pub(crate) struct PivotedQr<Q> {
    /// `R`.
    pub(crate) r: Matrix,
    /// The permutation: column `j` of `R` is column `forward[j]` of `A`.
    pub(crate) forward: Vec<usize>,
    /// What [`Kernels::q_kept_times`] needs of `Q`.
    pub(crate) q: Q,
}

#[cfg(test)]
mod tests;
