// Copyright (c) Microsoft Corporation.
// Licensed under the MIT License.

//! Opening a [`CudaAlgebra`], and a [`CudaMpsEngine`] on it, on the
//! libraries a discovery's [`Availability`] loaded.
//!
//! It exists so that the engine's one entry from discovery is compiled
//! where the libraries load, Linux x86-64, while the rest of the engine
//! compiles everywhere and its host tests run on every platform.

use super::{CudaAlgebra, CudaAlgebraError, CudaMpsEngine};
use crate::Availability;

impl CudaAlgebra {
    /// An algebra on the first CUDA device the process sees (device 0), on
    /// the libraries `availability` loaded and checked. The algebra keeps
    /// the libraries loaded for as long as it or any of its tensors lives.
    ///
    /// # Errors
    ///
    /// Fails if no CUDA device is available (`NoDevice`), if CUDA cannot
    /// count the devices because it could not initialize, or its driver is
    /// a stub or older than the runtime
    /// ([`UnusableDriver`](CudaAlgebraError::UnusableDriver)), or if
    /// creating the device's stream, the cuTensorNet handle, the workspace
    /// descriptor or the gate's buffer fails.
    pub fn new(availability: &Availability) -> Result<Self, CudaAlgebraError> {
        Self::with_native_calls(availability.libraries().clone())
    }
}

/// An engine on device 0, on the libraries `availability` loaded and
/// checked: [`CudaAlgebra::new`]'s algebra.
impl TryFrom<&Availability> for CudaMpsEngine {
    type Error = CudaAlgebraError;

    /// # Errors
    ///
    /// Fails as [`CudaAlgebra::new`] does.
    fn try_from(availability: &Availability) -> Result<Self, CudaAlgebraError> {
        CudaAlgebra::new(availability).map(Self::new)
    }
}
