// Copyright (c) Microsoft Corporation.
// Licensed under the MIT License.

//! The session the CUDA algebra's native work runs in: one CUDA device, one
//! CUDA stream on it, and one cuTensorNet handle.
//!
//! The algebra needs them before any native call. A CUDA stream is the
//! queue the device runs work in, in order. The algebra queues all its work
//! (its splits, QRs and contractions) on one stream, so the device runs it
//! in the order issued, and one synchronization waits for all of it. A
//! cuTensorNet handle is the library's context. Every native object (a
//! workspace descriptor, a tensor descriptor, a network) belongs to the
//! handle it was created on, and is released before it, unless a failed
//! release leaked it.
//!
//! `DeviceSession` selects the device, then creates the stream and the
//! handle, and releases them when dropped, the handle first, once it has
//! waited for the stream; a session that cannot wait leaks them. It is
//! `!Send`
//! (a `PhantomData<Rc<()>>`), so the algebra and its tensors are too:
//! cuTensorNet asks that every call on a handle come from the thread that
//! created it (`CudaAlgebra`'s doc gives the reasons). It makes its native
//! calls through `SessionCalls` (`native_calls/session_calls.rs`).

use crate::engine::cuda_algebra_error::{
    CudaAlgebraError, combine_execution_and_cleanup, first_failure, report_failed_release,
};
use crate::engine::native_calls::{
    NativeCalls,
    session_calls::{CuTensorNetHandle, CudaStream},
};
use std::{marker::PhantomData, rc::Rc, sync::Arc};

/// The CUDA algebra's stream and cuTensorNet handle on one device.
///
/// It holds the native calls, and with them the libraries, but no tensor or
/// buffer: the algebra and each of its tensors hold it, through their
/// shared `AlgebraSession`, so it is released after the last of them.
pub(super) struct DeviceSession {
    /// The native calls, which keep the libraries loaded.
    calls: Arc<dyn NativeCalls>,
    /// The device, which `bind_device` selects before device work.
    device_ordinal: i32,
    /// `None` only once released.
    stream: Option<CudaStream>,
    /// `None` only while `new` creates it, and once released.
    handle: Option<CuTensorNetHandle>,
    /// Keeps the session, and the handle's calls, on the thread that
    /// created the handle, as cuTensorNet asks.
    _bound_to_its_thread: PhantomData<Rc<()>>,
}

impl DeviceSession {
    /// Selects device `device_ordinal`, then creates the stream and the
    /// handle on it. A host with no such device is `NoDevice`, refused
    /// before any selection; a failed creation attempts to release what was
    /// created, as `release` does.
    pub(super) fn new(
        calls: Arc<dyn NativeCalls>,
        device_ordinal: i32,
    ) -> Result<Self, CudaAlgebraError> {
        let device_count = calls.device_count()?;
        if device_ordinal < 0 || device_ordinal >= device_count {
            return Err(CudaAlgebraError::NoDevice);
        }
        calls.set_device(device_ordinal)?;
        let stream = calls.create_stream()?;
        let mut session = Self {
            calls,
            device_ordinal,
            stream: Some(stream),
            handle: None,
            _bound_to_its_thread: PhantomData,
        };
        match session.calls.create_handle() {
            Ok(handle) => session.handle = Some(handle),
            Err(error) => {
                return combine_execution_and_cleanup(Err(error), session.release());
            }
        }
        Ok(session)
    }

    /// The native calls every step of the algebra goes through.
    pub(super) fn calls(&self) -> &dyn NativeCalls {
        self.calls.as_ref()
    }

    /// Selects the session's device on the calling thread, as the algebra
    /// does before its device work: CUDA's current device is per thread.
    pub(super) fn bind_device(&self) -> Result<(), CudaAlgebraError> {
        self.calls.set_device(self.device_ordinal)
    }

    /// The stream the algebra queues all its device work on.
    pub(super) fn stream(&self) -> CudaStream {
        self.stream
            .expect("a live session always owns its CUDA stream")
    }

    /// The cuTensorNet handle every native object of the algebra belongs
    /// to.
    pub(super) fn handle(&self) -> CuTensorNetHandle {
        self.handle
            .expect("a live session always owns its cuTensorNet handle")
    }

    /// Selects the device and waits for the stream, then destroys the
    /// handle, then the stream; both destroys are attempted and the first
    /// failure is returned. The handle's destroy is its last call
    /// (`SessionCalls::destroy_handle`): an object an earlier failed release
    /// leaked is never called again. A handle the library refuses to destroy
    /// is leaked, not retried.
    ///
    /// If the device cannot be selected, or the wait fails, the device may
    /// still run work on the stream with the handle's objects. The session
    /// then abandons them ([`abandon`](Self::abandon)) and returns that
    /// failure.
    fn release(&mut self) -> Result<(), CudaAlgebraError> {
        if self.stream.is_none() && self.handle.is_none() {
            return Ok(());
        }
        let waited = self.bind_device().and_then(|()| match self.stream {
            Some(stream) => self.calls.synchronize_stream(stream),
            None => Ok(()),
        });
        if let Err(error) = waited {
            self.abandon();
            return Err(error);
        }
        first_failure(
            [
                self.handle
                    .take()
                    .map(|handle| self.calls.destroy_handle(handle)),
                self.stream
                    .take()
                    .map(|stream| self.calls.destroy_stream(stream)),
            ]
            .into_iter()
            .flatten(),
        )
    }

    /// Leaks the stream and the handle, and keeps the libraries loaded for
    /// the rest of the process: the device may still run work that uses
    /// them, and no wait for it will come. The session then releases
    /// nothing.
    pub(super) fn abandon(&mut self) {
        let stream = self.stream.take();
        let handle = self.handle.take();
        if stream.is_some() || handle.is_some() {
            std::mem::forget(Arc::clone(&self.calls));
        }
    }
}

impl Drop for DeviceSession {
    fn drop(&mut self) {
        report_failed_release("the device session", self.release());
    }
}
