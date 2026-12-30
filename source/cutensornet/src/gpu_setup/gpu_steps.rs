// Copyright (c) Microsoft Corporation.
// Licensed under the MIT License.

//! The setup check's steps that call the GPU, once discovery has loaded
//! the libraries: reading the devices, and the trial run.
//!
//! It exists so that the check's platform condition is stated once:
//! these steps call the loaded libraries, which load on Linux x86-64
//! only. Elsewhere discovery fails, so the steps never run, and
//! `gpu_setup.rs` declares stand-ins in their place.

use super::device_report::{self, DeviceReport};
use super::run_trial;
use crate::{Availability, CudaAlgebraError, CudaMpsEngine};
use canonical_mps::CanonicalMpsError;

/// The devices step: how many devices the CUDA Runtime `availability`
/// loaded sees, and the GPU engine's device.
pub(super) fn device_report(availability: &Availability) -> Result<DeviceReport, CudaAlgebraError> {
    device_report::read_devices(availability.libraries().as_ref())
}

/// The trial run on a [`CudaMpsEngine`] on its CUDA device: the
/// probability of One it reads ([`run_trial`]).
pub(super) fn trial_run(
    availability: &Availability,
) -> Result<f64, CanonicalMpsError<CudaAlgebraError>> {
    let engine = CudaMpsEngine::try_from(availability).map_err(CanonicalMpsError::Algebra)?;
    run_trial(&engine)
}
