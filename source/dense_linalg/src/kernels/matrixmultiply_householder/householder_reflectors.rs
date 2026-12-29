// Copyright (c) Microsoft Corporation.
// Licensed under the MIT License.

//! [`HouseholderReflectors`]: the `Q` of a QR decomposition, kept as the
//! product of Householder reflectors, `Q = H₀·H₁·…`, one per reduced
//! column, in the input's own storage, and formed only as far as a caller
//! needs; and the two QRs that make it, the thin QR ([`qr`]) and the
//! column-pivoted QR ([`pivoted_qr`](HouseholderReflectors::pivoted_qr)).
//!
//! Step `k` reduces column `k`. A reflector maps the column's rows `k..` to
//! `(β, 0, …, 0)`, which zeroes the column below the diagonal. The same
//! reflector is applied to every later column, which gives row `k` of `R`.
//! The reflector's vector is stored where the zeros would be. Here, step 1
//! of a 5 × 4 matrix:
//!
//! ```text
//!  r: an entry of R, final   v: a reflector's vector   x: not yet reduced
//!
//!   before step 1          after step 1
//!   r  r  r  r             r  r  r  r
//!   v  x  x  x             v  r  r  r    ← row 1 of R, final
//!   v  x  x  x     ──▶     v  v  x  x
//!   v  x  x  x             v  v  x  x
//!   v  x  x  x             v  v  x  x
//!      ↑                      ↑
//!      column 1               reflector 1's vector, below the diagonal
//! ```
//!
//! A reflector is `H = I − τ·v·v†`, of vector `v` (`v[0] = 1`) and scale
//! `τ`. It maps a column `x` to `(β, 0, …, 0)`, with `|β| = ‖x‖`
//! ([`turn_into_reflector`]). Their product is `Q`. It is never formed
//! beyond the columns asked for:
//! [`thin_q`](HouseholderReflectors::thin_q) and
//! [`kept_times`](HouseholderReflectors::kept_times) apply the reflectors,
//! last first, to the columns they answer.
//!
//! The SVD's trim leaves the rotations a matrix of full rank only when `R`
//! reveals the matrix's rank. So the pivoted QR takes as each step's pivot
//! the remaining column of largest norm (Businger and Golub). Each step `k`
//! of [`pivoted_qr`](HouseholderReflectors::pivoted_qr):
//!
//! 1. picks the pivot, the remaining column of largest norm
//!    ([`ColumnNorms::largest_from`]), and swaps it into place `k`;
//! 2. reduces column `k`, giving row `k` of `R`;
//! 3. updates the later columns' norms for what row `k` took from them
//!    ([`ColumnNorms::leave_out_row`]), so that the next pivot is picked
//!    without measuring every column again.
//!
//! The thin QR takes step 2 alone. Both QRs are unblocked.
//!
//! # Further reading
//!
//! - P. Businger and G. H. Golub, "Linear least squares solutions by
//!   Householder transformations", Numer. Math. 7:269–276, 1965.
//! - G. H. Golub and C. F. Van Loan, *Matrix Computations*, 4th ed., 2013:
//!   §5.1, the reflections; §5.4, QR with column pivoting.

use super::super::PivotedQr;
use crate::matrix::{Matrix, MatrixRef};
use crate::norms::{phase_of, squared_norm};
use crate::qr::Qr;
use crate::scaling::PowerOfTwoScaling;
use num_complex::Complex64;

/// The `Q` of a QR decomposition as its Householder reflectors, stored in
/// place: `R` on and above the diagonal, each reflector's vector `v` below
/// it (`v[0] = 1` implied), and their scales `τ`.
pub(crate) struct HouseholderReflectors {
    rows: usize,
    cols: usize,
    /// The matrix, reduced in place. The columns not yet reduced hold what
    /// the earlier steps' reflectors left of them.
    in_place: Vec<Complex64>,
    /// Each reflector's `τ`, 0 for the identity.
    reflector_scales: Vec<f64>,
}

/// `a = Q·R`, thin, for an `a` with elements.
pub(crate) fn qr(a: MatrixRef<'_>) -> Qr {
    let mut reflectors = HouseholderReflectors::unreduced(a);
    for k in 0..reflectors.steps() {
        reflectors.reduce_column(k);
    }
    Qr {
        q: reflectors.thin_q(),
        r: reflectors.r(),
    }
}

impl HouseholderReflectors {
    /// `a·P = Q·R`, thin, for an `a` with elements. The pivot of each step
    /// is the remaining column of largest norm, the last of those of equal
    /// norm.
    pub(crate) fn pivoted_qr(a: MatrixRef<'_>) -> PivotedQr<Self> {
        let mut reflectors = Self::unreduced(a);
        let mut forward: Vec<usize> = (0..a.cols()).collect();
        let mut norms = ColumnNorms::of(&reflectors.in_place, reflectors.rows);
        for k in 0..reflectors.steps() {
            let pivot = norms.largest_from(k);
            if pivot != k {
                reflectors.swap_columns(k, pivot);
                forward.swap(k, pivot);
                norms.swap(k, pivot);
            }
            reflectors.reduce_column(k);
            norms.leave_out_row(&reflectors.in_place, reflectors.rows, k);
        }
        PivotedQr {
            r: reflectors.r(),
            forward,
            q: reflectors,
        }
    }

    /// `a`, with no column reduced yet.
    fn unreduced(a: MatrixRef<'_>) -> Self {
        let (rows, cols) = (a.rows(), a.cols());
        Self {
            rows,
            cols,
            in_place: a.elements().to_vec(),
            reflector_scales: vec![0.0; rows.min(cols)],
        }
    }

    /// The number of steps, one per reflector: `min(rows, cols)`.
    fn steps(&self) -> usize {
        self.reflector_scales.len()
    }

    /// Swaps the columns `i < j`, neither reduced yet.
    fn swap_columns(&mut self, i: usize, j: usize) {
        let rows = self.rows;
        let (left, right) = self.in_place.split_at_mut(rows * j);
        left[rows * i..rows * (i + 1)].swap_with_slice(&mut right[..rows]);
    }

    /// Step `k`: turns column `k` into reflector `k` and applies it to
    /// every later column. Row `k` of `R` is then final.
    fn reduce_column(&mut self, k: usize) {
        let rows = self.rows;
        self.reflector_scales[k] =
            turn_into_reflector(&mut self.in_place[rows * k + k..rows * (k + 1)]);
        let (reduced, later) = self.in_place.split_at_mut(rows * (k + 1));
        let reflector = Reflector {
            first_row: k,
            vector: &reduced[rows * k + k..],
            scale: self.reflector_scales[k],
        };
        reflector.reflect_columns(later, rows);
    }

    /// Reflector `k`, once its column is reduced.
    fn reflector(&self, k: usize) -> Reflector<'_> {
        let rows = self.rows;
        Reflector {
            first_row: k,
            vector: &self.in_place[rows * k + k..rows * (k + 1)],
            scale: self.reflector_scales[k],
        }
    }

    /// The first `min(rows, cols)` columns of `Q`: the reflectors applied,
    /// last first, to those of the identity, each only from its own column
    /// on, where the earlier columns are still zero.
    fn thin_q(&self) -> Matrix {
        let (rows, steps) = (self.rows, self.steps());
        let mut q = Matrix::from_fn(rows, steps, |i, j| {
            Complex64::new(if i == j { 1.0 } else { 0.0 }, 0.0)
        })
        .into_elements();
        for k in (0..steps).rev() {
            self.reflector(k).reflect_columns(&mut q[rows * k..], rows);
        }
        Matrix::new(rows, steps, q)
    }

    /// `Q_kept·x`: `x` (`kept.len() × rank`) scattered into the rows `kept`
    /// of a `rows × rank` zero matrix, then `Q` applied, skipping the
    /// reflectors after the last kept row, which leave it unchanged.
    pub(crate) fn kept_times(
        &self,
        kept: &[usize],
        x: &[Complex64],
        rank: usize,
    ) -> Vec<Complex64> {
        let mut out = scattered_into_rows(self.rows, kept, x, rank);
        let reflectors_that_change_it = kept.last().map_or(0, |&i| i + 1);
        for k in (0..reflectors_that_change_it).rev() {
            self.reflector(k).reflect_columns(&mut out, self.rows);
        }
        out
    }

    /// `R`, `min(rows, cols) × cols`, upper trapezoidal.
    fn r(&self) -> Matrix {
        let (rows, cols) = (self.rows, self.cols);
        Matrix::from_fn(rows.min(cols), cols, |i, j| {
            if i <= j {
                self.in_place[i + rows * j]
            } else {
                Complex64::new(0.0, 0.0)
            }
        })
    }
}

/// `x` (`kept.len() × rank`, column-major) in the rows `kept` of a
/// `rows × rank` zero matrix.
fn scattered_into_rows(
    rows: usize,
    kept: &[usize],
    x: &[Complex64],
    rank: usize,
) -> Vec<Complex64> {
    let mut out = vec![Complex64::new(0.0, 0.0); rows * rank];
    for j in 0..rank {
        for (at, &i) in kept.iter().enumerate() {
            out[i + rows * j] = x[at + kept.len() * j];
        }
    }
    out
}

/// One reflector `H = I − τ·v·v†`, as stored. It changes the rows
/// `first_row..` of a column.
struct Reflector<'a> {
    first_row: usize,
    /// `v`, as long as the rows it changes, `v[0] = 1` implied: its place
    /// holds `R`'s diagonal entry.
    vector: &'a [Complex64],
    /// `τ`, 0 for the identity.
    scale: f64,
}

impl Reflector<'_> {
    /// Reflects each `rows`-long column of `columns`.
    fn reflect_columns(&self, columns: &mut [Complex64], rows: usize) {
        if self.scale == 0.0 {
            return;
        }
        for column in columns.chunks_exact_mut(rows) {
            self.reflect(&mut column[self.first_row..]);
        }
    }

    /// `a ← H·a = a − τ·v·(v†a)` for one column `a`, as long as `v`.
    fn reflect(&self, a: &mut [Complex64]) {
        let (v, tau) = (self.vector, self.scale);
        let mut re = a[0].re;
        let mut im = a[0].im;
        for (vi, ai) in v[1..].iter().zip(&a[1..]) {
            re += vi.re * ai.re + vi.im * ai.im;
            im += vi.re * ai.im - vi.im * ai.re;
        }
        // `τ·(v†a)`, the multiple of `v` taken from `a`.
        let correction = Complex64::new(tau * re, tau * im);
        a[0] -= correction;
        for (vi, ai) in v[1..].iter().zip(&mut a[1..]) {
            ai.re -= correction.re * vi.re - correction.im * vi.im;
            ai.im -= correction.re * vi.im + correction.im * vi.re;
        }
    }
}

/// The squared norms of the columns not yet pivoted, from row `k` down at
/// step `k`, which pick each step's pivot.
///
/// The current implementation downdates them: after step `k`, it subtracts
/// from each later column's squared norm the squared modulus of its entry
/// in row `k`, now in `R` and eliminated from the rows left. A downdate is
/// a difference, so once it has fallen to `√ε` times the value last
/// measured, cancellation has cost it about half its digits, and the
/// column is measured again. So no column's norm exceeds the pivot's by
/// more than about `√ε/2` of it, times a factor growing with the rows.
/// Callers scale their input first, so that squares underflowing to 0
/// stay far below rounding.
struct ColumnNorms {
    /// The current squared norms, downdated.
    squared: Vec<f64>,
    /// Each column's squared norm when it was last measured from the
    /// column.
    last_measured: Vec<f64>,
}

impl ColumnNorms {
    /// The squared norms of the `rows`-long columns of `columns`.
    fn of(columns: &[Complex64], rows: usize) -> Self {
        let squared: Vec<f64> = columns.chunks_exact(rows).map(squared_norm).collect();
        let last_measured = squared.clone();
        Self {
            squared,
            last_measured,
        }
    }

    /// The column of largest norm from column `k` on, the last of those of
    /// equal norm.
    fn largest_from(&self, k: usize) -> usize {
        (k..self.squared.len())
            .max_by(|&i, &j| self.squared[i].total_cmp(&self.squared[j]))
            .expect("a column remains, since k < cols")
    }

    /// Follows a swap of the columns `i` and `j`.
    fn swap(&mut self, i: usize, j: usize) {
        self.squared.swap(i, j);
        self.last_measured.swap(i, j);
    }

    /// The norms of the columns after `k`, once step `k` has reflected
    /// them, each leaving out its row `k`, now in `R`.
    fn leave_out_row(&mut self, columns: &[Complex64], rows: usize, k: usize) {
        let measure_again_below = f64::EPSILON.sqrt();
        for j in k + 1..self.squared.len() {
            if self.squared[j] == 0.0 {
                continue;
            }
            self.squared[j] -= columns[k + rows * j].norm_sqr();
            if self.squared[j] <= measure_again_below * self.last_measured[j] {
                self.squared[j] = squared_norm(&columns[rows * j + k + 1..rows * (j + 1)]);
                self.last_measured[j] = self.squared[j];
            }
        }
    }
}

/// Makes `x` the reflector `H` that maps it to `β·e₀`, up to rounding of
/// `‖x‖`: on return, `x[0] = β` and `x[1..]` holds `v[1..]`. Returns `τ`,
/// 0 exactly when `x[1..]` is zero, or rounds to zero under the
/// scale-down below, as in LAPACK's `zlarfg` (then `H = I` and
/// `β = x[0]`); an `x[1..]` whose squares underflow is still reflected.
/// When `τ ≠ 0`, `β = −e^{iθ}·‖x‖`, `θ` the phase of `x[0]` (0 for 0): that
/// sign adds `x[0]` and `‖x‖` in `v[0] = x[0] − β` rather than cancel. `x`
/// may be subnormal or zero.
///
/// The current implementation sums `‖x‖²` as it is when that is in range;
/// otherwise it first scales `x` by a power of two that brings its largest
/// entry near 1 ([`PowerOfTwoScaling`]), and scales `β` back. A scale-down
/// can round an entry far below the largest, even to zero; callers scale
/// the matrix first, so that does not arise under them.
fn turn_into_reflector(x: &mut [Complex64]) -> f64 {
    // From `2⁻²⁰⁰` up, the at most `2⁻¹⁰⁷⁵` that each real or imaginary
    // part's square loses to underflow is far below rounding of `‖x‖²`, at
    // any length of `x`.
    let summed_as_it_is = 2f64.powi(-200)..=f64::MAX;
    let tail = squared_norm(&x[1..]);
    let squared = x[0].norm_sqr() + tail;
    if summed_as_it_is.contains(&squared) {
        return reflector_from_squared_norms(x, tail, squared);
    }
    let Some(scaling) = PowerOfTwoScaling::of(x) else {
        // `x` is zero, or has an entry that is not finite.
        return reflector_from_squared_norms(x, tail, squared);
    };
    scaling.scale(x);
    let tail = squared_norm(&x[1..]);
    let squared = x[0].norm_sqr() + tail;
    let scale = reflector_from_squared_norms(x, tail, squared);
    x[0] = scaling.scaled_back(x[0]);
    scale
}

/// [`turn_into_reflector`]'s steps on squared norms in range, or on an `x`
/// zero or not finite: `tail = ‖x[1..]‖²` and `squared = ‖x‖²`.
fn reflector_from_squared_norms(x: &mut [Complex64], tail: f64, squared: f64) -> f64 {
    // A tail whose squares underflow to 0 is not zero, and is reflected:
    // `‖x‖` is then `|x[0]|`, to rounding.
    if tail == 0.0 && is_zero(&x[1..]) {
        return 0.0;
    }
    let first = x[0];
    let norm = squared.sqrt();
    let phase = phase_of(first);
    // `v0 = e^{iθ}·(|x[0]| + ‖x‖)`, inverted through its phase: `1 / v0` as
    // `v0* / |v0|²` may overflow, since `|v0|²` is up to `4·‖x‖²`, and
    // `‖x‖²` summed as it is reaches `f64::MAX`.
    let inverse = phase.conj() / (first.norm() + norm);
    for z in &mut x[1..] {
        *z *= inverse;
    }
    x[0] = -phase * norm;
    // From the stored `v`, so that `H` is unitary however `v` was rounded,
    // and without `|v0|²`, which may overflow (above).
    2.0 / (1.0 + squared_norm(&x[1..]))
}

/// Whether every entry of `x` is zero, read entry by entry: its squared
/// norm may underflow to 0 while it is not.
fn is_zero(x: &[Complex64]) -> bool {
    x.iter().all(|z| z.re == 0.0 && z.im == 0.0)
}

#[cfg(test)]
mod tests;
