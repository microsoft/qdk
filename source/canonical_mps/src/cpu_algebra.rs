// Copyright (c) Microsoft Corporation.
// Licensed under the MIT License.

//! [`CpuAlgebra`]: the [`SiteAlgebra`] of the host CPU, the backend that
//! runs the engine on any machine, without a GPU. CI has none, so the
//! engine's tests run on it.
//!
//! Each operation is computed directly from its contract. It passes the
//! conformance kit (`conformance`).
//!
//! - It keeps each site tensor in a vector in the host's memory.
//! - It computes its two factorisations, the gate split and the move, with
//!   `dense_linalg`'s product, thin QR and LQ, and SVD (which checks its
//!   own factors) and its truncation.
//!
//! Its parts:
//!
//! ```text
//! cpu_algebra.rs       CpuAlgebra: each SiteAlgebra operation
//!   cpu_algebra_error.rs
//!                      CpuAlgebraError: why an operation failed
//!   site_matrices.rs   SiteMatrices: a site read as either of the layout's
//!                      matrices, and a one-qubit gate applied to it
//!   gate_split.rs      the gate split's steps, and the diagram of its
//!                      shapes
//!     truncation.rs    Truncation: which singular values a split keeps
//!   qr_move.rs         the move of the centre in either direction, with
//!                      its diagram
//! ```
//!
//! The Terms of `dense_linalg`'s `docs/algorithms.md` define the
//! linear-algebra words (SVD, QR, LQ, adjoint); the crate README's Concepts
//! define the gated pair, the split, the move, truncation and an isometry.

mod cpu_algebra_error;
mod gate_split;
mod qr_move;
mod site_matrices;

pub use cpu_algebra_error::CpuAlgebraError;

use crate::site_algebra::{
    CentreSide, GateSplitCall, GateSplitOutcome, QrMoveCall, QrMoveOutcome, SiteAlgebra,
};
use dense_linalg::Svd;
use gate_split::truncation::Truncation;
use gate_split::{SplitSites, gated_pair, near_one};
use num_complex::Complex64;
use qr_move::{move_centre_left, move_centre_right};
use site_matrices::SiteMatrices;
use std::borrow::Cow;

/// The [`SiteAlgebra`] of the host CPU. Each site tensor is a vector in
/// the host's memory, factored by `dense_linalg`.
///
/// It needs no device, so it runs wherever the QDK runs. CI has no GPU, so
/// CI runs the engine's tests, the conformance kit and the circuits on it.
///
/// Two operations fail, each with its own [`CpuAlgebraError`]:
///
/// - [`gate_split`](SiteAlgebra::gate_split), when `dense_linalg`'s SVD
///   of the gated pair `θ` does ([`CpuAlgebraError::Svd`]): its rotations
///   do not converge, `θ` holds a value that is not finite, or the factors
///   fail the checks the SVD makes of them;
/// - [`duplicate`](SiteAlgebra::duplicate), when the memory cannot hold
///   the copy ([`CpuAlgebraError::OutOfMemory`]), so that a fork of a
///   state too large to copy fails rather than aborts.
///
/// The other operations never return an error. Every operation's other
/// allocations are Rust's, which abort the process when the memory cannot
/// hold them: an upload's copy, and the working memory of a split or a
/// move (the products and factorisations of `dense_linalg`). A read or a
/// duplicate past a tensor's end panics, naming both lengths. That is the
/// refusal [`SiteAlgebra::read`] asks for.
#[derive(Clone, Copy, Debug, Default)]
pub struct CpuAlgebra;

impl SiteAlgebra for CpuAlgebra {
    type Tensor = Vec<Complex64>;
    type Error = CpuAlgebraError;

    fn upload(&self, values: &[Complex64]) -> Result<Self::Tensor, Self::Error> {
        Ok(values.to_vec())
    }

    fn read<'t>(
        &self,
        tensor: &'t Self::Tensor,
        len: usize,
    ) -> Result<Cow<'t, [Complex64]>, Self::Error> {
        Ok(Cow::Borrowed(site_elements(tensor, len)))
    }

    /// Copies the elements into a new vector, reserved first, so that a
    /// copy the memory cannot hold fails with
    /// [`CpuAlgebraError::OutOfMemory`] rather than aborts.
    fn duplicate(&self, tensor: &Self::Tensor, len: usize) -> Result<Self::Tensor, Self::Error> {
        let elements = site_elements(tensor, len);
        let mut copy = Vec::new();
        copy.try_reserve_exact(elements.len())
            .map_err(|_| CpuAlgebraError::OutOfMemory {
                bytes: size_of_val(elements),
            })?;
        copy.extend_from_slice(elements);
        Ok(copy)
    }

    /// Factors the gated pair (the two sites merged and the gate applied)
    /// by one SVD, keeps its largest values by the truncation rule
    /// (`Truncation`), and absorbs them, normalised, into the centre's
    /// site. This algebra's `gate_split` module
    /// (`cpu_algebra/gate_split.rs`) draws each step's shapes.
    ///
    /// A gated pair far from norm 1 is first divided by a power of two, as
    /// LAPACK's `zgesvd` scales a matrix whose largest entry is out of its
    /// range. So a pair multiplied by a power of two gives the outcome of
    /// the pair itself, to rounding relative to the pair, as long as the
    /// product of the sites and the gate neither overflows nor loses
    /// digits to underflow. A factor that is not a power of two changes
    /// the pair's digits, so singular vectors of close values may then
    /// differ by more than rounding.
    ///
    /// The SVD checks its factors against the gated pair before the
    /// truncation. When they do not give it back, the split fails with
    /// [`CpuAlgebraError::Svd`] rather than spread wrong factors through
    /// the chain.
    fn gate_split(
        &self,
        call: &GateSplitCall<'_, Self::Tensor>,
    ) -> Result<GateSplitOutcome<Self::Tensor>, Self::Error> {
        let left = SiteMatrices::new(call.left, call.left_extent, call.bond);
        let right = SiteMatrices::new(call.right, call.bond, call.right_extent);
        let gated_pair = near_one(gated_pair(&left, &right, &call.gate));
        let svd = Svd::of(gated_pair.view())?;
        let truncation = Truncation::of(&svd.singular_values, call.cutoff, call.max_extent);
        let mut new_sites = SplitSites::keeping(svd, truncation.bond());
        new_sites.absorb_values_into_centre(&truncation.normalised_values, call.centre);
        Ok(new_sites.into_outcome(truncation.retained_fraction))
    }

    /// Factors the site the centre leaves, gated, by one QR (an LQ, its
    /// mirror image, when the centre moves left): the site keeps the
    /// isometry, and the small remainder (the other factor, which holds the
    /// site's norm) is multiplied into the other site, which becomes the
    /// centre. This algebra's `qr_move` module
    /// (`cpu_algebra/qr_move.rs`) draws both directions.
    ///
    /// The move returns no error. Each column of the gated leaving site
    /// (each row, for an LQ) comes back to rounding of its own norm, as a
    /// Householder QR keeps it, under all the conditions
    /// [`Qr::of`](dense_linalg::Qr::of) (or
    /// [`Lq::of`](dense_linalg::Lq::of)) states: finite entries, the
    /// remainder's largest entry in `f64`'s normal range, and the column's
    /// norm at least `f64::MIN_POSITIVE` times the larger of 1 and the
    /// site's largest entry. The remainder enters the other site by a
    /// plain matrix product.
    fn qr_move(
        &self,
        call: &QrMoveCall<'_, Self::Tensor>,
    ) -> Result<QrMoveOutcome<Self::Tensor>, Self::Error> {
        let left = SiteMatrices::new(call.left, call.left_extent, call.bond);
        let right = SiteMatrices::new(call.right, call.bond, call.right_extent);
        let gate = call.gate.as_ref();
        Ok(match call.centre {
            CentreSide::Right => move_centre_right(&left.with_gate(gate), &right),
            CentreSide::Left => move_centre_left(&left, &right.with_gate(gate)),
        })
    }
}

/// The first `len` elements of `tensor`, which `read` and `duplicate` take.
/// A length past the tensor's end is the caller's bug (a bond misread). So
/// it panics with a message naming both lengths, rather than Rust's text
/// of an out-of-range slice.
fn site_elements(tensor: &[Complex64], len: usize) -> &[Complex64] {
    tensor.get(..len).unwrap_or_else(|| {
        panic!(
            "read of {len} values from a site tensor that holds {}: the caller's bond \
             dimensions do not match the tensor",
            tensor.len()
        )
    })
}

#[cfg(test)]
mod tests;
