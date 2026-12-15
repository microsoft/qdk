// Copyright (c) Microsoft Corporation.
// Licensed under the MIT License.

//! Runs the programs the QDK compiles today, Adaptive Profile QIR programs,
//! on any quantum target: a machine runs their classical part, written once
//! for every target, and hands each batch of quantum calls to whoever
//! resumes it.
//!
//! Building a [`QirProgram`] checks its bytecode once. A [`QirMachine`]
//! runs a shot's [`QirShotContext`] to each batch of [`QirCall`]s, and a
//! [`QirResumer`] runs the batches. The model, and the type for each use,
//! are in `src/qir/README.md`; each type's doc gives its contract.
//!
//! The machine computes what the bytecode's reference interpreter
//! (`bytecode::runtime::run_shot`) computes: every shot records what
//! `run_shot` records, except in a few cases, each marked
//! `COMPATIBILITY NOTE` or `DISCUSS COMPATIBILITY`, with its reason, at
//! the check or the test of this crate that pins it.

mod call;
mod fault;
mod gate;
mod instruction;
mod machine;
mod operator_matrix;
mod outcome;
mod program;
mod quantum_instruction_encoding;
mod resumer;
mod trap;

pub use call::QirCall;
pub use fault::{QirError, QirFault, QirFaultSite, QirFaults, SideTable};
pub use gate::QirGate;
pub use instruction::QirInstruction;
pub use machine::{QirMachine, QirShotContext, QirStop};
pub use operator_matrix::OperatorMatrix;
pub use outcome::{QirOutcome, QirReadout};
pub use program::{QirProgram, TwoQubitGate};
pub use resumer::{QirResumeError, QirResumer, QirShotId, expect_ready};
pub use trap::QirTrap;

#[cfg(test)]
mod test_utils;
