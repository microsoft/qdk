// Copyright (c) Microsoft Corporation.
// Licensed under the MIT License.

//! [`Scratch`]: the memory a [`CudaAlgebra`](super::CudaAlgebra) lends
//! cuTensorNet, in the four slots of its one workspace descriptor.
//!
//! Each tensor call (a gate split, a QR, a contraction), once its
//! workspace is sized for it, asks for memory in some of the four slots:
//! device or host, scratch or cache. The algebra holds one buffer per slot
//! and lends it to every call. It grows a buffer when a call asks for more
//! and never shrinks it, so at rest it holds its largest call's memory. A
//! grown buffer is lent before the smaller is freed, so the descriptor
//! never holds freed memory.
//!
//! - A device growth that asks more than the device's free memory, as CUDA
//!   reports it just before, is refused without allocating. Other memory
//!   users may still take that memory first; an allocation `cudaMalloc`
//!   then cannot make fails the call.
//! - A host growth that the host's allocator refuses fails the call.
//! - A slot a call asks no memory for keeps what it was lent: cuTensorNet
//!   refuses a slot lent a pointer and 0 bytes (status 7 on the A100).
//! - A slot that asks for a negative size fails the call before its tensor
//!   work runs, as a result the library may not give.

#[cfg(test)]
mod tests;

use super::device_session::DeviceSession;
use crate::engine::cuda_algebra_error::{CudaAlgebraError, first_failure};
use crate::engine::native_calls::{
    NativeCalls,
    memory_calls::{DeviceBuffer, WorkspaceDescriptor, WorkspaceMemory, WorkspaceSlot},
    session_calls::CuTensorNetHandle,
};

/// The alignment, in bytes, of the host memory lent to a workspace, the
/// alignment cuTensorNet's own allocations have.
const HOST_ALIGNMENT: usize = 256;

/// The bytes a host slot holds beyond what it lends: the most it may skip
/// to reach a `HOST_ALIGNMENT`-aligned byte, when its memory starts one
/// byte past one.
const HOST_PADDING: usize = HOST_ALIGNMENT - 1;

/// The memory of a workspace descriptor's four slots, each grown on
/// demand.
#[derive(Default)]
pub(super) struct Scratch {
    /// The device scratch and the device cache: a buffer and its bytes.
    device: [Option<(DeviceBuffer, usize)>; 2],
    /// The host scratch and the host cache, each `HOST_PADDING` bytes
    /// larger than what it lends, to align it.
    host: [Vec<u8>; 2],
    /// Per device slot, the buffers it held before a lend that failed: the
    /// descriptor may still hold them. Freed once a later lend of that
    /// slot succeeds, or at release.
    detached: [Vec<DeviceBuffer>; 2],
    /// Per host slot, the memory it held before a lend that failed, kept
    /// the same way: dropped once a later lend of that slot succeeds, or
    /// with the scratch.
    detached_host: [Vec<Vec<u8>>; 2],
}

impl Scratch {
    /// Lends `workspace`, sized for one call, the memory each of its slots
    /// asks for, first growing the slot's buffer if it is smaller.
    ///
    /// No device work may be pending: a growth frees the smaller buffer.
    pub(super) fn lend(
        &mut self,
        device_session: &DeviceSession,
        workspace: WorkspaceDescriptor,
    ) -> Result<(), CudaAlgebraError> {
        let (calls, handle) = (device_session.calls(), device_session.handle());
        for (index, slot) in [WorkspaceSlot::DeviceScratch, WorkspaceSlot::DeviceCache]
            .into_iter()
            .enumerate()
        {
            if let Some(bytes) = asked(calls, handle, workspace, slot)? {
                self.lend_device(index, bytes, device_session, workspace, slot)?;
            }
        }
        for (index, slot) in [WorkspaceSlot::HostScratch, WorkspaceSlot::HostCache]
            .into_iter()
            .enumerate()
        {
            if let Some(bytes) = asked(calls, handle, workspace, slot)? {
                self.lend_host(index, bytes, device_session, workspace, slot)?;
            }
        }
        Ok(())
    }

    /// The device buffers the scratch holds, lent or detached.
    pub(super) fn device_buffers(&self) -> impl Iterator<Item = DeviceBuffer> + '_ {
        let held = self.device.iter().flatten().map(|&(buffer, _)| buffer);
        held.chain(self.detached.iter().flatten().copied())
    }

    /// Frees every device buffer, once the descriptor that held them is
    /// destroyed; attempts every free and returns the first failure.
    pub(super) fn release(&mut self, calls: &dyn NativeCalls) -> Result<(), CudaAlgebraError> {
        let held = self.device.iter_mut().filter_map(Option::take);
        let buffers: Vec<DeviceBuffer> = held
            .map(|(buffer, _)| buffer)
            .chain(self.detached.iter_mut().flat_map(|slot| slot.drain(..)))
            .collect();
        first_failure(buffers.into_iter().map(|buffer| calls.free(buffer)))
    }

    /// Lends device slot `slot`, of index `index`, `bytes`, growing its
    /// buffer first if it is smaller.
    ///
    /// ```text
    ///  before:  slot → old            old: smaller than `bytes`
    ///  1        allocate new          refused beyond the free memory
    ///  2        slot → new            lent before old is freed
    ///  3        free old              a failed lend keeps old, detached,
    ///                                 until a lend of the slot succeeds
    /// ```
    fn lend_device(
        &mut self,
        index: usize,
        bytes: usize,
        device_session: &DeviceSession,
        workspace: WorkspaceDescriptor,
        slot: WorkspaceSlot,
    ) -> Result<(), CudaAlgebraError> {
        let (calls, handle) = (device_session.calls(), device_session.handle());
        let held = self.device[index].map_or(0, |(_, size)| size);
        if bytes <= held {
            let (buffer, size) = self.device[index].expect("a slot holding bytes has a buffer");
            calls.set_workspace(handle, workspace, slot, buffer.into(), size_i64(size)?)?;
            return self.free_detached(index, calls);
        }
        let (free, _) = calls.memory_info()?;
        if bytes > free {
            return Err(CudaAlgebraError::WorkspaceLimitExceeded {
                required: bytes,
                maximum: free,
            });
        }
        let grown = calls.allocate(bytes)?;
        let previous = self.device[index].replace((grown, bytes));
        if let Some((old, _)) = previous {
            self.detached[index].push(old);
        }
        size_i64(bytes)
            .and_then(|size| calls.set_workspace(handle, workspace, slot, grown.into(), size))?;
        self.free_detached(index, calls)
    }

    /// Frees the buffers device slot `index` held before its last lend,
    /// once that lend succeeded: the descriptor now holds another, and no
    /// device work is pending.
    fn free_detached(
        &mut self,
        index: usize,
        calls: &dyn NativeCalls,
    ) -> Result<(), CudaAlgebraError> {
        first_failure(
            self.detached[index]
                .drain(..)
                .map(|buffer| calls.free(buffer)),
        )
    }

    /// Lends host slot `slot`, of index `index`, `bytes`, growing its
    /// memory first if it is smaller. The memory holds `HOST_PADDING` bytes
    /// more, so that `bytes` remain from its first aligned byte.
    fn lend_host(
        &mut self,
        index: usize,
        bytes: usize,
        device_session: &DeviceSession,
        workspace: WorkspaceDescriptor,
        slot: WorkspaceSlot,
    ) -> Result<(), CudaAlgebraError> {
        let (calls, handle) = (device_session.calls(), device_session.handle());
        let padded =
            bytes
                .checked_add(HOST_PADDING)
                .ok_or(CudaAlgebraError::ResourceSizeOverflow {
                    resource: "host workspace",
                })?;
        let held = &mut self.host[index];
        if held.len() < padded {
            // As for a device buffer, the smaller memory is dropped only
            // once the descriptor holds the larger, and a failed lend keeps
            // both. Moving a `Vec` leaves its memory in place.
            let mut grown =
                host_memory(padded).ok_or(CudaAlgebraError::HostAllocationFailed { bytes })?;
            let lent = lend_aligned(calls, handle, workspace, slot, &mut grown);
            let previous = std::mem::replace(held, grown);
            self.detached_host[index].push(previous);
            lent?;
        } else {
            lend_aligned(calls, handle, workspace, slot, held)?;
        }
        // The descriptor now holds the slot's current memory.
        self.detached_host[index].clear();
        Ok(())
    }
}

/// The bytes `slot` of `workspace` asks for, or `None` if it asks for
/// none; a negative size is an `InvalidNativeResult`.
fn asked(
    calls: &dyn NativeCalls,
    handle: CuTensorNetHandle,
    workspace: WorkspaceDescriptor,
    slot: WorkspaceSlot,
) -> Result<Option<usize>, CudaAlgebraError> {
    let bytes = calls.workspace_size(handle, workspace, slot)?;
    if bytes < 0 {
        return Err(CudaAlgebraError::InvalidNativeResult {
            reason: format!("the workspace's {slot:?} slot asks for {bytes} bytes"),
        });
    }
    if bytes == 0 {
        return Ok(None);
    }
    usize::try_from(bytes)
        .map(Some)
        .map_err(|_| CudaAlgebraError::ResourceSizeOverflow {
            resource: "workspace",
        })
}

/// `bytes` zeroed bytes of host memory, or `None` if the allocator refuses
/// them (a `Vec` holds at most `isize::MAX` bytes). `None` lets the call's
/// cleanup run, where `vec!` would abort. Under over-committed memory or a
/// memory cap, the process may still end once `resize` writes the pages.
/// It writes every byte, where `vec!` lets the system zero them on first
/// use: a cost only a large host slot shows.
fn host_memory(bytes: usize) -> Option<Vec<u8>> {
    let mut memory = Vec::new();
    memory.try_reserve_exact(bytes).ok()?;
    memory.resize(bytes, 0);
    Some(memory)
}

/// Lends host slot `slot` of `workspace` `memory`, from its first
/// `HOST_ALIGNMENT`-aligned byte.
fn lend_aligned(
    calls: &dyn NativeCalls,
    handle: CuTensorNetHandle,
    workspace: WorkspaceDescriptor,
    slot: WorkspaceSlot,
    memory: &mut [u8],
) -> Result<(), CudaAlgebraError> {
    let offset = memory.as_ptr().align_offset(HOST_ALIGNMENT);
    let lent = size_i64(memory.len() - offset)?;
    let aligned = WorkspaceMemory::on_host(&mut memory[offset..]);
    calls.set_workspace(handle, workspace, slot, aligned, lent)
}

/// `bytes` as the `i64` cuTensorNet takes for a size, refused if it does
/// not fit.
fn size_i64(bytes: usize) -> Result<i64, CudaAlgebraError> {
    i64::try_from(bytes).map_err(|_| CudaAlgebraError::ResourceSizeOverflow {
        resource: "workspace",
    })
}
