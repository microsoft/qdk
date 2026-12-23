// Copyright (c) Microsoft Corporation.
// Licensed under the MIT License.

use miette::Diagnostic;
use thiserror::Error;

mod isa;
mod pareto;
pub use pareto::{
    ParetoFrontier as ParetoFrontier2D, ParetoFrontier3D, ParetoItem2D, ParetoItem3D,
};
mod result;
pub use isa::property_keys;
pub use isa::property_keys::{property_name, property_name_to_key};
pub use isa::{
    ConstraintBound, Encoding, ISA, ISARequirements, Instruction, InstructionConstraint, LockedISA,
    ProvenanceGraph, VariableArityFunction,
};
pub use result::{
    ErrorComposition, EstimationCollection, EstimationResult, FactoryResult, ResultSummary,
};
mod trace;
pub use trace::instruction_ids;
pub use trace::instruction_ids::instruction_name;
pub use trace::{
    Block, ComputeCapacity, DynamicMemoryCompute, EvictionStrategy, LatticeSurgery, PSSPC,
    Property, Trace, TraceTransform, Unmemory, WalkIterator, estimate_parallel,
    estimate_with_graph,
};
mod trace_builder;
pub use trace_builder::{
    StreamError, TraceBuilder, TraceEntry, stream_psspc, trace_call, trace_expr,
};
mod utils;
pub use utils::{binom_ppf, float_from_bits, float_to_bits};

/// A resource estimation error.
#[derive(Clone, Debug, Error, Diagnostic, PartialEq)]
pub enum Error {
    /// A trace count or layout requirement exceeds the supported range.
    #[error("trace count or layout requirement exceeds the supported range")]
    #[diagnostic(code("Qdk.Qre.TraceOverflow"))]
    TraceOverflow,
    /// Nested LRU loops did not settle within the bounded placement budget.
    #[error("nested LRU placement exceeded the warmup expansion limit")]
    #[diagnostic(code("Qdk.Qre.PlacementExpansionLimit"))]
    PlacementExpansionLimit,
    /// An executed gate references a qubit outside the declared trace.
    #[error("qubit {qubit} is outside the input trace width {width}")]
    #[diagnostic(code("Qdk.Qre.InvalidTraceQubit"))]
    InvalidTraceQubit { qubit: u64, width: u64 },
    /// The resource estimation exceeded the maximum allowed error.
    #[error("resource estimation exceeded the maximum allowed error: {actual_error} > {max_error}")]
    #[diagnostic(code("Qdk.Qre.MaximumErrorExceeded"))]
    MaximumErrorExceeded { actual_error: f64, max_error: f64 },
    /// Missing instruction in the ISA.
    #[error("requested instruction {0} not present in ISA")]
    #[diagnostic(code("Qdk.Qre.InstructionNotFound"))]
    InstructionNotFound(u64),
    /// Cannot extract space from instruction.
    #[error("cannot extract space from instruction {0} for fixed arity")]
    #[diagnostic(code("Qdk.Qre.CannotExtractSpace"))]
    CannotExtractSpace(u64),
    /// Cannot extract time from instruction.
    #[error("cannot extract time from instruction {0} for fixed arity")]
    #[diagnostic(code("Qdk.Qre.CannotExtractTime"))]
    CannotExtractTime(u64),
    /// Cannot extract error rate from instruction.
    #[error("cannot extract error rate from instruction {0} for fixed arity")]
    #[diagnostic(code("Qdk.Qre.CannotExtractErrorRate"))]
    CannotExtractErrorRate(u64),
    /// Factory time exceeds algorithm runtime
    #[error(
        "factory instruction {id} time {factory_time} exceeds algorithm runtime {algorithm_runtime}"
    )]
    #[diagnostic(code("Qdk.Qre.FactoryTimeExceedsAlgorithmRuntime"))]
    FactoryTimeExceedsAlgorithmRuntime {
        id: u64,
        factory_time: u64,
        algorithm_runtime: u64,
    },
    /// Unsupported instruction in trace transformation
    #[error("unsupported instruction {} in trace transformation '{name}'", instruction_name(*id).unwrap_or(&id.to_string()))]
    #[diagnostic(code("Qdk.Qre.UnsupportedInstruction"))]
    UnsupportedInstruction { id: u64, name: &'static str },
    /// Compute capacity must be at least 1.
    #[error("compute capacity must be at least 1")]
    #[diagnostic(code("Qdk.Qre.ZeroComputeCapacity"))]
    ZeroComputeCapacity,
    /// Gate arity exceeds compute capacity.
    #[error("gate {} requires {arity} distinct qubits but compute capacity is {capacity}", instruction_name(*id).unwrap_or(&id.to_string()))]
    #[diagnostic(code("Qdk.Qre.GateArityExceedsCapacity"))]
    GateArityExceedsCapacity { id: u64, arity: u64, capacity: u64 },
}
