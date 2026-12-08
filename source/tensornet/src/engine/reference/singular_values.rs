// Copyright (c) Microsoft Corporation.
// Licensed under the MIT License.

//! [`singular_values`]: the singular values of a dense complex matrix, by
//! the one-sided Jacobi method.
//!
//! It exists so that the reference's bonds are Schmidt ranks: the count of
//! a state's singular values at a cut above a threshold. A cheaper
//! decomposition such as elimination gives pivots, not singular values, and
//! would count a wrong rank on ill-conditioned states. Its user is
//! [`ExactReference`](super::ExactReference)'s `shape`.
//!
//! It is our own because the reference has no library beneath it, and
//! nalgebra's decomposition gives wrong values on rank-deficient matrices
//! (nalgebra issue 1172), as the reference's states often are.

use super::{ReferenceError, reserved};
use num_complex::Complex64;

/// The singular values of the matrix whose rows are `rows`, all of one
/// length, in no particular order; values at rounding's level may be left
/// out. A NaN entry gives values that mean nothing, but the call ends.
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

/// The most sweeps [`singular_values`] makes, which ends the sweeps on
/// columns rounding keeps from settling.
const MAX_SWEEPS: usize = 64;

/// The columns of a triangular L with X's singular values, for the
/// matrix X whose rows are `rows`, with what is at rounding's level
/// dropped: a pivoted LQ factorization, which leaves the sweeps few, short,
/// nearly orthogonal columns (Drmač and Veselić's preconditioning).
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
/// by which [`triangularized_columns`] picks each pivot.
struct TailNorms {
    /// The squared norm of each row's tail.
    current: Vec<f64>,
    /// The squared norm of each row's tail when it was last computed in
    /// full, against which `current`'s cancellation is judged.
    computed: Vec<f64>,
}

impl TailNorms {
    /// The rows' squared norms.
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

    /// The tails of rows `from` onward now start at column `from`.
    fn drop_column(&mut self, rows: &[Vec<Complex64>], from: usize) {
        let entries = rows.iter().skip(from);
        let norms = self.current.iter_mut().zip(self.computed.iter_mut());
        for (row, (current, computed)) in entries.zip(norms.skip(from)) {
            let left = row.get(from - 1).map_or(0.0, Complex64::norm_sqr);
            *current -= left;
            // Cancellation may have lost most digits: compute it anew.
            if *current < f64::EPSILON.sqrt() * *computed {
                *current = squared_norm(row.get(from..).unwrap_or_default());
                *computed = *current;
            }
        }
    }
}

/// Reflects columns `j` onward of rows `j` onward by the Householder
/// reflection that zeroes row j's entries past column j. `reflection` is
/// its vector's room, reused across the steps.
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
/// is not orthogonal, and returns whether it rotated any. `squared_norms`
/// is the columns' norms' room, reused across the sweeps.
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
/// the matrix's singular values.
struct PairRotation {
    cos: f64,
    sin: f64,
    /// e^{−iφ}, φ the phase of xᴴy.
    phase: Complex64,
}

impl PairRotation {
    /// The rotation for columns of squared norms `alpha` (x) and `beta`
    /// (y), inner product `overlap` (xᴴy) and `length` entries each, or
    /// `None` when they are orthogonal to working precision or a value is
    /// NaN.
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

    /// Rotates `x` and `y`, and returns their new squared norms.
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

/// The unit complex number pointing as `z` does, and 1 for zero, even
/// where `z`'s parts are subnormal or near [`f64::MAX`]: the reflections
/// and rotations turn by it, so it must have modulus 1 for them to keep
/// the singular values.
fn phase_factor(z: Complex64) -> Complex64 {
    let scale = z.re.abs().max(z.im.abs());
    if scale == 0.0 {
        return Complex64::new(1.0, 0.0);
    }
    let scaled = z / scale;
    scaled / scaled.norm()
}

/// Whether `row` has an entry other than zero; a NaN counts as one.
fn has_a_nonzero_entry(row: &[Complex64]) -> bool {
    row.iter().any(|entry| entry.re != 0.0 || entry.im != 0.0)
}

#[cfg(test)]
mod tests;
