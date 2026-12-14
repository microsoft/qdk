// Copyright (c) Microsoft Corporation.
// Licensed under the MIT License.

//! Action simulators: [`ActionBackend`]s that run the steps of qodec
//! actions on qubits, so a qodec runs without a backend written for its
//! bottom ISA.
//!
//! ```text
//!   │ Vec<Call>   bottom ISA       ▲ Result<Vec<BasicReadout>, String>
//!  ┌▼──────────────────────────────┴┐
//!  │ ActionTranslator               │  (qodec_runtime_pieces)
//!  └┬──────────────────────────────▲┘
//!   │ Vec<ActionOp>                │ Result<Vec<Option<bool>>, String>
//!  ┌▼──────────────────────────────┴┐
//!  │ an action simulator            │  (this module)
//!  └────────────────────────────────┘
//! ```
//!
//! | Simulator | State | Runs |
//! |---|---|---|
//! | [`StabilizerActionSimulator`] | a `paulimer` Clifford frame | Paulis, Cliffords, measurements, preparations, rotations by multiples of π/2 |
//! | [`FullStateActionSimulator`] | a state vector ([`cpu_full_state_simulator`](crate::cpu_full_state_simulator)) | all of that, and any rotation |
//! | [`GateActionSimulator`] | a noiseless [`Simulator`](crate::Simulator)'s | all of that, as QIR gates whose noise it samples from a noise configuration |
//!
//! The first two are noiseless, and lose no qubit. They prepare a
//! `stabilize` step's state the same way: they measure each Pauli, and flip a
//! `-1` outcome with a Pauli that anticommutes with that Pauli alone.
//!
//! [`ActionBackend`]: qodec_runtime_interface::ActionBackend

mod full_state;
mod gates;
mod paulis;
mod stabilizer;

pub use full_state::FullStateActionSimulator;
pub use gates::{CircuitRecorder, GateActionSimulator, RecordedCircuit, RecordedOp, without_noise};
pub use stabilizer::StabilizerActionSimulator;

#[cfg(test)]
mod tests;
