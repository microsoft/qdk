// Copyright (c) Microsoft Corporation.
// Licensed under the MIT License.

//! [`singular_values`]: the singular values of a dense complex matrix, by
//! the one-sided Jacobi method, preconditioned by a triangularization.
//!
//! It exists so that the reference's bonds are Schmidt ranks: the count of
//! a state's singular values at a cut above a threshold. Without it, the
//! bonds would come from a cheaper decomposition such as elimination,
//! whose pivots are not singular values: on an ill-conditioned state of
//! rank 2 they count 3, so the reference would fail an engine that
//! reports the right bond.
//!
//! Its one case: [`ExactReference`](super::ExactReference)'s `shape`, which
//! counts these values at each cut of a state for the bond there.
//!
//! It is written here, not taken from a library, because the reference has
//! no library beneath it, and the one candidate is wrong on what the
//! reference reads: nalgebra's decomposition returns wrong values on
//! rank-deficient matrices (nalgebra issue 1172, open; its fix, PR 1590,
//! unmerged), which are most of what the reference reads. A dense algebra
//! built on this crate would be what the engines the reference judges use,
//! so the reference would judge them by themselves.
//!
//! Once nalgebra releases that fix, its singular values could replace this
//! file and its tests: nalgebra would move from tensornet's
//! dev-dependencies to its dependencies, the reference's rule of no library
//! beneath it would give way for this one call, and the test that checks
//! these ranks against nalgebra's would go, since it would then compare
//! nalgebra with itself. That swap would first need nalgebra's fix
//! checked on this file's regression tests.
//!
//! The rest of the file, the method's steps in order:
//!
//! - [`triangularized_columns`] reduces the matrix to a triangle with the
//!   same singular values, dropping what is at rounding's level, so that
//!   the sweeps rotate fewer, shorter vectors and converge in a few sweeps;
//!   [`TailNorms`] keeps the norms its pivots are chosen by;
//! - [`orthogonalize_each_pair`] is one sweep of [`PairRotation`]s.

use super::{ReferenceError, reserved};
use num_complex::Complex64;

/// The singular values of the matrix whose rows are `rows`, all of one
/// length, in no particular order. In practice each is within about
/// √(mn)·ε‖X‖ of the exact value, m × n being the matrix's shape, ε
/// [`f64::EPSILON`] and ‖X‖ its Frobenius norm. At a cut of an n-site
/// state m·n = 2ⁿ, so on the reference's largest states (20 sites, a
/// norm of 1) that is about 2e-13, far below its tolerance of 1e-10. The
/// triangularizations' worst-case bound, about m·n·ε‖X‖, reaches 1e-10
/// only on states of 19 or 20 sites. Values at rounding's level may be
/// left out: dropping the entries that would give them moves no value by
/// more than √m·ε‖X‖.
///
/// It triangularizes twice, then sweeps. The first triangularization
/// drops X's rows of zeros, leaving m′ ≤ m, and shortens them to k ≤ m′
/// entries; the second, on the transpose of its result, leaves at most a
/// k × k square (k × k₂, k₂ ≤ k), whose columns are close to orthogonal,
/// so the sweeps rotate few short columns, in a few rounds:
///
/// ```text
/// X, m × n  ──▶  L, m′ × k  ──▶  L₂, k × k₂  ──sweeps──▶  orthogonal columns,
///        P·X = [L 0; 0 0]·Q   P₂·Lᵀ = [L₂ 0]·Q₂        their norms the values
/// ```
///
/// P and P₂ are permutations of the rows, made by the pivoting; P moves
/// the rows of zeros last. Lᵀ has no row of zeros: each of L's columns
/// holds its step's pivot.
///
/// A NaN in `rows` gives values that mean nothing, but the computation
/// ends.
///
/// Every vector it makes is reserved fallibly: the matrices of its steps,
/// the rows' and columns' norms, and a reflection's vector, made once for
/// all the steps of a triangularization. It fails with
/// [`ReferenceError::OutOfMemory`] when the allocator cannot give one, so
/// that the reference's `shape` fails as its contract says.
pub(super) fn singular_values(rows: Vec<Vec<Complex64>>) -> Result<Vec<f64>, ReferenceError> {
    let mut columns = triangularized_columns(triangularized_columns(rows)?)?;
    let mut squared_norms = reserved(columns.len())?;
    for _ in 0..MAX_SWEEPS {
        if !orthogonalize_each_pair(&mut columns, &mut squared_norms) {
            break;
        }
    }
    let mut values = reserved(columns.len())?;
    values.extend(columns.iter().map(|column| squared_norm(column).sqrt()));
    Ok(values)
}

/// The most sweeps [`singular_values`] makes. On a triangularized matrix a
/// few sweeps make the columns orthogonal; the cap only ends the sweeps on
/// columns rounding keeps from settling.
const MAX_SWEEPS: usize = 64;

/// The columns of L, where P·X = [L 0; 0 0]·Q up to rounding's level, for
/// the matrix X whose rows are `rows`: P permutes the rows, moving the
/// rows of zeros last, and Q is unitary, so X's singular values are L's.
/// L has m′ rows, one per nonzero row of X, and k columns, k ≤ m′. A pivoted LQ
/// factorization by Householder reflections, a QR factorization of Xᴴ
/// with column pivoting. Given as rows, L's columns are Lᵀ, which has L's
/// singular values, so [`singular_values`] feeds them back in.
///
/// Step j takes the row whose entries from column j on have the largest
/// norm (the pivot), moves it to row j, and [reflects](reflect_tails)
/// columns j onward so that the pivot's entries past column j are zero.
/// It stops when every row left has its entries from column j on at
/// rounding's level, ε times X's Frobenius norm, and drops them:
///
/// ```text
///           columns 0..j  j..                       0..j  j..
/// row j    [ l  l  l    | x  x  x  x ]   reflect   [ l l l | μ  0  0  0 ]
/// row j+1  [ l  l  l    | x  x  x  x ]   ───────▶  [ l l l | y  y  y  y ]
/// ```
///
/// Pivoting by the largest row makes the columns of the result close to
/// orthogonal (Drmač and Veselić's preconditioning of the one-sided
/// Jacobi method), so the sweeps converge in a few rounds.
///
/// Rows of zeros are dropped first: they add no singular value, and each
/// would cost a pass of every reflection. A cut of a state with few
/// nonzero amplitudes, such as a product state, is mostly such rows.
///
/// Fails with [`ReferenceError::OutOfMemory`] when the allocator cannot give
/// the norms, the reflection's vector or L.
fn triangularized_columns(
    mut rows: Vec<Vec<Complex64>>,
) -> Result<Vec<Vec<Complex64>>, ReferenceError> {
    rows.retain(|row| has_a_nonzero_entry(row));
    let mut tails = TailNorms::of(&rows)?;
    let negligible = f64::EPSILON * f64::EPSILON * tails.sum();
    let length = rows.first().map_or(0, Vec::len);
    let steps = rows.len().min(length);
    let mut reflection = reserved(length)?;
    let mut kept = 0;
    while kept < steps {
        let Some((pivot, largest)) = tails.largest(kept) else {
            break;
        };
        if largest <= negligible {
            break;
        }
        rows.swap(kept, pivot);
        tails.swap(kept, pivot);
        reflect_tails(&mut rows, kept, &mut reflection);
        kept += 1;
        tails.drop_column(&rows, kept);
    }
    let mut columns = reserved(kept)?;
    for column in 0..kept {
        let mut entries = reserved(rows.len())?;
        entries.extend(
            rows.iter()
                .map(|row| row.get(column).copied().unwrap_or_default()),
        );
        columns.push(entries);
    }
    Ok(columns)
}

/// The squared norms of the rows' tails, their entries from a column on,
/// for [`triangularized_columns`] to pick each pivot. Computing them anew at
/// each step would read the whole matrix once more per step; instead each
/// step subtracts the entry it leaves behind, as LAPACK's pivoted QR does,
/// and computes a norm anew only when cancellation may have made the
/// subtraction inexact.
struct TailNorms {
    /// The squared norm of each row's tail.
    current: Vec<f64>,
    /// The squared norm of each row's tail when it was last computed in
    /// full, against which `current`'s cancellation is judged.
    computed: Vec<f64>,
}

impl TailNorms {
    /// The rows' squared norms; fails with [`ReferenceError::OutOfMemory`]
    /// when the allocator cannot give them.
    fn of(rows: &[Vec<Complex64>]) -> Result<Self, ReferenceError> {
        let mut current = reserved(rows.len())?;
        current.extend(rows.iter().map(|row| squared_norm(row)));
        let mut computed = reserved(rows.len())?;
        computed.extend_from_slice(&current);
        Ok(Self { current, computed })
    }

    fn sum(&self) -> f64 {
        self.current.iter().sum()
    }

    /// The row at or past `from` with the largest tail, with its squared
    /// norm; `None` when no row is left.
    fn largest(&self, from: usize) -> Option<(usize, f64)> {
        self.current
            .iter()
            .copied()
            .enumerate()
            .skip(from)
            .max_by(|a, b| a.1.total_cmp(&b.1))
    }

    fn swap(&mut self, a: usize, b: usize) {
        self.current.swap(a, b);
        self.computed.swap(a, b);
    }

    /// The tails of rows `from` onward now start at column `from`: each
    /// loses its entry at column `from` − 1. When the squared norm left is
    /// below √ε of the one last computed, the subtraction may have lost
    /// most of its digits, so the squared norm is computed anew. A tail
    /// computed as exactly zero stays zero, so it is not computed again.
    fn drop_column(&mut self, rows: &[Vec<Complex64>], from: usize) {
        let entries = rows.iter().skip(from);
        let norms = self.current.iter_mut().zip(self.computed.iter_mut());
        for (row, (current, computed)) in entries.zip(norms.skip(from)) {
            let left = row.get(from - 1).map_or(0.0, Complex64::norm_sqr);
            *current -= left;
            if *current < f64::EPSILON.sqrt() * *computed {
                *current = squared_norm(row.get(from..).unwrap_or_default());
                *computed = *current;
            }
        }
    }
}

/// Reflects columns `j` onward of rows `j` onward by the Householder
/// reflection that zeroes row j's entries past column j, keeping its norm.
/// A reflection is unitary, so the singular values stay; the rows before
/// j have only zeros from column j on, so the reflection leaves them.
///
/// With x the conjugate of row j's entries from column j on, the
/// reflection is I − 2vvᴴ/(vᴴv) with v = x + e^{iθ}‖x‖e₀, θ the phase of
/// x's first entry ([`phase_factor`]): the sign that adds to that entry, so
/// that no cancellation loses v's direction. v is written into
/// `reflection`, whose capacity holds a row, so that the steps of a
/// triangularization allocate it once.
fn reflect_tails(rows: &mut [Vec<Complex64>], j: usize, reflection: &mut Vec<Complex64>) {
    let Some(pivot) = rows.get(j).and_then(|row| row.get(j..)) else {
        return;
    };
    reflection.clear();
    reflection.extend(pivot.iter().map(Complex64::conj));
    let v = reflection.as_mut_slice();
    let size = squared_norm(v).sqrt();
    if let Some(first) = v.first_mut() {
        *first += phase_factor(*first) * size;
    }
    let scale = 2.0 / squared_norm(v);
    for tail in rows.iter_mut().skip(j).filter_map(|row| row.get_mut(j..)) {
        let along: Complex64 = tail.iter().zip(v.iter()).map(|(a, b)| a * b).sum();
        let factor = along * scale;
        for (a, b) in tail.iter_mut().zip(v.iter()) {
            *a -= factor * b.conj();
        }
    }
}

/// One sweep of [`singular_values`]: rotates each pair of `columns` that
/// [`PairRotation::orthogonalizing`] finds not orthogonal. Returns whether
/// it rotated any pair; when it did not, the columns are orthogonal to
/// working precision. It writes the columns' squared norms into
/// `squared_norms`, whose capacity holds one per column, so that the
/// sweeps allocate it once.
fn orthogonalize_each_pair(columns: &mut [Vec<Complex64>], squared_norms: &mut Vec<f64>) -> bool {
    let length = columns.first().map_or(0, Vec::len);
    squared_norms.clear();
    squared_norms.extend(columns.iter().map(|column| squared_norm(column)));
    let mut rotated = false;
    for j in 1..columns.len() {
        let (earlier, rest) = columns.split_at_mut(j);
        let (earlier_norms, rest_norms) = squared_norms.split_at_mut(j);
        let (Some(y), Some(beta)) = (rest.first_mut(), rest_norms.first_mut()) else {
            break;
        };
        for (x, alpha) in earlier.iter_mut().zip(earlier_norms.iter_mut()) {
            let overlap = inner_product(x, y);
            if let Some(rotation) = PairRotation::orthogonalizing(*alpha, *beta, overlap, length) {
                (*alpha, *beta) = rotation.apply(x, y);
                rotated = true;
            }
        }
    }
    rotated
}

/// A rotation of two columns x and y that makes them orthogonal, keeping
/// the matrix's singular values:
///
/// ```text
/// x ← cos·x − sin·phase·y
/// y ← sin·x + cos·phase·y
/// ```
///
/// `phase` = e^{−iφ}, φ the phase of xᴴy, turns y so that xᴴy is real
/// and positive. Then t = sin / cos solves t² + 2ζt − 1 = 0, with
/// ζ = (‖y‖² − ‖x‖²) / (2|xᴴy|), which makes the new xᴴy zero. The root of
/// smaller magnitude is taken: the smaller angle, the one that converges.
struct PairRotation {
    cos: f64,
    sin: f64,
    /// e^{−iφ}, φ the phase of xᴴy.
    phase: Complex64,
}

impl PairRotation {
    /// The rotation for columns of squared norms `alpha` (x) and `beta`
    /// (y), inner product `overlap` (xᴴy) and `length` entries each, or
    /// `None` when they are orthogonal to working precision: |xᴴy| at most
    /// `length` · ε · ‖x‖‖y‖, the rounding an inner product of that length
    /// may carry. `None` too when a value is NaN, so a NaN ends the sweeps.
    fn orthogonalizing(alpha: f64, beta: f64, overlap: Complex64, length: usize) -> Option<Self> {
        let size = overlap.norm();
        let rounding = f64::from(u32::try_from(length).unwrap_or(u32::MAX)) * f64::EPSILON;
        (size > rounding * alpha.sqrt() * beta.sqrt()).then(|| {
            let zeta = (beta - alpha) / (2.0 * size);
            let tan = zeta.signum() / (zeta.abs() + zeta.hypot(1.0));
            let cos = 1.0 / tan.hypot(1.0);
            Self {
                cos,
                sin: cos * tan,
                phase: phase_factor(overlap.conj()),
            }
        })
    }

    /// Rotates `x` and `y`, and returns their new squared norms, summed in
    /// the same pass rather than read again from the rotated columns.
    fn apply(&self, x: &mut [Complex64], y: &mut [Complex64]) -> (f64, f64) {
        let mut norms = (0.0, 0.0);
        for (a, b) in x.iter_mut().zip(y.iter_mut()) {
            let turned = self.phase * *b;
            (*a, *b) = (
                *a * self.cos - turned * self.sin,
                *a * self.sin + turned * self.cos,
            );
            norms.0 += a.norm_sqr();
            norms.1 += b.norm_sqr();
        }
        norms
    }
}

/// xᴴy, the sum of conj(xᵢ)·yᵢ.
fn inner_product(x: &[Complex64], y: &[Complex64]) -> Complex64 {
    x.iter().zip(y).map(|(a, b)| a.conj() * b).sum()
}

/// ‖x‖², the sum of |xᵢ|².
fn squared_norm(x: &[Complex64]) -> f64 {
    x.iter().map(Complex64::norm_sqr).sum()
}

/// e^{iθ}, θ the argument of `z`: the unit complex number pointing as `z`
/// does, and 1 for zero, whose argument is taken as 0. The reflections and
/// the rotations turn by it, so it must have modulus 1 for them to be
/// unitary and keep the singular values.
///
/// It divides by the larger part's magnitude before the modulus: `z / |z|`
/// is not a unit where |z| rounds far from its value. Where z's parts are
/// subnormal, |z| rounds to few bits (|(1 + i)·2⁻¹⁰⁷⁴| to 2⁻¹⁰⁷⁴, so
/// z / |z| is 1 + i); where they are near [`f64::MAX`], |z| overflows to
/// infinity. Scaled, the larger part is ±1 and the modulus is between 1
/// and √2, exact to rounding.
fn phase_factor(z: Complex64) -> Complex64 {
    let scale = z.re.abs().max(z.im.abs());
    if scale == 0.0 {
        return Complex64::new(1.0, 0.0);
    }
    let scaled = z / scale;
    scaled / scaled.norm()
}

/// Whether `row` has an entry other than zero; a NaN counts as one, so a
/// row holding one is kept and its values still mean nothing.
fn has_a_nonzero_entry(row: &[Complex64]) -> bool {
    row.iter().any(|entry| entry.re != 0.0 || entry.im != 0.0)
}

#[cfg(test)]
mod tests;
