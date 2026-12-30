// Copyright (c) Microsoft Corporation.
// Licensed under the MIT License.

//! `SessionCalls` on the loaded libraries, called on stand-in functions:
//! what `device_count` makes of the status `cudaGetDeviceCount` returns.

use crate::engine::cuda_algebra_error::CudaAlgebraError;
use crate::engine::native_calls::loaded_libraries::{
    on_stand_ins, stand_in_cuda_message, stand_in_cuda_text,
};
use crate::engine::native_calls::session_calls::SessionCalls;
use crate::libraries::{LoadedLibraries, cuda_runtime::cudart_12};
use crate::test_utils::stand_ins::StandInResolver;
use std::ffi::c_int;

/// A host with no usable GPU is diagnosed by what CUDA reports when it
/// counts the devices, so that a caller learns whether to look for a
/// device or a driver. The rows partition `cudaGetDeviceCount`'s outcomes:
/// - a count, of no device or of two;
/// - no device reported (`cudaErrorNoDevice`), which counts as 0, so the
///   session refuses it as `NoDevice`;
/// - CUDA that cannot count the devices: it could not initialize
///   (`cudaErrorInitializationError`), its driver is a stub
///   (`cudaErrorStubLibrary`), or older than the runtime
///   (`cudaErrorInsufficientDriver`);
/// - any other failure (`cudaErrorMemoryAllocation`), a failed native
///   call.
///
/// Each error carries CUDA's own text for its status
/// (`cudaGetErrorString`), which the stand-in words differently for each
/// status.
#[test]
fn a_host_without_a_usable_gpu_is_diagnosed_by_cudas_status() {
    use Diagnosis::{Count, FailedCall, UnusableDriver};
    let rows = [
        (
            "no device counted",
            count_devices::<0> as *const (),
            Count(0),
        ),
        (
            "two devices counted",
            count_devices::<2> as *const (),
            Count(2),
        ),
        (
            "no device reported",
            fail_to_count::<{ cudart_12::cudaError_cudaErrorNoDevice }> as *const (),
            Count(0),
        ),
        (
            "driver not initialized",
            fail_to_count::<{ cudart_12::cudaError_cudaErrorInitializationError }> as *const (),
            UnusableDriver(cudart_12::cudaError_cudaErrorInitializationError),
        ),
        (
            "stub driver",
            fail_to_count::<{ cudart_12::cudaError_cudaErrorStubLibrary }> as *const (),
            UnusableDriver(cudart_12::cudaError_cudaErrorStubLibrary),
        ),
        (
            "driver older than the runtime",
            fail_to_count::<{ cudart_12::cudaError_cudaErrorInsufficientDriver }> as *const (),
            UnusableDriver(cudart_12::cudaError_cudaErrorInsufficientDriver),
        ),
        (
            "another failure",
            fail_to_count::<{ cudart_12::cudaError_cudaErrorMemoryAllocation }> as *const (),
            FailedCall(cudart_12::cudaError_cudaErrorMemoryAllocation),
        ),
    ];
    for (case, count_function, expected) in rows {
        let reported = counting_with(count_function).device_count();
        assert_eq!(Diagnosis::of(&reported), expected, "{case}: {reported:?}");
        if let Some(status) = expected.status() {
            let text = stand_in_cuda_text(status)
                .to_str()
                .expect("the stand-in's texts are UTF-8");
            assert!(
                cuda_text_of(&reported).is_some_and(|message| message.contains(text)),
                "{case}: CUDA's text for the status: {reported:?}"
            );
        }
    }
}

/// The text CUDA gave a failed count, as `device_count` reported it.
fn cuda_text_of(reported: &Result<i32, CudaAlgebraError>) -> Option<&str> {
    match reported {
        Err(
            CudaAlgebraError::UnusableDriver { message, .. }
            | CudaAlgebraError::NativeCallFailed { message, .. },
        ) => Some(message),
        _ => None,
    }
}

/// What `device_count` reported, with only the parts the test checks.
#[derive(Debug, PartialEq)]
enum Diagnosis {
    Count(i32),
    UnusableDriver(u32),
    /// A failed `cudaGetDeviceCount`, with its status.
    FailedCall(u32),
    Other,
}

impl Diagnosis {
    /// The status of a failed count, whose error carries CUDA's text for
    /// it.
    fn status(&self) -> Option<u32> {
        match self {
            Self::UnusableDriver(status) | Self::FailedCall(status) => Some(*status),
            Self::Count(_) | Self::Other => None,
        }
    }

    fn of(reported: &Result<i32, CudaAlgebraError>) -> Self {
        match reported {
            Ok(count) => Self::Count(*count),
            Err(CudaAlgebraError::UnusableDriver { status, .. }) => Self::UnusableDriver(*status),
            Err(CudaAlgebraError::NativeCallFailed {
                component: "CUDA Runtime",
                operation: "cudaGetDeviceCount",
                status,
                ..
            }) => Self::FailedCall(*status),
            Err(_) => Self::Other,
        }
    }
}

/// Libraries whose `cudaGetDeviceCount` is `count_function`. Of their
/// other functions, only `cudaGetErrorString` may be called.
fn counting_with(count_function: *const ()) -> LoadedLibraries {
    on_stand_ins(
        &StandInResolver::audited()
            .with("cudaGetDeviceCount", count_function)
            .with("cudaGetErrorString", stand_in_cuda_message as *const ()),
    )
}

/// `cudaGetDeviceCount`, counting `N` devices.
unsafe extern "C" fn count_devices<const N: c_int>(count: *mut c_int) -> cudart_12::cudaError_t {
    // SAFETY: the caller passes a writable `int`, as CUDA's contract asks.
    unsafe { count.write(N) };
    cudart_12::cudaError_cudaSuccess
}

/// `cudaGetDeviceCount`, failing with `STATUS`.
unsafe extern "C" fn fail_to_count<const STATUS: cudart_12::cudaError_t>(
    _count: *mut c_int,
) -> cudart_12::cudaError_t {
    STATUS
}
