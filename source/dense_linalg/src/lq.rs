// Copyright (c) Microsoft Corporation.
// Licensed under the MIT License.

//! [`Lq`]: the thin LQ decomposition of a dense complex matrix, the mirror
//! image of the QR.

use crate::matrix::{Matrix, MatrixRef};
use crate::qr::Qr;

/// A thin LQ decomposition `a = l·q`, `k = min(rows, cols)`: `l` is
/// `rows × k`, lower trapezoidal, `q` is `k × cols` with orthonormal rows.
#[derive(Clone, Debug)]
pub struct Lq {
    /// The lower-trapezoidal factor.
    pub l: Matrix,
    /// The factor with orthonormal rows.
    pub q: Matrix,
}

impl Lq {
    /// Up to rounding, the thin LQ decomposition of `a`: the thin QR of
    /// the adjoint, read back (`a† = Q·R` gives `l = R†` and `q = Q†`).
    ///
    /// Like [`Qr::of`], it cannot fail and checks nothing, and it answers
    /// at the same scales, `l` in place of `r`. Each row comes back to
    /// rounding of its own norm, as each column does in [`Qr::of`], while
    /// that norm is at least `f64::MIN_POSITIVE` times the larger of 1 and
    /// `a`'s largest entry. A matrix without elements has empty factors.
    /// When an entry of `a` is not finite, the factors are unspecified.
    #[must_use]
    pub fn of(a: MatrixRef<'_>) -> Self {
        let Qr { q, r } = Qr::of(a.adjoint().view());
        Self {
            l: r.view().adjoint(),
            q: q.view().adjoint(),
        }
    }
}

#[cfg(test)]
mod tests;
