// Copyright (c) Microsoft Corporation.
// Licensed under the MIT License.

//! `MemoryCalls` on the loaded libraries, called on stand-in functions:
//! what `allocate` makes of the status `cudaMalloc` returns.

use crate::engine::cuda_algebra_error::CudaAlgebraError;
use crate::engine::native_calls::{
    loaded_libraries::{on_stand_ins, stand_in_cuda_message, stand_in_cuda_text},
    memory_calls::MemoryCalls,
};
use crate::libraries::cuda_runtime::cudart_12;
use crate::test_utils::stand_ins::StandInResolver;
use std::ffi::c_void;

/// A device that cannot serve an allocation, of a tensor or of scratch,
/// fails it with the bytes asked and CUDA's text for its refusal, so that
/// a caller can tell an allocation `cudaMalloc` could not make from
/// another fault. The rows partition
/// `cudaMalloc`'s failures: the device's refusal
/// (`cudaErrorMemoryAllocation`), `DeviceAllocationFailed`; any other
/// (`cudaErrorInvalidValue`), a failed native call. Each is asked for two
/// sizes, so that the bytes reported are the bytes asked.
#[test]
fn a_refused_device_allocation_names_the_bytes_asked() {
    let out_of_memory = stand_in_cuda_text(cudart_12::cudaError_cudaErrorMemoryAllocation)
        .to_str()
        .expect("the stand-in's texts are UTF-8");
    for asked in [4096, 12288] {
        let refused =
            refusing_with::<{ cudart_12::cudaError_cudaErrorMemoryAllocation }>().allocate(asked);
        assert!(
            matches!(
                &refused,
                Err(CudaAlgebraError::DeviceAllocationFailed { bytes, message })
                    if *bytes == asked && message.contains(out_of_memory)
            ),
            "the device's refusal of {asked} bytes: {refused:?}"
        );
        let failed =
            refusing_with::<{ cudart_12::cudaError_cudaErrorInvalidValue }>().allocate(asked);
        assert!(
            matches!(
                failed,
                Err(CudaAlgebraError::NativeCallFailed {
                    operation: "cudaMalloc",
                    status: cudart_12::cudaError_cudaErrorInvalidValue,
                    ..
                })
            ),
            "another failure of {asked} bytes: {failed:?}"
        );
    }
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
