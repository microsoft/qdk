// Copyright (c) Microsoft Corporation.
// Licensed under the MIT License.

mod dynamic_memory_compute;
pub(crate) use dynamic_memory_compute::Stream;
mod lattice_surgery;
pub(super) mod psspc;
mod unmemory;

pub use dynamic_memory_compute::{ComputeCapacity, DynamicMemoryCompute, EvictionStrategy};
pub use lattice_surgery::LatticeSurgery;
pub use psspc::PSSPC;
pub use unmemory::Unmemory;

use crate::{Error, Trace};

pub trait TraceTransform {
    fn transform(&self, trace: &Trace) -> Result<Trace, Error>;
}
