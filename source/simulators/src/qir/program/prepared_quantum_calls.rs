// Copyright (c) Microsoft Corporation.
// Licensed under the MIT License.

//! The quantum calls of a program, prepared when the program is built
//! ([`PreparedQuantumCalls`]): the calls whose operands are all constants
//! are built then, so that the machine running a context appends them to
//! its batch instead of building them on every shot.
//!
//! It exists because building each call from its bytecode instruction, on
//! every shot, is where a walk spends its time on a program with many
//! quantum instructions, and most of them have only constant operands. A
//! [`QirProgram`](super::QirProgram) prepares the calls; a [`QirMachine`]
//! appends a run of prebuilt ones as one slice.
//!
//! "Call" below means a call of a [`QirInstruction`], `readout_noise`
//! included. Each quantum instruction has a [`CallSource`], found by its
//! position.

#[cfg(test)]
mod tests;

use super::super::QirCall;
use super::super::QirInstruction;
#[cfg(doc)]
use super::super::QirMachine;
use super::super::quantum_instruction_encoding::{self, CallOperands};
use super::check::CheckedCall;

/// The prepared calls of a program's quantum instructions: where the
/// calls that each appends to a batch come from, and the prebuilt calls.
#[derive(Debug)]
pub(in crate::qir) struct PreparedQuantumCalls {
    /// For each instruction of the program, the index of its source in
    /// [`Self::sources`], or [`NONE`] for a classical one.
    at: Vec<u32>,
    /// The sources of the quantum instructions, in their order.
    sources: Vec<CallSource>,
    /// The calls of the instructions whose operands are all constants, in
    /// their order: a run of them is a slice.
    prebuilt: Vec<QirCall>,
    /// The first source, in [`Self::sources`], of the run of prebuilt
    /// instructions that the last instruction pushed belongs to, while
    /// that run may go on: no call of it writes a result yet.
    open_run: Option<usize>,
}

/// The index in [`PreparedQuantumCalls::at`] of a classical instruction.
const NONE: u32 = u32::MAX;

/// Where the calls that a quantum instruction appends to a batch come
/// from.
#[derive(Clone, Debug)]
pub(in crate::qir) enum CallSource {
    /// Its operands are all constants, so its call was built with the
    /// program. It appends the prebuilt calls from
    /// [`PreparedQuantumCalls::prebuilt`]`[first]` for the instructions
    /// from here to `end`: its own, then those of the prebuilt
    /// instructions after it in its run, as one slice. A run ends at its
    /// first call that writes a result, `result`. That call may have to
    /// start the next batch.
    Prebuilt {
        first: u32,
        end: u32,
        result: Option<u32>,
    },
    /// Some of its operands are held in registers, so its call is built
    /// when a context reaches it, from the registers' values
    /// ([`quantum_instruction_encoding::build`]): one call.
    BuiltFromRegisters(RegisterOperands),
}

/// A quantum instruction and its operands, some held in registers: what a
/// context builds its call from.
#[derive(Clone, Copy, Debug)]
pub(in crate::qir) struct RegisterOperands {
    pub(in crate::qir) instruction: QirInstruction,
    /// A real held in a register holds its bits.
    pub(in crate::qir) operands: CallOperands,
    /// Whether the instruction takes two qubits, which a context checks
    /// differ; known when the program is built, so no shot looks it up.
    pub(in crate::qir) has_two_qubits: bool,
}

impl PreparedQuantumCalls {
    /// The prepared calls of a program of `instructions` instructions,
    /// before any is pushed ([`push`](Self::push)).
    pub(super) fn with_capacity(instructions: usize) -> Self {
        PreparedQuantumCalls {
            at: Vec::with_capacity(instructions),
            sources: Vec::new(),
            prebuilt: Vec::new(),
            open_run: None,
        }
    }

    /// Prepares the next instruction of the program, which the check
    /// decoded as `call`: `None` for a classical one. A prebuilt call
    /// joins the open run, or opens one; any other instruction ends the
    /// open run, and so does a call that writes a result, after joining it.
    pub(super) fn push(&mut self, call: Option<&CheckedCall>) {
        let pc = self.at.len();
        let Some(call) = call else {
            self.end_run();
            self.at.push(NONE);
            return;
        };
        let source = self.source_of(pc, call);
        self.at.push(as_u32(self.sources.len()));
        match source {
            CallSource::Prebuilt { result, .. } => {
                self.open_run.get_or_insert(self.sources.len());
                self.sources.push(source);
                if result.is_some() {
                    self.end_run();
                }
            }
            CallSource::BuiltFromRegisters(_) => {
                self.end_run();
                self.sources.push(source);
            }
        }
    }

    /// The prepared calls, every instruction pushed. Ends the open run, if
    /// any.
    pub(super) fn finish(mut self) -> Self {
        // A checked program leaves none open: its last instruction is a
        // terminator, which is classical and so ends the run. A program
        // pushed in parts, as a stream would be, may end a part inside a
        // run, which this ends.
        self.end_run();
        self
    }

    /// The source of the quantum instruction at `pc`, `call` as the check
    /// decoded it, building its call when its operands are all constants.
    fn source_of(&mut self, pc: usize, call: &CheckedCall) -> CallSource {
        let CheckedCall {
            instruction,
            operands,
        } = *call;
        match operands.known() {
            Some(known) => {
                let first = as_u32(self.prebuilt.len());
                self.prebuilt
                    .push(quantum_instruction_encoding::build(instruction, known));
                CallSource::Prebuilt {
                    first,
                    end: as_u32(pc + 1),
                    result: operands.result.map(|_| known.2),
                }
            }
            None => CallSource::BuiltFromRegisters(RegisterOperands {
                instruction,
                operands,
                has_two_qubits: quantum_instruction_encoding::shape(instruction).has_two_qubits(),
            }),
        }
    }

    /// Ends the open run, if any: each of its instructions appends the
    /// calls from itself to the run's end, so that a context may run on
    /// from any of them. Its last instruction, the last source pushed,
    /// holds that end, and the result its call writes, if any.
    fn end_run(&mut self) {
        let Some(first) = self.open_run.take() else {
            return;
        };
        let Some(&CallSource::Prebuilt {
            end: run_end,
            result: run_result,
            ..
        }) = self.sources.last()
        else {
            unreachable!("an open run's last source is prebuilt");
        };
        for source in &mut self.sources[first..] {
            if let CallSource::Prebuilt { end, result, .. } = source {
                *end = run_end;
                *result = run_result;
            }
        }
    }

    fn index(&self, pc: usize) -> Option<usize> {
        let index = self.at[pc];
        (index != NONE).then_some(index as usize)
    }

    /// The source of the instruction at `pc`, if it is a quantum one.
    #[inline]
    pub(in crate::qir) fn source(&self, pc: usize) -> Option<&CallSource> {
        self.index(pc).map(|index| &self.sources[index])
    }

    /// The prebuilt calls that the instruction at `pc` appends, its
    /// source being `Prebuilt { first, end, .. }`.
    #[inline]
    pub(in crate::qir) fn prebuilt(&self, pc: usize, first: u32, end: u32) -> &[QirCall] {
        &self.prebuilt[first as usize..][..end as usize - pc]
    }
}

/// `len`, a position in the program or in a table of it, as held.
fn as_u32(len: usize) -> u32 {
    u32::try_from(len).expect("a program holds fewer than 2^32 instructions and table entries")
}
