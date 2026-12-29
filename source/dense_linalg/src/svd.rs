// Copyright (c) Microsoft Corporation.
// Licensed under the MIT License.

//! [`Svd`]: the checked thin singular value decomposition (SVD) of a dense
//! complex matrix, and its truncation; [`SvdError`], why it failed.
//!
//! General SVDs have answered wrong factors, unreported, on the
//! rank-deficient matrices with repeated singular values that MPS
//! simulations meet (nalgebra 0.35's missed one from H₂ by about 330 times
//! the checks' bound; faer 0.24's failed too). So [`Svd::of`] checks every
//! answer ([`checks`]).
//!
//! The current implementation trims the matrix by a column-pivoted QR and
//! factors what is left by one-sided Jacobi rotations
//! ([`trimmed_thin_svd`]), as Drmač and Veselić do. For an `m × n` matrix
//! `A`:
//!
//! ```text
//!   A ── all zero? ──yes──▶ one value, 0, first unit vectors        step 1
//!   │ no
//!   ▼
//!   B = A, or A† when wide, times 2⁻ᵉ when far from 1             steps 2, 3
//!   │ column-pivoted QR
//!   ▼
//!   B·P = Q·R ── drop R's shortest rows, jointly within rounding:   step 4
//!   │            R_kept
//!   ▼
//!   W = (R_kept·Pᵀ)† = U_W·S·V_W†  (the rotations)                  step 5
//!   │
//!   ▼
//!   B = (Q_kept·V_W)·S·U_W†                                         step 6
//!   │ swap the factors back when wide, S times 2ᵉ
//!   ▼
//!   A = U·S·V†, then checked
//! ```
//!
//! `docs/algorithms.md` says why each step is there.
//!
//! # Further reading
//!
//! - G. H. Golub and C. F. Van Loan, *Matrix Computations*, 4th ed., 2013,
//!   §8.6, "Computing the SVD".
//! - Z. Drmač and K. Veselić, "New fast and accurate Jacobi SVD algorithm.
//!   I", SIAM J. Matrix Anal. Appl. 29(4):1322–1342, 2008: steps 4 and 5.

mod checks;
mod jacobi;

use self::checks::checked;
use self::jacobi::{ColumnMajorSvd, MAX_SWEEPS, svd_by_rotations};
use crate::kernels::{DefaultKernels, Kernels};
use crate::matrix::{Matrix, MatrixRef};
use crate::scaling::PowerOfTwoScaling;
use num_complex::Complex64;

/// A thin singular value decomposition `a = u·diag(s)·v†`, from
/// [`Svd::of`]. Or its first `k` values and their vectors, from
/// [`Svd::truncated`], whose product only approximates `a`.
#[derive(Clone, Debug)]
pub struct Svd {
    /// The left singular vectors, as columns: `rows × r`, orthonormal.
    pub u: Matrix,
    /// The `r` singular values, nonincreasing.
    pub singular_values: Vec<f64>,
    /// The adjoint of the right singular vectors, as rows: `r × cols`,
    /// orthonormal.
    pub v_adjoint: Matrix,
}

impl Svd {
    /// The thin SVD of `a`, checked: `r` values in nonincreasing order,
    /// `1 ≤ r ≤ min(rows, cols)`. It guarantees:
    ///
    /// - **Checked factors.** For an `m × n` matrix `a`, with `ε` the
    ///   machine epsilon (`f64::EPSILON`), the factors pass, as computed:
    ///
    ///   ```text
    ///   ‖A − U·diag(S)·V†‖_F ≤ 50 · max(m, n) · ε · ‖A‖_F
    ///   ‖U†U − I‖_F ≤ 50 · max(m, n) · ε
    ///   ‖V†V − I‖_F ≤ 50 · max(m, n) · ε
    ///   ```
    ///
    ///   The reconstruction is evaluated at a common scale: `A` and `S`
    ///   divided by the largest magnitude of `A`'s real and imaginary
    ///   parts. The zero matrix must come back exactly. 50 is the threshold
    ///   LAPACK's SVD tests use; the ratios are the crate's own. Otherwise
    ///   it fails with an [`SvdError`], so it never answers values that are
    ///   not finite. The bound is for the factors at that scale: values
    ///   multiplied into a factor at their own, subnormal scale can keep
    ///   too few bits for it ([`Svd::truncated`] shows the order that keeps
    ///   it).
    /// - **Only rounding left out.** It leaves out the singular values of
    ///   rounding: those of the rows of the pivoted QR's `R` of smallest
    ///   norm, as many as keep the dropped rows' Frobenius norm within
    ///   `max(m, n) · ε` times the largest row's. Rows that are exactly zero
    ///   are always among them. So a matrix whose `R` has `r` rows each
    ///   above that bound, and the others jointly within it, gets exactly
    ///   `r` values. The zero matrix gets one value, 0.
    /// - **Wide range.** It answers down to subnormal entries while its
    ///   largest singular value is in `f64`'s normal range, short of
    ///   rounding at its top. Beyond it, the checks judge the stored values:
    ///   one rounded to infinity is refused, and one below
    ///   `f64::MIN_POSITIVE` keeps fewer bits the smaller it is, until the
    ///   factors fail the checks.
    ///
    /// # Errors
    ///
    /// - [`SvdError::DidNotConverge`] when the rotations still turn after
    ///   their last sweep.
    /// - [`SvdError::FailedChecks`] when an entry of `a` is not finite
    ///   (refused before any work), or the factors are not finite, do not
    ///   give back `a`, or have singular vectors that are not orthonormal.
    ///
    /// # Panics
    ///
    /// When `a` is empty (no rows or no columns). It has no singular value.
    pub fn of(a: MatrixRef<'_>) -> Result<Self, SvdError> {
        let (rows, cols) = (a.rows(), a.cols());
        assert!(
            rows > 0 && cols > 0,
            "the SVD of an empty {rows} × {cols} matrix"
        );
        if !a.elements().iter().all(|x| x.is_finite()) {
            // No SVD gives it back to rounding, and the scaling (step 3 of
            // the module doc) reads only finite entries.
            return Err(SvdError::FailedChecks { rows, cols });
        }
        checked::<DefaultKernels>(a, trimmed_thin_svd::<DefaultKernels>(a))
    }

    /// The SVD's first `k` values and their vectors, each element as it
    /// was. To rounding, their product is a closest matrix of rank at most
    /// `k` to the decomposed one: it leaves out `√(s_k² + s_{k+1}² + ⋯)` in
    /// the Frobenius norm. The values are kept apart; a caller multiplies
    /// them into a factor itself ([`Matrix::multiply_columns_by`],
    /// [`Matrix::multiply_rows_by`]).
    ///
    /// Multiply them in at the checks' scale, as [`Svd::of`] states it:
    /// divide the values by the largest magnitude of `a`'s real and
    /// imaginary parts (1 for the zero matrix), then multiply.
    /// [`Svd::of`]'s reconstruction bound applies to the untruncated
    /// product at this scale. It does not bound the error from dropping
    /// singular values. Multiplying it by the scale, for a matrix at `a`'s
    /// own scale, is optional and rounds again: at subnormal scale it can
    /// undo the truncation. On `a = t·[[0, 2], [2, −3]]`, `t` the smallest
    /// subnormal, the first value's product times the scale comes back as
    /// `t·[[−1, 2], [2, −3]]`, of rank 2. Values multiplied in directly
    /// keep few bits there: the full SVD's product misses `a` by about 24%.
    ///
    /// ```
    /// use dense_linalg::{Matrix, Svd};
    /// use num_complex::Complex64;
    ///
    /// // `a`'s first `k` values and vectors multiplied out, divided by
    /// // the checks' scale; and that scale.
    /// fn truncation_at_scale(a: &Matrix, k: usize) -> (Matrix, f64) {
    ///     let largest = (a.elements().iter())
    ///         .map(|x| x.re.abs().max(x.im.abs()))
    ///         .fold(0.0, f64::max);
    ///     let scale = if largest > 0.0 { largest } else { 1.0 };
    ///     let svd = Svd::of(a.view()).expect("a checked SVD").truncated(k);
    ///     let values: Vec<f64> =
    ///         svd.singular_values.iter().map(|s| s / scale).collect();
    ///     let mut us = svd.u;
    ///     us.multiply_columns_by(&values);
    ///     (Matrix::product(us.view(), svd.v_adjoint.view()), scale)
    /// }
    ///
    /// // The zero matrix: scale 1, and a zero product.
    /// let zero = Complex64::new(0.0, 0.0);
    /// let zero_matrix = Matrix::new(1, 2, vec![zero; 2]);
    /// let (product, scale) = truncation_at_scale(&zero_matrix, 1);
    /// assert_eq!(scale, 1.0);
    /// assert!(product.elements().iter().all(|x| *x == zero));
    /// ```
    ///
    /// # Panics
    ///
    /// When `k` is 0 or more than the SVD's number of values.
    #[must_use]
    pub fn truncated(self, k: usize) -> Self {
        let r = self.singular_values.len();
        assert!(
            (1..=r).contains(&k),
            "truncating an SVD of {r} singular values to {k}"
        );
        let Svd {
            u,
            mut singular_values,
            v_adjoint,
        } = self;
        singular_values.truncate(k);
        Svd {
            u: first_columns(u, k),
            singular_values,
            v_adjoint: first_rows(&v_adjoint, k),
        }
    }
}

/// Why [`Svd::of`] failed.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum SvdError {
    /// The SVD's one-sided Jacobi rotations still rotated after their last
    /// sweep.
    #[error("the SVD of a {rows} × {cols} matrix did not converge")]
    DidNotConverge {
        /// The matrix's rows.
        rows: usize,
        /// The matrix's columns.
        cols: usize,
    },
    /// The factors were not finite, did not give back the matrix, or had
    /// singular vectors that are not orthonormal. Or the matrix had an
    /// entry that is not finite.
    #[error("the SVD of a {rows} × {cols} matrix failed its accuracy checks")]
    FailedChecks {
        /// The matrix's rows.
        rows: usize,
        /// The matrix's columns.
        cols: usize,
    },
}

/// The thin SVD of `a` (not empty), unchecked: the module doc's steps 1
/// to 6. `None` when the rotations' last sweep ([`MAX_SWEEPS`]) still
/// rotates a pair.
pub(crate) fn trimmed_thin_svd<K: Kernels>(a: MatrixRef<'_>) -> Option<Svd> {
    let (rows, cols) = (a.rows(), a.cols());
    if is_zero_matrix(a) {
        return Some(zero_matrix_svd(rows, cols));
    }
    let wide = rows < cols;
    let scaling = PowerOfTwoScaling::of(a.elements());
    let prepared = tall_and_in_range(a, wide, scaling.as_ref());
    let tall = prepared.as_ref().map_or(a, Matrix::view);
    let ColumnMajorSvd {
        left_vectors,
        mut singular_values,
        right_vectors,
    } = factor::<K>(tall)?;
    if let Some(scaling) = &scaling {
        scale_back(&mut singular_values, scaling);
    }
    let rank = singular_values.len();
    // A is `tall`, or its adjoint when wide, which swaps the factors.
    let (u, v) = if wide {
        (right_vectors, left_vectors)
    } else {
        (left_vectors, right_vectors)
    };
    Some(Svd {
        u: Matrix::new(rows, rank, u),
        singular_values,
        v_adjoint: MatrixRef::new(cols, rank, &v).adjoint(),
    })
}

/// Whether every entry of `a` is zero (step 1 of the module doc).
fn is_zero_matrix(a: MatrixRef<'_>) -> bool {
    let zero = Complex64::new(0.0, 0.0);
    a.elements().iter().all(|x| *x == zero)
}

/// Undoes step 3 of the module doc on the singular values.
fn scale_back(singular_values: &mut [f64], scaling: &PowerOfTwoScaling) {
    for value in singular_values {
        *value = scaling.scaled_back(*value);
    }
}

/// The SVD of the `rows × cols` zero matrix: one value, 0, and the first
/// unit vectors. The trim would keep no row (its tolerance is 0), and the
/// matrix has no largest entry to scale by.
fn zero_matrix_svd(rows: usize, cols: usize) -> Svd {
    let first = |n| {
        Matrix::from_fn(n, 1, |i, _| {
            Complex64::new(f64::from(u8::from(i == 0)), 0.0)
        })
    };
    Svd {
        u: first(rows),
        singular_values: vec![0.0],
        v_adjoint: first(cols).view().adjoint(),
    }
}

/// The matrix [`factor`] reads in place of `a` (steps 2 and 3 of the
/// module doc): its adjoint when `a` is `wide`, times `scaling` when there
/// is one. `None` when `a` needs neither.
fn tall_and_in_range(
    a: MatrixRef<'_>,
    wide: bool,
    scaling: Option<&PowerOfTwoScaling>,
) -> Option<Matrix> {
    (wide || scaling.is_some()).then(|| {
        let tall = if wide {
            a.adjoint()
        } else {
            Matrix::new(a.rows(), a.cols(), a.elements().to_vec())
        };
        match scaling {
            Some(scaling) => scaling.scaled(tall),
            None => tall,
        }
    })
}

/// The SVD of `tall`, the module doc's `B`, by its steps 4 to 6. `None`
/// when the rotations do not converge. `B` is tall for speed alone: a wide
/// `B` gives the same factors at more cost.
fn factor<K: Kernels>(tall: MatrixRef<'_>) -> Option<ColumnMajorSvd> {
    let cols = tall.cols();
    let qr = K::pivoted_qr(tall);
    let kept = rows_kept_by_trim(&qr.r, tall.rows().max(cols));
    let columns_to_rotate = adjoint_of_kept_rows(&qr.r, &qr.forward, &kept);
    // W = U_W·S·V_W†, so R_kept·Pᵀ = V_W·S·U_W† and B = (Q_kept·V_W)·S·U_W†:
    // W's left vectors are B's right ones, and W's right vectors, mapped
    // through the kept columns of Q, are B's left ones.
    let ColumnMajorSvd {
        left_vectors: right_vectors,
        singular_values,
        right_vectors: rotations,
    } = svd_by_rotations(cols, kept.len(), columns_to_rotate, MAX_SWEEPS)?;
    let left_vectors = K::q_kept_times(&qr, &kept, &rotations, singular_values.len());
    Some(ColumnMajorSvd {
        left_vectors,
        singular_values,
        right_vectors,
    })
}

/// The trim (step 4 of the module doc): the rows of `r` it keeps, in
/// increasing order. It drops the rows of smallest norm, as many as keep
/// their Frobenius norm within `larger_side · ε` times the largest row's,
/// `larger_side` the larger dimension of the matrix `r` comes from.
///
/// The rows are chosen by their norms, not as a prefix: the pivoted QR
/// keeps `|R_ii|` nonincreasing only to within about `√ε/2`, and a row's
/// norm may exceed its diagonal entry. For instance, rows of norms 3.1,
/// 0.8, 3e-16 and 1e-16, with `larger_side` 4, give a tolerance of
/// `4 · ε · 3.1 ≈ 2.8e-15`:
///
/// ```text
///   shortest first   row 3    row 2    row 1    row 0
///   norm             1e-16    3e-16    0.8      3.1
///   dropped so far   1e-16    3.2e-16  0.8
///   within 2.8e-15?  yes      yes      no: stop
/// ```
fn rows_kept_by_trim(r: &Matrix, larger_side: usize) -> Vec<usize> {
    let row_norms = row_norms(r);
    let tolerance = trim_tolerance(&row_norms, larger_side);
    let shortest_first = shortest_first(&row_norms);
    let dropped_count = count_within_tolerance(&shortest_first, &row_norms, tolerance);
    let mut kept = shortest_first[dropped_count..].to_vec();
    kept.sort_unstable();
    kept
}

/// The norm of each row of the upper trapezoidal `r`, from its diagonal
/// on.
fn row_norms(r: &Matrix) -> Vec<f64> {
    let (r_rows, cols, r) = (r.rows(), r.cols(), r.elements());
    let at = |i: usize, j: usize| r[i + r_rows * j];
    (0..r_rows)
        .map(|i| (i..cols).map(|j| at(i, j).norm_sqr()).sum::<f64>().sqrt())
        .collect()
}

/// The trim's tolerance on the dropped rows' Frobenius norm.
#[expect(clippy::cast_precision_loss, reason = "a matrix dimension")]
fn trim_tolerance(row_norms: &[f64], larger_side: usize) -> f64 {
    let largest = row_norms.iter().copied().fold(0.0, f64::max);
    larger_side as f64 * f64::EPSILON * largest
}

/// The rows, by increasing norm.
fn shortest_first(row_norms: &[f64]) -> Vec<usize> {
    let mut rows: Vec<usize> = (0..row_norms.len()).collect();
    rows.sort_by(|&i, &j| row_norms[i].total_cmp(&row_norms[j]));
    rows
}

/// How many of the `shortest_first` rows fit, together, within
/// `tolerance`: the trim drops that many.
fn count_within_tolerance(shortest_first: &[usize], row_norms: &[f64], tolerance: f64) -> usize {
    let mut dropped_norm_sqr = 0.0;
    shortest_first
        .iter()
        .take_while(|&&i| {
            dropped_norm_sqr += row_norms[i] * row_norms[i];
            dropped_norm_sqr <= tolerance * tolerance
        })
        .count()
}

/// `W = (R_kept·Pᵀ)†`, `cols × kept.len()`, the matrix the rotations
/// factor (step 5 of the module doc), each column as `[re…, im…]`.
fn adjoint_of_kept_rows(r: &Matrix, forward: &[usize], kept: &[usize]) -> Vec<f64> {
    let (r_rows, cols, r) = (r.rows(), r.cols(), r.elements());
    let at = |i: usize, j: usize| r[i + r_rows * j];
    let mut w = vec![0.0; 2 * cols * kept.len()];
    for (column_at, &i) in kept.iter().enumerate() {
        let column = &mut w[2 * cols * column_at..2 * cols * (column_at + 1)];
        for j in i..cols {
            let x = at(i, j);
            column[forward[j]] = x.re;
            column[cols + forward[j]] = -x.im;
        }
    }
    w
}

/// The first `count` columns of `matrix`, kept in place.
fn first_columns(matrix: Matrix, count: usize) -> Matrix {
    let rows = matrix.rows();
    let mut elements = matrix.into_elements();
    elements.truncate(rows * count);
    Matrix::new(rows, count, elements)
}

/// The first `count` rows of `matrix`, gathered column by column.
fn first_rows(matrix: &Matrix, count: usize) -> Matrix {
    let (rows, cols) = (matrix.rows(), matrix.cols());
    let elements = matrix.elements();
    let kept = (0..cols)
        .flat_map(|j| (0..count).map(move |i| elements[i + rows * j]))
        .collect();
    Matrix::new(count, cols, kept)
}

#[cfg(test)]
mod tests;
