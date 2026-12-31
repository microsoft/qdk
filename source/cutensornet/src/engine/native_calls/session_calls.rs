// Copyright (c) Microsoft Corporation.
// Licensed under the MIT License.

//! The CUDA and cuTensorNet calls that open and close a session on a
//! device: select the device, and create, synchronize and release its
//! stream and its cuTensorNet handle.

use super::native_pointer;
use crate::engine::CudaAlgebraError;

/// The calls that select a CUDA device and own a session on it: CUDA's
/// device selection and stream, and cuTensorNet's handle.
///
/// An implementation is shared between threads. A handle it creates is
/// not: cuTensorNet asks that every call on a handle come from the thread
/// that created it, for the handle's whole life.
/// A caller selects the device before it creates an object or runs work
/// on one. It releases each object once, after its dependents (a handle's
/// descriptors and networks) and after the stream's work that uses it.
pub(crate) trait SessionCalls: Send + Sync {
    /// The number of CUDA devices the process sees (`cudaGetDeviceCount`),
    /// which a caller checks before it selects one.
    fn device_count(&self) -> Result<i32, CudaAlgebraError>;
    /// Makes device `ordinal` the calling thread's current device
    /// (`cudaSetDevice`), which every later call on this thread runs on.
    fn set_device(&self, ordinal: i32) -> Result<(), CudaAlgebraError>;
    /// A new non-blocking stream on the current device
    /// (`cudaStreamCreateWithFlags`), the queue the session's work runs in.
    fn create_stream(&self) -> Result<CudaStream, CudaAlgebraError>;
    /// Waits until the work queued on `stream` is done
    /// (`cudaStreamSynchronize`), so its results may be read and its
    /// buffers reused.
    fn synchronize_stream(&self, stream: CudaStream) -> Result<(), CudaAlgebraError>;
    /// Releases `stream` (`cudaStreamDestroy`), once, after its work.
    fn destroy_stream(&self, stream: CudaStream) -> Result<(), CudaAlgebraError>;
    /// A new cuTensorNet handle (`cutensornetCreate`), the context every
    /// cuTensorNet object of the session is created with.
    fn create_handle(&self) -> Result<CuTensorNetHandle, CudaAlgebraError>;
    /// Releases `handle` (`cutensornetDestroy`), once, as the last call
    /// with it: after every call on an object created with it. An object
    /// leaked by a failed release is never called again. cuTensorNet's API
    /// reference requires this order for `cutensornetDestroy`, and does not
    /// say whether it frees the objects leaked with the handle (linked in
    /// `docs/engine.md`).
    fn destroy_handle(&self, handle: CuTensorNetHandle) -> Result<(), CudaAlgebraError>;
}

native_pointer! {
    /// A CUDA stream (`cudaStream_t`): a queue of device work. A call
    /// queued on it returns at once; the device runs the queue in order,
    /// and the host waits for it only when it needs the results
    /// ([`synchronize_stream`](SessionCalls::synchronize_stream)).
    CudaStream
}

native_pointer! {
    /// A cuTensorNet handle (`cutensornetHandle_t`): the library's context,
    /// which every cuTensorNet object belongs to.
    CuTensorNetHandle
}
