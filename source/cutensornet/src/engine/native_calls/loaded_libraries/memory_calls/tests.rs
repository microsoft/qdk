// Copyright (c) Microsoft Corporation.
// Licensed under the MIT License.

//! `MemoryCalls` on the loaded libraries, called on stand-in functions:
//! what `allocate` makes of the status `cudaMalloc` returns.

use crate::engine::cuda_algebra_error::CudaAlgebraError;
use crate::engine::native_calls::{
    loaded_libraries::{on_stand_ins, stand_in_cuda_message},
    memory_calls::MemoryCalls,
};
use crate::libraries::cuda_runtime::cudart_12;
use crate::test_utils::stand_ins::StandInResolver;
use std::ffi::c_void;

/// The bytes each row asks for.
const ASKED: usize = 4096;

/// A device that cannot serve an allocation, of a tensor or of scratch,
/// fails it with the bytes asked, so that a caller can tell a full device
/// from a fault. The rows partition `cudaMalloc`'s failures: the device's
/// refusal (`cudaErrorMemoryAllocation`), `DeviceAllocationFailed`; any
/// other (`cudaErrorInvalidValue`), a failed native call.
#[test]
fn a_refused_device_allocation_names_the_bytes_asked() {
    let refused =
        refusing_with::<{ cudart_12::cudaError_cudaErrorMemoryAllocation }>().allocate(ASKED);
    assert!(
        matches!(
            refused,
            Err(CudaAlgebraError::DeviceAllocationFailed { bytes: ASKED, .. })
        ),
        "the device's refusal: {refused:?}"
    );
    let failed = refusing_with::<{ cudart_12::cudaError_cudaErrorInvalidValue }>().allocate(ASKED);
    assert!(
        matches!(
            failed,
            Err(CudaAlgebraError::NativeCallFailed {
                operation: "cudaMalloc",
                status: cudart_12::cudaError_cudaErrorInvalidValue,
                ..
            })
        ),
        "another failure: {failed:?}"
    );
}

/// Libraries whose `cudaMalloc` fails with `STATUS`. Of their other
/// functions, only `cudaGetErrorString` may be called.
fn refusing_with<const STATUS: cudart_12::cudaError_t>() -> crate::libraries::LoadedLibraries {
    on_stand_ins(
        &StandInResolver::audited()
            .with("cudaMalloc", fail_to_allocate::<STATUS> as *const ())
            .with("cudaGetErrorString", stand_in_cuda_message as *const ()),
    )
}

/// `cudaMalloc`, failing with `STATUS`.
unsafe extern "C" fn fail_to_allocate<const STATUS: cudart_12::cudaError_t>(
    _allocation: *mut *mut c_void,
    _bytes: usize,
) -> cudart_12::cudaError_t {
    STATUS
}
