// Copyright (c) Microsoft Corporation.
// Licensed under the MIT License.

//! [`CanonicalMpsError`]: why a
//! [`CanonicalMpsEngine`](super::CanonicalMpsEngine) refused or failed an
//! operation.
//!
//! A simulator that gets an error must decide whether the state can still
//! be used. After a refusal ([`CanonicalMpsError::Refused`]), it can: every
//! read sees the state unchanged. After every other variant, a failure, the
//! state is unspecified, as [`MpsEngine`] says, and the caller drops it.
//! [`MpsEngineError::refusal`] tells a refusal from a failure.

#[cfg(test)]
mod tests;

use tensornet::sampling::SampleOutOfMemory;
use tensornet::{MpsEngineError, Refusal};

#[cfg(doc)]
use crate::site_algebra::SiteAlgebra;
#[cfg(doc)]
use tensornet::MpsEngine;

/// Why a [`CanonicalMpsEngine`](super::CanonicalMpsEngine) on an algebra
/// whose error is `E` refused or failed an operation. A refusal carries the
/// contract's [`Refusal`]. The other variants are failures.
/// `#[non_exhaustive]`: variants are added as the engine's checks grow.
#[derive(Clone, Debug, PartialEq, thiserror::Error)]
#[non_exhaustive]
pub enum CanonicalMpsError<E> {
    /// A call the contract refuses. In each case, the state every read sees
    /// is unchanged:
    ///
    /// - a call whose arguments break the contract is refused before any
    ///   call of the algebra;
    /// - a projection or condition on a value of probability zero (or NaN)
    ///   is refused after the engine applied its pending window, as a read
    ///   does;
    /// - a read of a state whose norm is zero or not finite is refused,
    ///   rather than answered with NaN;
    /// - an expectation whose computed value is not finite is refused after
    ///   the engine applied its pending window, as a read does.
    ///
    /// It displays as the refusal, word for word.
    #[error(transparent)]
    Refused(#[from] Refusal),

    /// A call of the algebra failed ([`SiteAlgebra::Error`], its source).
    /// A failed application of the pending window may have lost its gates.
    /// A read applies a pending window too. The state is then unspecified
    /// ([`CanonicalMpsEngine`](super::CanonicalMpsEngine)'s Failures).
    #[error("the site algebra failed")]
    Algebra(#[source] E),

    /// An allocation the memory cannot hold: a fork's copy of the chain's
    /// own lists, or a sample's draw ([`SampleOutOfMemory`]). A site
    /// tensor's copy is the algebra's, and fails with its error.
    #[error("the memory could not hold a reservation of {bytes} bytes")]
    OutOfMemory {
        /// The size of the reservation that failed.
        bytes: usize,
    },

    /// A split whose truncation would take the retained weight below the
    /// smallest normal `f64` ([`f64::MIN_POSITIVE`]), which
    /// [`MpsEngine::retained_weight`]'s contract makes a failure. Below it,
    /// the weight loses precision, down to zero.
    #[error("a truncation would take the retained weight below the smallest normal f64")]
    WeightUnderflow,

    /// A split whose algebra reported a retained fraction outside (0, 1],
    /// which breaks [`GateSplitOutcome`]'s contract: a fault of the
    /// algebra. The retained weight is left as it was.
    ///
    /// [`GateSplitOutcome`]: crate::site_algebra::GateSplitOutcome
    #[error("the site algebra reported a retained fraction of {fraction}, outside (0, 1]")]
    RetainedFractionOutOfRange {
        /// The fraction the algebra reported.
        fraction: f64,
    },

    /// A split or a move of the center whose algebra reported a bond
    /// outside the bounds of its contract, a fault of the algebra:
    ///
    /// - a split ([`SiteAlgebra::gate_split`]): 1 to the smallest of the
    ///   capacity's bond at the cut and the sides of the gated pair;
    /// - a move ([`SiteAlgebra::qr_move`]): exactly the smaller of the
    ///   pair's bond and the side of the site the center leaves.
    ///
    /// Stored, it would take the chain past its capacity, leave a bond of
    /// no index, or make later reads misread the sites' lengths.
    #[error(
        "the site algebra reported a bond of {bond}, \
         outside {smallest} to {largest}"
    )]
    BondOutOfRange {
        /// The bond the algebra reported.
        bond: usize,
        /// The smallest bond the call could keep.
        smallest: usize,
        /// The largest bond the call could keep.
        largest: usize,
    },

    /// The factorization of a pending window's operator into a matrix
    /// product operator failed. The host's SVD of the operator
    /// ([`SvdError`](crate::SvdError), its source) did not converge or
    /// failed its checks. It is not expected. A window holds only gates
    /// checked finite and unitary, whose SVD converges. So only a fault of
    /// the host's SVD would reach it.
    #[error("the factorization of a window's operator failed")]
    OperatorDecomposition(#[source] crate::SvdError),
}

impl<E> From<SampleOutOfMemory> for CanonicalMpsError<E> {
    fn from(SampleOutOfMemory { bytes }: SampleOutOfMemory) -> Self {
        Self::OutOfMemory { bytes }
    }
}

impl<E: std::error::Error + 'static> MpsEngineError for CanonicalMpsError<E> {
    fn refusal(&self) -> Option<&Refusal> {
        match self {
            Self::Refused(refusal) => Some(refusal),
            Self::Algebra(_)
            | Self::OutOfMemory { .. }
            | Self::WeightUnderflow
            | Self::RetainedFractionOutOfRange { .. }
            | Self::BondOutOfRange { .. }
            | Self::OperatorDecomposition(_) => None,
        }
    }
}
