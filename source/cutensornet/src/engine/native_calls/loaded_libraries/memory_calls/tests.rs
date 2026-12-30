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
/// sizes, and the stand-in refuses only the size it expects, so that the
/// bytes asked reach `cudaMalloc` and the bytes reported are those asked.
#[test]
fn a_refused_device_allocation_names_the_bytes_asked() {
    refusals_of::<4096>();
    refusals_of::<12288>();
}

/// The two rows, for an allocation of `ASKED` bytes.
fn refusals_of<const ASKED: usize>() {
    let refusal_text = stand_in_cuda_text(cudart_12::cudaError_cudaErrorMemoryAllocation)
        .to_str()
        .expect("the stand-in's texts are UTF-8");
    let refused = refusing_with::<{ cudart_12::cudaError_cudaErrorMemoryAllocation }, ASKED>()
        .allocate(ASKED);
    assert!(
        matches!(
            &refused,
            Err(CudaAlgebraError::DeviceAllocationFailed { bytes, message })
                if *bytes == ASKED && message.contains(refusal_text)
        ),
        "the device's refusal of {ASKED} bytes: {refused:?}"
    );
    let failed =
        refusing_with::<{ cudart_12::cudaError_cudaErrorInvalidValue }, ASKED>().allocate(ASKED);
    assert!(
        matches!(
            failed,
            Err(CudaAlgebraError::NativeCallFailed {
                operation: "cudaMalloc",
                status: cudart_12::cudaError_cudaErrorInvalidValue,
                ..
            })
        ),
        "another failure of {ASKED} bytes: {failed:?}"
    );
}

/// Libraries whose `cudaMalloc` fails with `STATUS` when asked for `ASKED`
/// bytes. Of their other functions, only `cudaGetErrorString` may be
/// called.
fn refusing_with<const STATUS: cudart_12::cudaError_t, const ASKED: usize>()
-> crate::libraries::LoadedLibraries {
    on_stand_ins(
        &StandInResolver::audited()
            .with("cudaMalloc", fail_to_allocate::<STATUS, ASKED> as *const ())
            .with("cudaGetErrorString", stand_in_cuda_message as *const ()),
    )
}

/// `cudaMalloc`, failing with `STATUS` when asked for `ASKED` bytes, and
/// with `cudaErrorInvalidValue` when asked for any other size.
unsafe extern "C" fn fail_to_allocate<const STATUS: cudart_12::cudaError_t, const ASKED: usize>(
    _allocation: *mut *mut c_void,
    bytes: usize,
) -> cudart_12::cudaError_t {
    if bytes == ASKED {
        STATUS
    } else {
        cudart_12::cudaError_cudaErrorInvalidValue
    }
}
