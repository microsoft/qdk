// Copyright (c) Microsoft Corporation.
// Licensed under the MIT License.

//! [`CudaAlgebraError`]: why a call of the CUDA algebra failed, the
//! algebra's `SiteAlgebra::Error`, which the engine on it wraps as
//! `CanonicalMpsError::Algebra`.
//!
//! Most of its failures are the device's or the libraries'; the rest are
//! the algebra's refusals of its caller's arguments (`ForeignTensor`,
//! `InvalidNativeCall`). The CUDA algebra (`cuda_algebra/`) and its native
//! calls (`native_calls/`) both make it, as does any other CUDA Runtime
//! call checked with `check_cuda`.
//!
//! When an operation and the cleanup after it both fail, both errors are
//! kept (`combine_execution_and_cleanup`), so a cleanup never hides the
//! cause. A cleanup attempts every independent release and returns the
//! first failure (`first_failure`). A release that depends on an earlier
//! step (a workspace destroyed before its memory is freed) is made only
//! once that step succeeded, and is leaked otherwise (`release_after`). A
//! failed release's object is leaked, never retried; a drop, which cannot
//! return an error, logs it (`report_failed_release`).

use thiserror::Error;

/// Why a native call, or the work that prepares it or reads its result,
/// failed.
#[derive(Debug, Error)]
pub enum CudaAlgebraError {
    /// No CUDA device is available: made by the device session's open,
    /// when the CUDA Runtime counts no device or reports none
    /// (`cudaErrorNoDevice`, status 100, which counts as 0).
    #[error("no CUDA-capable device is available")]
    NoDevice,

    /// CUDA cannot count the devices, for one of three statuses of
    /// `cudaGetDeviceCount`: CUDA (its driver and runtime) could not
    /// initialize (`cudaErrorInitializationError`, 3), the driver is a stub
    /// (`cudaErrorStubLibrary`, 34), or it is older than the runtime
    /// (`cudaErrorInsufficientDriver`, 35). `status` and `message` are
    /// CUDA's. Any other failed count is a `NativeCallFailed`. Made by the
    /// native calls of the loaded libraries.
    #[error("CUDA could not count the devices (status {status}): {message}")]
    UnusableDriver { status: u32, message: String },

    /// A CUDA Runtime or cuTensorNet call returned an error status: made by
    /// the native calls, and by any other CUDA Runtime call checked with
    /// `check_cuda`, from the status a library returned.
    #[error("{component} {operation} failed with status {status}: {message}")]
    NativeCallFailed {
        component: &'static str,
        operation: &'static str,
        status: u32,
        message: String,
    },

    /// A native call was about to be made with arguments that do not fit
    /// it: a defect of the code making it, or of a caller that broke a
    /// documented precondition. Made by the CUDA algebra, for a tensor
    /// shorter than its call reads, an extent of 0, or a gate split's
    /// cutoff not in `[0, 1)`; and by the native calls, for an empty buffer
    /// or a tensor whose extents and mode labels differ in number.
    #[error("a call was refused before reaching the CUDA device: {reason}")]
    InvalidNativeCall { reason: String },

    /// A native call succeeded but returned a null handle: made by the
    /// native calls of the loaded libraries.
    #[error("{operation} succeeded without returning a {resource}")]
    MissingNativeResource {
        operation: &'static str,
        resource: &'static str,
    },

    /// A size does not fit the native integer type: made by the CUDA
    /// algebra (a tensor's extents or element count, its scratch's sizes)
    /// and by the native calls (a buffer's bytes, a tensor's mode count or
    /// element count).
    #[error("{resource} size overflows the native address space")]
    ResourceSizeOverflow { resource: &'static str },

    /// The host's allocator refused the memory a native call asked for,
    /// such as a host slot of a workspace: `bytes`, as asked, before the
    /// slot's alignment padding, which the refused allocation included.
    /// Made by the CUDA algebra's scratch, as it grows.
    #[error("the host's allocator refused {bytes} bytes of memory")]
    HostAllocationFailed { bytes: usize },

    /// `cudaMalloc` could not allocate the `bytes` asked
    /// (`cudaErrorMemoryAllocation`); `message` is CUDA's text for it.
    /// Made by the native calls of the loaded libraries, for every device
    /// buffer: a tensor's, a call's intermediate's, a workspace slot's.
    #[error("cudaMalloc could not allocate {bytes} bytes: {message}")]
    DeviceAllocationFailed { bytes: usize, message: String },

    /// cuTensorNet asked for more workspace than the device's free memory,
    /// as CUDA reported it just before the allocation: `required` bytes,
    /// beyond the `maximum` CUDA reported free when the call grew its
    /// scratch. Made by the CUDA algebra's scratch, as it grows.
    #[error(
        "cuTensorNet's workspace for this call needs {required} bytes, more than the \
         {maximum} bytes CUDA reported free"
    )]
    WorkspaceLimitExceeded { required: usize, maximum: usize },

    /// A native call returned a value that cannot be used: a gate split's
    /// report out of range, or a workspace slot's negative size. Made by
    /// the CUDA algebra, which checks each such value before it uses it.
    #[error("cuTensorNet or the CUDA Runtime returned an unusable result: {reason}")]
    InvalidNativeResult { reason: String },

    /// A CUDA algebra was given a tensor another algebra made, which it
    /// refuses before any native call: made by the CUDA algebra.
    #[error(
        "a site tensor was made by another CUDA algebra (another GPU engine), whose \
         device work this one cannot wait for"
    )]
    ForeignTensor,

    /// CUDA failed during an earlier call, and again when the algebra
    /// waited for the device, so the device may still be using that call's
    /// memory: the algebra refuses every call until it is dropped. Made by
    /// the CUDA algebra's session, on every call after the failure.
    #[error("the CUDA algebra is unusable after an earlier failure: {reason}")]
    Poisoned { reason: String },

    /// An operation failed, and so did the cleanup after it; both errors are
    /// kept. Made by `combine_execution_and_cleanup`, wherever a cleanup
    /// follows an operation: in the CUDA algebra, the device session and the
    /// native calls.
    #[error("execution failed ({execution}); cleanup also failed ({cleanup})")]
    ExecutionAndCleanupFailed {
        execution: Box<Self>,
        cleanup: Box<Self>,
    },
}

/// `execution`'s result, unless `cleanup` failed: both failures are kept, so
/// a cleanup never hides the cause.
pub(crate) fn combine_execution_and_cleanup<T>(
    execution: Result<T, CudaAlgebraError>,
    cleanup: Result<(), CudaAlgebraError>,
) -> Result<T, CudaAlgebraError> {
    match (execution, cleanup) {
        (Ok(value), Ok(())) => Ok(value),
        (Err(error), Ok(())) | (Ok(_), Err(error)) => Err(error),
        (Err(execution), Err(cleanup)) => Err(CudaAlgebraError::ExecutionAndCleanupFailed {
            execution: Box::new(execution),
            cleanup: Box::new(cleanup),
        }),
    }
}

/// The first failure of `releases`, which are all attempted: a failed
/// release never skips the next. The object whose release failed is
/// leaked, never retried.
pub(crate) fn first_failure(
    releases: impl IntoIterator<Item = Result<(), CudaAlgebraError>>,
) -> Result<(), CudaAlgebraError> {
    releases.into_iter().fold(Ok(()), Result::and)
}

/// Releases `object` only if `step` succeeded; otherwise leaks it and
/// returns `step`'s failure. For a release that depends on an earlier
/// step: a descriptor or an info destroyed may still point into `object`,
/// and a device not bound would release it on another device. Leaking
/// forgets `object`, so its destructor never runs: a host buffer it owns
/// stays allocated too.
pub(crate) fn release_after<T>(
    step: Result<(), CudaAlgebraError>,
    object: T,
    release: impl FnOnce(T) -> Result<(), CudaAlgebraError>,
) -> Result<(), CudaAlgebraError> {
    match step {
        Ok(()) => release(object),
        Err(error) => {
            std::mem::forget(object);
            Err(error)
        }
    }
}

/// Logs a release that failed while dropping `what`, as a warning (the
/// `log` crate), since `Drop` cannot return an error. Such a failure is
/// CUDA's or cuTensorNet's: a GPU fault or reset, or the CUDA Runtime
/// unloading as the process exits.
pub(crate) fn report_failed_release(what: &str, released: Result<(), CudaAlgebraError>) {
    if let Err(error) = released {
        log::warn!("qdk_cutensornet: releasing {what} failed: {error}");
    }
}
