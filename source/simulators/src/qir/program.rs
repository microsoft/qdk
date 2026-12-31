// Copyright (c) Microsoft Corporation.
// Licensed under the MIT License.

//! A program the machine runs ([`QirProgram`]): a bytecode program of the
//! Adaptive Profile, built once and then run for every shot.
//!
//! Whoever runs a program's quantum calls must know, before any shot, how
//! many qubits the program needs. And the machine reads the bytecode's
//! indices unchecked, so they are checked once, when the program is built,
//! rather than in every shot.
//!
//! So building a program checks the bytecode, with every fault
//! (`program/check.rs`), prepares its quantum calls
//! (`program/prepared_quantum_calls.rs`), and learns the registers each
//! function writes (`program/written_registers.rs`), which a call saves; a
//! [`QirMachine`](super::QirMachine) then walks the bytecode itself.
//!
//! Today a program is built whole, so that every fault is reported before
//! any shot and the program is kept to run every shot. Checking and
//! preparing each instruction depends only on that instruction, so the
//! same steps could serve a program streamed just in time, as a
//! utility-scale base-profile program needs. Such a stream would be
//! checked as it arrives, without that promise. Learning the registers a
//! function writes needs all its blocks; until they arrive, its calls
//! could save every register, which is always correct.

mod check;
pub(super) mod prepared_quantum_calls;
#[cfg(test)]
mod tests;
pub(super) mod written_registers;

use std::ops::Range;
use std::sync::Arc;

use prepared_quantum_calls::PreparedQuantumCalls;
use written_registers::WrittenRegisters;

use super::fault::QirFaults;
use crate::bytecode::encoding::{OP_BRANCH, OP_JUMP, OP_SWITCH};
use crate::bytecode::{AdaptiveProgram, Instruction};

/// A bytecode program of the Adaptive Profile, checked when it is built,
/// whose quantum instructions are calls of the machine's QIR
/// instructions ([`QirCall`](super::QirCall)).
///
/// Building it refuses its bytecode's faults
/// ([`QirError`](super::QirError)), reporting them all ([`QirFaults`]);
/// [`new`](Self::new) says what is checked, and what is left to the run.
#[derive(Clone, Debug)]
pub struct QirProgram {
    /// The bytecode, which the machine walks; without the GPU's quantum
    /// op pool, which it does not read.
    bytecode: Arc<AdaptiveProgram<u64>>,
    /// The calls of its quantum instructions, prepared for the machine.
    prepared_quantum_calls: Arc<PreparedQuantumCalls>,
    /// The registers each of its functions writes, which the machine saves
    /// at each call of it and restores at its return.
    written_registers: Arc<WrittenRegisters>,
    /// Whether it records output (`RECORD_OUTPUT`); else a shot records
    /// every result at its end.
    records_output: bool,
}

impl QirProgram {
    /// Checks `bytecode` and prepares its quantum calls. It takes the
    /// bytecode, which it keeps and walks, so that building a program
    /// copies nothing; its quantum operations are dropped, since the
    /// prepared calls replace them.
    ///
    /// # Errors
    ///
    /// Every fault of `bytecode`, when it has any ([`QirFaults`]). Every
    /// instruction is checked, the untaken branches' too, and each operand
    /// as a run reads it. A value held in a register is known only during a
    /// run, so the run checks it, and traps on a wrong one
    /// ([`QirTrap`](super::QirTrap)). The run also checks a divisor and a
    /// value read as a bit, even a constant one: a shot that divides by
    /// zero, or reads a bit other than 0 or 1, traps there.
    pub fn new(bytecode: AdaptiveProgram<u64>) -> Result<Self, QirFaults> {
        let mut prepared_quantum_calls =
            PreparedQuantumCalls::with_capacity(bytecode.instructions.len());
        let checked = check::check(&bytecode, |call| prepared_quantum_calls.push(call))?;
        let prepared_quantum_calls = prepared_quantum_calls.finish();
        let written_registers = WrittenRegisters::new(
            &bytecode,
            &checked.function_calls.arguments,
            &checked.written_registers,
        );
        // The walk reads the prepared calls, never the quantum operation
        // table: building the program resolved each quantum instruction's
        // operation once (into its call, or for operands held in registers,
        // into what building its call at run time needs), so the program
        // keeps no second, unread form of it.
        let bytecode = AdaptiveProgram {
            quantum_ops: Vec::new(),
            ..bytecode
        };
        Ok(QirProgram {
            bytecode: Arc::new(bytecode),
            prepared_quantum_calls: Arc::new(prepared_quantum_calls),
            written_registers: Arc::new(written_registers),
            records_output: checked.records_output,
        })
    }

    /// Its qubits: those a shot's quantum state holds, which its calls
    /// name by their indices.
    #[must_use]
    pub fn qubits(&self) -> u32 {
        self.bytecode.num_qubits
    }

    pub(super) fn bytecode(&self) -> &AdaptiveProgram<u64> {
        &self.bytecode
    }

    pub(super) fn prepared_quantum_calls(&self) -> &PreparedQuantumCalls {
        &self.prepared_quantum_calls
    }

    pub(super) fn written_registers(&self) -> &WrittenRegisters {
        &self.written_registers
    }

    pub(super) fn records_output(&self) -> bool {
        self.records_output
    }
}

/// The blocks `terminator`, a block's last instruction, goes to: a jump's
/// target, a branch's two, a switch's default and cases (when its cases'
/// range is in its table), in that order. None for a return, or for an
/// instruction that is no terminator.
fn successors(bytecode: &AdaptiveProgram<u64>, terminator: &Instruction<u64>) -> Vec<u64> {
    match terminator.primary_opcode() {
        OP_JUMP => vec![terminator.dst],
        OP_BRANCH => vec![terminator.aux0, terminator.aux1],
        OP_SWITCH => {
            let mut targets = vec![terminator.aux0];
            let cases = bytecode.switch_cases.len();
            if let Some(cases) = table_range(cases, terminator.aux1, terminator.aux2) {
                let cases = &bytecode.switch_cases[cases];
                targets.extend(cases.iter().map(|case| case.target_block));
            }
            targets
        }
        _ => Vec::new(),
    }
}

/// The range of a side table of `len` entries from `offset` holding
/// `count` entries, when the table holds them.
fn table_range(len: usize, offset: u64, count: u64) -> Option<Range<usize>> {
    let offset = usize::try_from(offset).ok()?;
    let end = offset.checked_add(usize::try_from(count).ok()?)?;
    (end <= len).then_some(offset..end)
}
