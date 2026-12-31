// Copyright (c) Microsoft Corporation.
// Licensed under the MIT License.

//! The fake's gate split: the SVD configuration it splits under
//! ([`SvdConfig`]), the labels it takes, and the truncated SVD it
//! factors θ by ([`split`]).
//!
//! A gate split's report and outputs follow cuTensorNet's for the settings
//! `CudaAlgebra` makes, and only them: a discarded-weight cutoff, a cutoff
//! relative to the largest singular value, the kept values normalized
//! (L2), and absorbed into U or V. A split under other settings is
//! refused.
//!
//! - The SVD gives θ's whole spectrum, as cuTensorNet's does: where
//!   `dense_linalg` leaves out values of rounding's size, the fake puts
//!   back values of that size, with orthonormal vectors.
//! - Each cutoff is off at 0, as cuTensorNet's are. The reduced extent is
//!   the lowest of the shared mode's extent in U's descriptor and each
//!   cutoff's rank. U's and V's descriptors are given it.
//! - The full extent is θ's smaller side.
//! - The fake squares the singular values unscaled for the weights and the
//!   normalization. So it models splits whose singular values' squares
//!   neither overflow nor underflow an f64, as a normalized state's do (a
//!   zero product is outside them).
//! - It writes no singular value to their buffer.
//! - A test may replace the whole report, not the outputs
//!   (`FakeLibraries::misreport_truncation`).

use super::super::{dense_tensor::DenseTensor, failed};
use super::sides::Sides;
use crate::engine::CudaAlgebraError;
use dense_linalg::{Matrix, MatrixRef, Qr, Svd};
use num_complex::Complex64;

/// An SVD configuration's settings the fake acts on.
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct SvdConfig {
    /// Which factor absorbs the singular values. None returns them apart.
    pub(super) partition: Option<Partition>,
    pub(super) normalized: bool,
    /// The discarded-weight cutoff, if set.
    pub(super) cutoff: Option<f64>,
    /// The cutoff relative to the largest singular value, if set.
    pub(super) relative_cutoff: Option<f64>,
}

impl SvdConfig {
    /// The partition and the cutoffs of settings `CudaAlgebra` makes, the
    /// only ones the fake splits under. Other settings are refused. A
    /// relative cutoff left unset reads as 0, as cuTensorNet's default.
    pub(super) fn the_algebras(
        self,
        operation: &'static str,
    ) -> Result<(Partition, ValueCutoffs), CudaAlgebraError> {
        let (Some(partition), Some(cutoff), true) = (self.partition, self.cutoff, self.normalized)
        else {
            return Err(failed(
                operation,
                "the fake splits only under a cutoff, normalized, and absorbed into U or V",
            ));
        };
        let cutoffs = ValueCutoffs {
            discarded_weight: cutoff,
            relative: self.relative_cutoff.unwrap_or(0.0),
        };
        Ok((partition, cutoffs))
    }
}

/// The cutoffs by value a split truncates at. As in cuTensorNet, a cutoff
/// of 0 truncates nothing, and the split keeps the fewest values any
/// cutoff, or U's descriptor, allows.
#[derive(Clone, Copy, Debug)]
pub(super) struct ValueCutoffs {
    /// The largest share of the squared values the split may drop.
    pub(super) discarded_weight: f64,
    /// The share of the largest value below which a value is dropped.
    pub(super) relative: f64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Partition {
    Us,
    Sv,
}

impl Sides {
    /// Fails unless a gate split's `inputs` (A, B and the gate, in that
    /// order) form the graph cuTensorNet's gate split expects
    /// (`tensor_calls.rs`'s rules):
    ///
    /// - each pair of them shares a label (a fully connected graph);
    /// - every label is either shared by two or all three of them and in
    ///   neither output, or in one of them and one output's other modes (no
    ///   label is summed alone, and none is both contracted and kept);
    /// - a label of A alone is kept in U (the left output), one of B alone
    ///   in V, one of the gate alone in either.
    pub(super) fn check_gate_split_labels(
        &self,
        inputs: &[&DenseTensor; 3],
        operation: &'static str,
    ) -> Result<(), CudaAlgebraError> {
        let connected = |[first, second]: [usize; 2]| {
            inputs[first]
                .modes
                .iter()
                .any(|mode| inputs[second].modes.contains(mode))
        };
        if ![[0, 1], [0, 2], [1, 2]].into_iter().all(connected) {
            return Err(failed(
                operation,
                "A, B and the gate are not pairwise connected",
            ));
        }
        let on_left = |mode: &i32| self.left.0.contains(mode);
        let on_right = |mode: &i32| self.right.0.contains(mode);
        for (at, input) in inputs.iter().enumerate() {
            for mode in &input.modes {
                let count = inputs
                    .iter()
                    .filter(|other| other.modes.contains(mode))
                    .count();
                let fits = match (count, at) {
                    (1, 0) => on_left(mode),
                    (1, 1) => on_right(mode),
                    (1, _) => on_left(mode) || on_right(mode),
                    (2 | 3, _) => !on_left(mode) && !on_right(mode) && *mode != self.shared,
                    _ => false,
                };
                if !fits {
                    return Err(failed(
                        operation,
                        "an input label is outside a gate split's topology",
                    ));
                }
            }
        }
        Ok(())
    }
}

/// A gate split's factors: U (rows×reduced) and V (reduced×cols), both
/// column-major, one of them holding the kept singular values, and the
/// weight the truncation dropped.
pub(super) struct Split {
    pub(super) left: Vec<Complex64>,
    pub(super) right: Vec<Complex64>,
    pub(super) reduced: usize,
    pub(super) discarded_weight: f64,
}

/// Factors the `rows`×`cols` column-major `theta` into at most
/// `max_extent` singular values, as cuTensorNet does: by an SVD of every
/// one of `min(rows, cols)` values ([`full_spectrum`]), truncated at the
/// fewest values `cutoffs` and `max_extent` allow (one at least). It
/// normalizes the kept values, and absorbs them into U or V, as
/// `partition` says.
pub(super) fn split(
    theta: &[Complex64],
    rows: usize,
    cols: usize,
    max_extent: usize,
    cutoffs: ValueCutoffs,
    partition: Partition,
) -> Result<Split, &'static str> {
    let svd = Svd::of(MatrixRef::new(rows, cols, theta)).map_err(|_| "the SVD failed")?;
    let svd = full_spectrum(svd, rows, cols);
    let values = &svd.singular_values;
    let squares: Vec<f64> = values.iter().map(|value| value * value).collect();
    let total: f64 = squares.iter().sum();
    let kept_by_weight = if cutoffs.discarded_weight > 0.0 {
        let mut discarded = 0.0;
        let dropped = squares
            .iter()
            .rev()
            .take_while(|&&square| {
                discarded += square;
                discarded <= cutoffs.discarded_weight * total
            })
            .count();
        squares.len() - dropped
    } else {
        squares.len()
    };
    let kept_by_relative = values
        .iter()
        .filter(|&&value| value >= cutoffs.relative * values[0])
        .count();
    let reduced = max_extent.min(kept_by_weight).min(kept_by_relative).max(1);
    // A fold from +0.0: the sum of no squares would be -0.0.
    let discarded_weight = squares[reduced..]
        .iter()
        .fold(0.0, |sum, square| sum + square)
        / total;
    let Svd {
        mut u,
        singular_values: mut kept,
        mut v_adjoint,
    } = svd.truncated(reduced);
    let norm = kept.iter().map(|value| value * value).sum::<f64>().sqrt();
    for value in &mut kept {
        *value /= norm;
    }
    match partition {
        Partition::Us => u.multiply_columns_by(&kept),
        Partition::Sv => v_adjoint.multiply_rows_by(&kept),
    }
    Ok(Split {
        left: u.into_elements(),
        right: v_adjoint.into_elements(),
        reduced,
        discarded_weight,
    })
}

/// `svd` with the values [`Svd::of`] left out put back, as cuTensorNet's
/// SVD gives every one of `min(rows, cols)`. Each is of rounding's size,
/// a quarter of `ε` times the largest, below the numerical rank's
/// threshold. Their singular vectors complete U's columns, and V's, to
/// orthonormal sets ([`completed`]).
fn full_spectrum(svd: Svd, rows: usize, cols: usize) -> Svd {
    let full = rows.min(cols);
    let Svd {
        u,
        mut singular_values,
        v_adjoint,
    } = svd;
    let rounding = singular_values[0] * f64::EPSILON / 4.0;
    singular_values.resize(full, rounding);
    let v = completed(&v_adjoint.view().adjoint(), full);
    Svd {
        u: completed(&u, full),
        singular_values,
        v_adjoint: v.view().adjoint(),
    }
}

/// `columns`, orthonormal, followed by more orthonormal columns orthogonal
/// to them, `count` in all. The current implementation takes them from
/// the QR of `[columns | I]`: its unitary factor's first columns span
/// `columns`, so the others span the rest.
fn completed(columns: &Matrix, count: usize) -> Matrix {
    let (rows, given) = (columns.rows(), columns.cols());
    let at = |matrix: &Matrix, i: usize, j: usize| matrix.elements()[i + rows * j];
    let stacked = Matrix::from_fn(rows, given + rows, |i, j| {
        if j < given {
            at(columns, i, j)
        } else if i == j - given {
            Complex64::ONE
        } else {
            Complex64::ZERO
        }
    });
    let q = Qr::of(stacked.view()).q;
    Matrix::from_fn(rows, count, |i, j| {
        if j < given {
            at(columns, i, j)
        } else {
            at(&q, i, j)
        }
    })
}
