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

use tensornet::sampling::SampleOutOfMemory;
use tensornet::{MpsEngineError, Refusal};

#[cfg(doc)]
use crate::site_algebra::SiteAlgebra;
#[cfg(doc)]
use tensornet::MpsEngine;

/// Why a [`CanonicalMpsEngine`](super::CanonicalMpsEngine) on an algebra
/// whose error is `E` refused or failed an operation. A refusal carries the
/// contract's [`Refusal`]. The other variants are failures.
#[derive(Clone, Debug, PartialEq, thiserror::Error)]
pub enum CanonicalMpsError<E> {
    /// A call the contract refuses; every read still sees the state
    /// unchanged. It displays as the refusal.
    #[error(transparent)]
    Refused(#[from] Refusal),

    /// A call of the algebra failed ([`SiteAlgebra::Error`], its source).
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
    /// normal range of `f64`, where it loses precision, which
    /// [`MpsEngine::retained_weight`]'s contract makes a failure.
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

    /// The host's SVD of a pending window's operator, which factors it into
    /// a matrix product operator, failed ([`SvdError`](crate::SvdError), its
    /// source). It is not expected: a window holds only gates checked
    /// finite and unitary.
    #[error("the factorisation of a window's operator failed")]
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
            | Self::OperatorDecomposition(_) => None,
        }
    }
}

#[cfg(test)]
mod tests;
