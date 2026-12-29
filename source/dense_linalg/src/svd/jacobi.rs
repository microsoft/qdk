// Copyright (c) Microsoft Corporation.
// Licensed under the MIT License.

//! [`svd_by_rotations`]: the SVD of the reduced matrix `W` (step 5 of the
//! checked SVD), by one-sided Jacobi rotations. Rotations are used for
//! their accuracy: when `W`'s columns scaled to unit norm are well
//! conditioned, they find the small singular values about as accurately,
//! relative to their size, as the large ones (Demmel and Veselić).
//!
//! The current implementation multiplies `W` on the right by rotations
//! `J`, each the identity but for a 2 × 2 unitary on one pair of columns
//! `p < q`, chosen to make that pair orthogonal ([`mod@rotation`]). A later
//! rotation may spoil a pair made orthogonal before, so sweeps over every
//! pair repeat until none rotates, at most [`MAX_SWEEPS`]. The rotations,
//! applied to the identity, accumulate in `V`:
//!
//! ```text
//!  W = [w₀ w₁ w₂ …]  ── sweeps of rotations ──▶  W·V, orthogonal columns
//!  I               ── the same rotations ───▶  V
//! ```
//!
//! Then the column norms of `W·V` are the singular values, its normalized
//! columns the left singular vectors, and `V`'s columns the right ones. A
//! sweep skips the [`SettledPairs`], found orthogonal and unchanged since.
//! The columns are stored as `[re…, im…]` ([`SplitComplexColumns`]), so
//! that their loops vectorize.
//!
//! # Further reading
//!
//! - G. H. Golub and C. F. Van Loan, *Matrix Computations*, 4th ed., 2013:
//!   §8.5, "Jacobi Methods", the 2 × 2 rotation and its stable tangent;
//!   §8.6, Jacobi's SVD.
//! - J. Demmel and K. Veselić, "Jacobi's method is more accurate than QR",
//!   SIAM J. Matrix Anal. Appl. 13(4):1204–1245, 1992.

mod normed_columns;
mod rotation;
mod settled_pairs;
mod split_complex_columns;

use self::normed_columns::NormedColumns;
use self::settled_pairs::SettledPairs;
use self::split_complex_columns::SplitComplexColumns;
use num_complex::Complex64;

/// An SVD `W = U·diag(S)·V†` as column-major arrays, `W` being
/// `rows × cols` and `r` the number of singular values. The fields are
/// named because `U` and `V` share a type, so a swap would compile.
pub(crate) struct ColumnMajorSvd {
    /// `U`, `rows × r`, column `j` that of `singular_values[j]`.
    pub(crate) left_vectors: Vec<Complex64>,
    /// `S`, nonincreasing.
    pub(crate) singular_values: Vec<f64>,
    /// `V`, not its adjoint, `cols × r`, column `j` that of
    /// `singular_values[j]`.
    pub(crate) right_vectors: Vec<Complex64>,
}

/// The sweeps the rotations allow, after which they report a failure. The
/// rotations converge quadratically once the columns are nearly orthogonal
/// (Golub and Van Loan, §8.5), so the cap leaves a wide margin.
pub(crate) const MAX_SWEEPS: usize = 30;

/// The SVD of `w` (`rows × cols`, columns stored as `[re…, im…]`,
/// `rows ≥ cols`), `U` the normalized rotated columns, `S` their norms,
/// nonincreasing, and `V` the accumulated rotations. `None` when the last
/// of `max_sweeps` sweeps still rotates a pair.
///
/// `w` has full rank and squared column norms well inside `f64`'s normal
/// range, as [`Svd::of`](crate::Svd::of)'s scaling and trim leave them:
/// unlike LAPACK's `zgesvj`, the rotations scale nothing themselves.
pub(crate) fn svd_by_rotations(
    rows: usize,
    cols: usize,
    w: Vec<f64>,
    max_sweeps: usize,
) -> Option<ColumnMajorSvd> {
    let mut orthogonalization = Orthogonalization::of(SplitComplexColumns::new(rows, cols, w));
    for _ in 0..max_sweeps {
        let rotated_any = orthogonalization.sweep_over_pairs();
        if !rotated_any {
            return Some(orthogonalization.into_svd());
        }
    }
    None
}

/// The columns being made orthogonal pair by pair, with the rotations
/// applied so far and the pairs found orthogonal.
struct Orthogonalization {
    /// The columns, rotated so far, with their squared norms.
    columns: NormedColumns,
    /// The product of the rotations so far, `V`: the identity at first.
    rotations: SplitComplexColumns,
    /// The pairs found orthogonal since one of their columns last rotated.
    settled: SettledPairs,
}

impl Orthogonalization {
    /// The `columns`, not yet rotated.
    fn of(columns: SplitComplexColumns) -> Self {
        let cols = columns.cols;
        Self {
            columns: NormedColumns::new(columns),
            rotations: SplitComplexColumns::identity(cols),
            settled: SettledPairs::new(cols),
        }
    }

    /// One sweep over every pair `p < q`, row by row. Returns whether it
    /// rotated any pair.
    fn sweep_over_pairs(&mut self) -> bool {
        let mut rotated_any = false;
        let cols = self.columns.count();
        for p in 0..cols {
            for q in p + 1..cols {
                rotated_any |= self.make_pair_orthogonal(p, q);
            }
        }
        rotated_any
    }

    /// Makes columns `p < q` orthogonal by a rotation, unless they are
    /// settled, or orthogonal already, which settles them. Returns whether it
    /// rotated them.
    fn make_pair_orthogonal(&mut self, p: usize, q: usize) -> bool {
        if self.settled.contains(p, q) {
            return false;
        }
        let Some(rotation) = self.columns.rotation_making_orthogonal(p, q) else {
            self.settled.settle(p, q);
            return false;
        };
        self.columns.rotate(p, q, &rotation);
        self.rotations.rotate(p, q, &rotation);
        self.settled.unsettle_pairs_of(p, q);
        true
    }

    /// The SVD the orthogonal columns and their rotations give.
    fn into_svd(self) -> ColumnMajorSvd {
        self.columns.into_svd(&self.rotations)
    }
}

#[cfg(test)]
mod tests;
