// Copyright (c) Microsoft Corporation.
// Licensed under the MIT License.

//! [`CpuAlgebraError`]: why a call of the [`CpuAlgebra`](super::CpuAlgebra)
//! failed.
//!
//! It exists so that a caller can tell the two failures apart: a gate
//! split whose SVD failed, and a copy of a site tensor the memory cannot
//! hold. The engine wraps it in `CanonicalMpsError::Algebra`.
//!
//! The cases that need it:
//!
//! - a fork of a large state, asked when memory is nearly full, fails
//!   with `OutOfMemory`, and the simulator can drop shots or states
//!   instead of aborting;
//! - a gate split on a pair whose values are not finite fails with `Svd`.

use dense_linalg::SvdError;

/// Why a call of the [`CpuAlgebra`](super::CpuAlgebra) failed.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum CpuAlgebraError {
    /// A gate split's SVD of the gated pair failed ([`SvdError`], its
    /// source): its rotations did not converge, the pair holds a value
    /// that is not finite, or the factors failed the SVD's checks.
    #[error("the SVD of a gated pair failed")]
    Svd(#[from] SvdError),

    /// A duplicate's copy of a site tensor could not be allocated.
    #[error("the memory could not hold a copy of {bytes} bytes of a site tensor")]
    OutOfMemory {
        /// The size of the copy that failed, in bytes.
        bytes: usize,
    },
}
