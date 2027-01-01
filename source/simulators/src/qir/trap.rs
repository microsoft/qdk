// Copyright (c) Microsoft Corporation.
// Licensed under the MIT License.

//! What ends a context of a [`QirMachine`] before its program returns
//! ([`QirTrap`]). [`QirMachine::resume`] gives it, and a resumer's run
//! fails with it, naming the shot ([`QirResumeError::Trapped`]).

use std::fmt;

use crate::bytecode::AdaptiveProgram;

#[cfg(doc)]
use super::{QirFaults, QirMachine, QirProgram, QirResumeError};

/// What ends a context before its program returns. Faults found when the
/// [`QirProgram`] is built are [`QirFaults`].
///
/// A trap has one of two causes:
///
/// - The resumer's: outcomes that do not answer the batch
///   ([`MissingOutcome`](Self::MissingOutcome),
///   [`UnexpectedOutcome`](Self::UnexpectedOutcome)). The resumer has a bug.
/// - The program's: every other variant. A value building the program
///   leaves to the run is wrong: one held in a register (a qubit past the
///   program's, or the same qubit twice), or a divisor or a value read as a
///   bit, even a constant one (a zero divisor).
///
/// When an instruction has several faults, which one is reported is
/// unspecified.
///
/// A context that traps must not be resumed. It is left partway. After a
/// resumer's trap, the outcomes are taken up to the fault, and the batch
/// is kept. After any other, the context's position is where it last
/// stopped, but its registers, memory, batch and records hold what ran
/// since. A resume would not go on with the shot as it was.
///
/// Variants are added as checks are, hence `#[non_exhaustive]`.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum QirTrap {
    /// A quantum instruction acts on a qubit, held in a register, past the
    /// program's qubits.
    NoSuchQubit {
        instruction: usize,
        qubit: u64,
        qubits: u32,
    },
    /// A call on two qubits (a two-qubit gate or a joint measurement) whose
    /// two qubits, one or both held in registers, are the same.
    SameQubitTwice { instruction: usize, qubit: u32 },
    /// An instruction uses a result, held in a register, past the
    /// program's results.
    NoSuchResult {
        instruction: usize,
        result: u64,
        results: u32,
    },
    /// An integer division or remainder by zero. A floating-point one gives
    /// what IEEE 754 defines (an infinity, or NaN), as `run_shot` does.
    DivisionByZero { instruction: usize },
    /// A value other than 0 and 1 where a bit is read: a branch's or a
    /// select's condition, a bool recorded, or a result written.
    NotABit { instruction: usize, value: u64 },
    /// A load from an address past the context's memory.
    LoadPastMemory {
        instruction: usize,
        address: u64,
        words: usize,
    },
    /// A store to an address past the context's memory.
    StorePastMemory {
        instruction: usize,
        address: u64,
        words: usize,
    },
    /// The outcomes lack one for a result the batch writes. It names the
    /// first such result, in the batch's order.
    MissingOutcome { result: u32 },
    /// An outcome given for a result that no call of the batch writes, or
    /// given twice.
    UnexpectedOutcome { result: u32 },
}

impl QirTrap {
    /// The trap of a quantum call on the qubit `value`, past `bytecode`'s
    /// qubits, at the instruction `pc`.
    #[cold]
    pub(super) fn no_such_qubit(bytecode: &AdaptiveProgram<u64>, pc: usize, value: u64) -> QirTrap {
        QirTrap::NoSuchQubit {
            instruction: pc,
            qubit: value,
            qubits: bytecode.num_qubits,
        }
    }

    /// The trap of an instruction or a quantum call on the result `value`,
    /// past `bytecode`'s results, at the instruction `pc`.
    #[cold]
    pub(super) fn no_such_result(
        bytecode: &AdaptiveProgram<u64>,
        pc: usize,
        value: u64,
    ) -> QirTrap {
        QirTrap::NoSuchResult {
            instruction: pc,
            result: value,
            results: bytecode.num_results,
        }
    }
}

impl fmt::Display for QirTrap {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            QirTrap::NoSuchQubit {
                instruction,
                qubit,
                qubits,
            } => write!(
                f,
                "instruction {instruction}: qubit {qubit} does not exist (the \
                 program has {qubits})"
            ),
            QirTrap::SameQubitTwice { instruction, qubit } => write!(
                f,
                "instruction {instruction}: a call on two qubits is given \
                 qubit {qubit} twice"
            ),
            QirTrap::NoSuchResult {
                instruction,
                result,
                results,
            } => write!(
                f,
                "instruction {instruction}: result {result} does not exist \
                 (the program has {results})"
            ),
            QirTrap::DivisionByZero { instruction } => {
                write!(
                    f,
                    "instruction {instruction}: an integer division or \
                     remainder by zero"
                )
            }
            QirTrap::NotABit { instruction, value } => write!(
                f,
                "instruction {instruction}: {value} where a bit is read, \
                 neither 0 nor 1"
            ),
            QirTrap::LoadPastMemory {
                instruction,
                address,
                words,
            } => write!(
                f,
                "instruction {instruction}: a load from address {address}, \
                 past the {words} words of memory"
            ),
            QirTrap::StorePastMemory {
                instruction,
                address,
                words,
            } => write!(
                f,
                "instruction {instruction}: a store to address {address}, \
                 past the {words} words of memory"
            ),
            QirTrap::MissingOutcome { result } => {
                write!(
                    f,
                    "no outcome was given for result {result}, which the \
                     batch writes"
                )
            }
            QirTrap::UnexpectedOutcome { result } => write!(
                f,
                "an outcome was given for result {result}, which the batch \
                 does not write, or twice"
            ),
        }
    }
}

impl std::error::Error for QirTrap {}
