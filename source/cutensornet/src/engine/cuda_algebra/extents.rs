// Copyright (c) Microsoft Corporation.
// Licensed under the MIT License.

//! A tensor's extents as cuTensorNet takes them ([`native_extents`]), and
//! its element count ([`element_count`]), for the calls that describe,
//! read and make tensors. Both refuse a size that does not fit, with
//! [`CudaAlgebraError::ResourceSizeOverflow`]. A call checks its inputs'
//! counts before it makes any native object. Every other count it computes
//! is at most a few times an input's, which fits, since each input is a
//! buffer the device holds.
//!
//! A call also checks, before any native object, that each extent it is
//! given is at least 1 ([`check_nonzero`]), as a tensor descriptor asks.

use crate::engine::cuda_algebra_error::CudaAlgebraError;

/// Accepts `extents`, each named as the call's field, when each is at
/// least 1. An extent of 0 would describe a tensor of no element, which
/// cuTensorNet's descriptors do not provide for; the refusal names `call`
/// and the extent at fault, so that its reader finds the caller's
/// argument.
pub(super) fn check_nonzero(call: &str, extents: &[(&str, usize)]) -> Result<(), CudaAlgebraError> {
    match extents.iter().find(|(_, extent)| *extent == 0) {
        None => Ok(()),
        Some((name, _)) => Err(CudaAlgebraError::InvalidNativeCall {
            reason: format!(
                "{call} with `{name}` 0 would describe a tensor of no \
                 element: every extent is at least 1"
            ),
        }),
    }
}

/// `extents` as a descriptor takes them. It refuses an extent past
/// `i64::MAX`. A call checks its inputs first ([`element_count`],
/// [`check_nonzero`]), which leaves its tensors no such extent today, so
/// this refusal guards the conversion rather than a known input.
pub(super) fn native_extents(extents: &[usize]) -> Result<Vec<i64>, CudaAlgebraError> {
    extents
        .iter()
        .map(|&extent| {
            i64::try_from(extent).map_err(|_| CudaAlgebraError::ResourceSizeOverflow {
                resource: "tensor extent",
            })
        })
        .collect()
}

/// The element count of a tensor of `extents`.
pub(super) fn element_count(extents: &[usize]) -> Result<usize, CudaAlgebraError> {
    extents
        .iter()
        .try_fold(1_usize, |count, &extent| count.checked_mul(extent))
        .ok_or(CudaAlgebraError::ResourceSizeOverflow {
            resource: "device tensor",
        })
}
