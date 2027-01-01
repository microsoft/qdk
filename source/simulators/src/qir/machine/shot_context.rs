// Copyright (c) Microsoft Corporation.
// Licensed under the MIT License.

//! The state of one shot's run of a [`QirMachine`]'s program
//! ([`QirShotContext`]), and what the walk asks of it: its operands, and
//! the steps that change it. Each function call under way is a [`Frame`].

use super::super::program::prepared_quantum_calls::RegisterOperands;
use super::super::program::written_registers::WrittenRegisters;
use super::super::quantum_instruction_encoding::{self, CallOperand, Register};
use super::super::{QirCall, QirOutcome, QirReadout, QirTrap};
use super::block_start;
use super::classical_ops::{bit, signed};
#[cfg(doc)]
use super::{QirMachine, QirStop};
use crate::bytecode::encoding::{
    FLAG_AUX0_IMM, FLAG_AUX1_IMM, FLAG_SRC0_IMM, FLAG_SRC1_IMM, RECORD_BOOL, RECORD_DOUBLE,
    RECORD_INT, RECORD_RESULT, VOID_RETURN,
};
use crate::bytecode::{AdaptiveProgram, Instruction};
use crate::{MeasurementResult, OutputRecord};
use std::ops::ControlFlow;

/// The state of one shot's run of a [`QirMachine`]'s program, between two
/// stops: where it is, its registers, memory and function calls under way, the
/// results it has, the batch it awaits outcomes for, and what it recorded.
/// It is plain data: a clone runs on as the original would, from the same
/// outcomes, and a context may move to another thread.
#[derive(Clone, Debug)]
pub struct QirShotContext {
    /// The instruction the context runs on from.
    pub(super) pc: usize,
    /// The block it runs in, for the `PHI`s of the block a jump, a branch
    /// or a switch goes to next.
    pub(super) block: u64,
    /// The block the last jump, branch or switch came from, for the
    /// `PHI`s; 0 before any, which no `PHI` reads: building refuses one in
    /// an entry block.
    pub(super) previous_block: u64,
    /// The register file: the program's registers.
    pub(super) registers: Vec<u64>,
    /// The function calls under way, the innermost last.
    pub(super) frames: Vec<Frame>,
    /// The registers each function call under way saved, as the call found
    /// them, a frame's after its caller's: one stack for all, so that a call
    /// allocates nothing once the stack has grown to its depth. A call
    /// saves only the registers its function writes
    /// ([`WrittenRegisters`]).
    pub(super) saved: Vec<u64>,
    /// The memory, in words: the program's constant data, then the
    /// `ALLOCA`s of the function calls under way.
    pub(super) memory: Vec<u64>,
    /// Each result, as the outcomes and `WRITE_RESULT` gave it; `Zero`
    /// before any.
    pub(super) results: Vec<QirReadout>,
    /// Whether a quantum call of the batch writes each result.
    pub(super) pending: Vec<bool>,
    /// The quantum calls of the batch, which [`QirStop::Batch`] lends;
    /// cleared once their outcomes are taken.
    pub(super) batch: Vec<QirCall>,
    /// The results the batch's quantum calls write, in their order.
    pub(super) batch_results: Vec<u32>,
    /// What the shot recorded, which [`QirStop::Ended`] lends; at the end,
    /// every result when the program records nothing.
    pub(super) records: Vec<OutputRecord>,
}

/// A function call under way. The registers its function writes are on
/// the context's `saved` stack, as the call found them. It does not save
/// the last edge, which `run_shot` restores on return: no `PHI` could read
/// it before the next edge sets it, since the check refused a `CALL`
/// before a `PHI` in its block.
#[derive(Clone, Copy, Debug)]
pub(super) struct Frame {
    /// The function called, by its index in the function table.
    pub(super) function: u32,
    /// The instruction after the call.
    pub(super) return_pc: u32,
    /// The block of the call, which the context runs in again on return.
    pub(super) caller_block: u64,
    /// The register the function's value is written to.
    pub(super) keep: Option<Register>,
    /// The words of memory at the call: the function's `ALLOCA`s are past
    /// them, and freed at its return.
    pub(super) memory: usize,
}

impl QirShotContext {
    /// The value of an operand field: `word` itself when `instruction`'s
    /// `flag` makes it a constant, else the register `word`'s.
    #[inline]
    #[allow(clippy::cast_possible_truncation)]
    pub(super) fn operand(&self, instruction: &Instruction<u64>, flag: u64, word: u64) -> u64 {
        if instruction.opcode & flag != 0 {
            word
        } else {
            self.registers[word as usize]
        }
    }

    #[inline]
    pub(super) fn src0(&self, instruction: &Instruction<u64>) -> u64 {
        self.operand(instruction, FLAG_SRC0_IMM, instruction.src0)
    }

    #[inline]
    pub(super) fn src1(&self, instruction: &Instruction<u64>) -> u64 {
        self.operand(instruction, FLAG_SRC1_IMM, instruction.src1)
    }

    #[inline]
    pub(super) fn aux0(&self, instruction: &Instruction<u64>) -> u64 {
        self.operand(instruction, FLAG_AUX0_IMM, instruction.aux0)
    }

    #[inline]
    pub(super) fn aux1(&self, instruction: &Instruction<u64>) -> u64 {
        self.operand(instruction, FLAG_AUX1_IMM, instruction.aux1)
    }

    pub(super) fn set(&mut self, register: Register, value: u64) {
        self.registers[register as usize] = value;
    }

    /// Whether a call of the batch writes `result`.
    pub(super) fn is_pending(&self, result: u64) -> bool {
        usize::try_from(result)
            .ok()
            .and_then(|index| self.pending.get(index))
            .is_some_and(|pending| *pending)
    }

    /// Marks `result` as written by a call of the batch, and returns
    /// `true`; or returns `false`, marking nothing, when a call of the batch
    /// writes it already. The call that writes it again then starts the next
    /// batch, so that a batch has at most one outcome per result.
    #[inline]
    pub(super) fn mark_pending(&mut self, result: u32) -> bool {
        let pending = &mut self.pending[result as usize];
        if *pending {
            return false;
        }
        *pending = true;
        self.batch_results.push(result);
        true
    }

    /// The value of `result`, for the instruction at `pc` that uses it, or
    /// its trap past the program's results.
    pub(super) fn result(
        &self,
        bytecode: &AdaptiveProgram<u64>,
        pc: usize,
        result: u64,
    ) -> Result<MeasurementResult, QirTrap> {
        let index = program_result(bytecode, pc, result)? as usize;
        Ok(measurement(self.results[index]))
    }

    /// Takes the outcomes of the batch, which then ends.
    pub(super) fn take_outcomes(&mut self, outcomes: &[QirOutcome]) -> Result<(), QirTrap> {
        for outcome in outcomes {
            let result = outcome.result;
            let pending = self
                .pending
                .get_mut(result as usize)
                .filter(|pending| **pending)
                .ok_or(QirTrap::UnexpectedOutcome { result })?;
            *pending = false;
            self.results[result as usize] = outcome.value;
        }
        if let Some(result) = self
            .batch_results
            .iter()
            .find(|result| self.pending[**result as usize])
        {
            return Err(QirTrap::MissingOutcome { result: *result });
        }
        self.batch.clear();
        self.batch_results.clear();
        Ok(())
    }

    /// Goes to `block` from the block it runs in, and gives the
    /// block's first instruction: its `PHI`s run as instructions.
    pub(super) fn enter(&mut self, bytecode: &AdaptiveProgram<u64>, block: u64) -> usize {
        self.previous_block = self.block;
        self.block = block;
        block_start(bytecode, block)
    }

    /// Calls the function of the `CALL` `instruction` at `pc`, and gives the
    /// function's first instruction. The function runs on the same register
    /// file: the call's frame keeps where to return, and the registers the
    /// function writes (`written`) are saved until then.
    // The check refused every table index and register past the program's.
    #[allow(clippy::cast_possible_truncation)]
    pub(super) fn call_function(
        &mut self,
        bytecode: &AdaptiveProgram<u64>,
        written: &WrittenRegisters,
        instruction: &Instruction<u64>,
        pc: usize,
    ) -> usize {
        let index = instruction.aux0 as usize;
        let function = &bytecode.function_table[index];
        self.frames.push(Frame {
            function: instruction.aux0 as u32,
            return_pc: next(pc),
            caller_block: self.block,
            keep: (instruction.dst != VOID_RETURN).then_some(instruction.dst as Register),
            memory: self.memory.len(),
        });
        self.saved
            .extend_from_slice(&self.registers[written.of(index)]);
        let arguments =
            &bytecode.call_args[instruction.aux2 as usize..][..instruction.aux1 as usize];
        let first_parameter = function.param_base_reg as usize;
        match arguments {
            // A call with none names no parameter register, whatever the
            // base, which may be past every register.
            [] => {}
            // A lone argument is read before its parameter is written.
            [argument] => self.registers[first_parameter] = self.registers[*argument as usize],
            _ => self.pass_arguments(arguments, first_parameter),
        }
        self.block = function.entry_block_id;
        block_start(bytecode, function.entry_block_id)
    }

    /// Copies the values of the registers `arguments` into the parameter
    /// registers from `first_parameter` on. Every argument is read before
    /// any parameter is written, so that each parameter takes its
    /// argument's value at the call, though it may be an argument of a
    /// later one. The values wait on top of the saved registers, which then
    /// drop them.
    // The check refused every argument and parameter register past the
    // program's.
    #[allow(clippy::cast_possible_truncation)]
    fn pass_arguments(&mut self, arguments: &[u64], first_parameter: usize) {
        let values = self.saved.len();
        self.saved.extend(
            arguments
                .iter()
                .map(|argument| self.registers[*argument as usize]),
        );
        let parameters = first_parameter..first_parameter + arguments.len();
        self.registers[parameters].copy_from_slice(&self.saved[values..]);
        self.saved.truncate(values);
    }

    /// Returns from the innermost function call, at its `CALL_RETURN`
    /// `instruction`, and gives the instruction after the call. The
    /// registers its function writes (`written`) come back as the call
    /// found them, so the caller has every register back; then the
    /// function's value is in the register the call keeps it in, if any,
    /// and the function's `ALLOCA`s are freed.
    pub(super) fn return_from_function(
        &mut self,
        written: &WrittenRegisters,
        instruction: &Instruction<u64>,
    ) -> usize {
        let frame = self
            .frames
            .pop()
            .expect("the check refused a return reached with no call");
        // Read from the function's registers, before the caller's come back.
        let kept = frame.keep.map(|keep| (keep, self.src0(instruction)));
        let span = written.of(frame.function as usize);
        let saved = self.saved.len() - span.len();
        self.registers[span].copy_from_slice(&self.saved[saved..]);
        self.saved.truncate(saved);
        self.memory.truncate(frame.memory);
        if let Some((keep, value)) = kept {
            self.set(keep, value);
        }
        self.block = frame.caller_block;
        frame.return_pc as usize
    }

    /// The result the call of `operands` writes, its register read, if it
    /// writes one.
    pub(super) fn written(&self, operands: &RegisterOperands) -> Option<u64> {
        Some(match operands.operands.result? {
            CallOperand::Known(result) => u64::from(result),
            CallOperand::InRegister(register) => self.registers[register as usize],
        })
    }

    /// The call of `operands`, their registers read, at the instruction
    /// `pc`.
    #[inline]
    pub(super) fn call(
        &self,
        bytecode: &AdaptiveProgram<u64>,
        pc: usize,
        call: &RegisterOperands,
    ) -> Result<QirCall, QirTrap> {
        let operands = &call.operands;
        let mut qubits = [0; 2];
        for (qubit, operand) in qubits.iter_mut().zip(operands.qubits) {
            *qubit = match operand {
                CallOperand::Known(qubit) => qubit,
                CallOperand::InRegister(register) => {
                    program_qubit(bytecode, pc, self.registers[register as usize])?
                }
            };
        }
        // Two constant qubits were checked when the program was built.
        if call.has_two_qubits && qubits[0] == qubits[1] {
            return Err(QirTrap::SameQubitTwice {
                instruction: pc,
                qubit: qubits[0],
            });
        }
        let reals = operands.reals.map(|operand| match operand {
            CallOperand::Known(real) => real,
            CallOperand::InRegister(register) => f64::from_bits(self.registers[register as usize]),
        });
        // Zero for a call that writes no result: `build` does not read it.
        let result = match operands.result {
            None => 0,
            Some(CallOperand::Known(result)) => result,
            Some(CallOperand::InRegister(register)) => {
                program_result(bytecode, pc, self.registers[register as usize])?
            }
        };
        Ok(quantum_instruction_encoding::build(
            call.instruction,
            (qubits, reals, result),
        ))
    }

    /// Grows the memory to at least `end` words, new ones zero; an `end`
    /// that is no `usize` asks for every address, which panics.
    pub(super) fn grow_memory(&mut self, end: u64) {
        let end = usize::try_from(end).unwrap_or(usize::MAX);
        if end > self.memory.len() {
            self.memory.resize(end, 0);
        }
    }

    /// The word at `address` of the memory, for the `LOAD` at `pc`, or its
    /// trap past the memory.
    pub(super) fn load(&self, address: u64, pc: usize) -> Result<u64, QirTrap> {
        usize::try_from(address)
            .ok()
            .and_then(|index| self.memory.get(index))
            .copied()
            .ok_or(QirTrap::LoadPastMemory {
                instruction: pc,
                address,
                words: self.memory.len(),
            })
    }

    /// Writes `value` to the word at `address` of the memory, for the
    /// `STORE` at `pc`. A store past the memory traps, writing nothing, as a
    /// load does. `run_shot` grows the memory instead (the test's
    /// COMPATIBILITY NOTE says why not). The GPU shader also stops a shot
    /// there.
    pub(super) fn store(&mut self, address: u64, value: u64, pc: usize) -> Result<(), QirTrap> {
        let words = self.memory.len();
        let word = usize::try_from(address)
            .ok()
            .and_then(|index| self.memory.get_mut(index))
            .ok_or(QirTrap::StorePastMemory {
                instruction: pc,
                address,
                words,
            })?;
        *word = value;
        Ok(())
    }

    /// Writes the bit of the `WRITE_RESULT` `instruction` at `pc` to its
    /// result; or `Break`s, writing nothing, when a call of the batch writes
    /// the result, whose outcome then comes first.
    pub(super) fn write_result(
        &mut self,
        bytecode: &AdaptiveProgram<u64>,
        instruction: &Instruction<u64>,
        pc: usize,
    ) -> Result<ControlFlow<()>, QirTrap> {
        let result = self.src1(instruction);
        // Before the value's check, so that the stop comes before the trap,
        // as for a call.
        if self.is_pending(result) {
            return Ok(ControlFlow::Break(()));
        }
        // The value is checked before the result, as `run_shot` does, but
        // which fault is reported is not promised (see `QirTrap`), so no test
        // pins it.
        let written = if bit(pc, self.src0(instruction))? {
            QirReadout::One
        } else {
            QirReadout::Zero
        };
        let index = program_result(bytecode, pc, result)? as usize;
        self.results[index] = written;
        Ok(ControlFlow::Continue(()))
    }

    /// Records the value of the `RECORD_OUTPUT` `instruction` at `pc`, as
    /// its kind (`aux1`) reads it; or `Break`s, recording nothing, when the
    /// value is a result that a call of the batch writes, whose outcome then
    /// comes first.
    pub(super) fn record_output(
        &mut self,
        bytecode: &AdaptiveProgram<u64>,
        instruction: &Instruction<u64>,
        pc: usize,
    ) -> Result<ControlFlow<()>, QirTrap> {
        let record = match instruction.aux1 {
            RECORD_RESULT => {
                let result = self.src0(instruction);
                if self.is_pending(result) {
                    return Ok(ControlFlow::Break(()));
                }
                OutputRecord::Result(self.result(bytecode, pc, result)?)
            }
            RECORD_BOOL => OutputRecord::Bool(bit(pc, self.src0(instruction))?),
            RECORD_INT => OutputRecord::Int(signed(self.src0(instruction))),
            RECORD_DOUBLE => OutputRecord::Double(f64::from_bits(self.src0(instruction))),
            // An array's or a tuple's record only marks the output's shape.
            _ => return Ok(ControlFlow::Continue(())),
        };
        self.records.push(record);
        Ok(ControlFlow::Continue(()))
    }

    /// Ends the context at a `RET`: its records are final. A program that
    /// records nothing (not `records_output`) records every result; a
    /// resume after the end takes no outcome, so they are the same again.
    pub(super) fn finish(&mut self, records_output: bool) {
        if !records_output {
            self.records.clear();
            let recorded = self.results.iter().copied().map(measurement);
            self.records.extend(recorded.map(OutputRecord::Result));
        }
    }
}

/// The program's qubit `value`, read from a register by the instruction at
/// `pc`, or its trap past the program's qubits.
#[inline]
fn program_qubit(bytecode: &AdaptiveProgram<u64>, pc: usize, value: u64) -> Result<u32, QirTrap> {
    match u32::try_from(value) {
        Ok(qubit) if qubit < bytecode.num_qubits => Ok(qubit),
        _ => Err(QirTrap::no_such_qubit(bytecode, pc, value)),
    }
}

/// The program's result `value`, read from a register by the instruction
/// at `pc`, or its trap past the program's results. A read, a loss check
/// or a record of one traps too, unlike in `run_shot`.
#[inline]
fn program_result(bytecode: &AdaptiveProgram<u64>, pc: usize, value: u64) -> Result<u32, QirTrap> {
    match u32::try_from(value) {
        Ok(result) if result < bytecode.num_results => Ok(result),
        _ => Err(QirTrap::no_such_result(bytecode, pc, value)),
    }
}

/// What a result holding `value` gives the instruction that uses it.
#[inline]
fn measurement(value: QirReadout) -> MeasurementResult {
    match value {
        QirReadout::Zero => MeasurementResult::Zero,
        QirReadout::One => MeasurementResult::One,
        QirReadout::Loss => MeasurementResult::Loss,
    }
}

/// The instruction after `pc`.
fn next(pc: usize) -> u32 {
    u32::try_from(pc + 1).expect("a program holds fewer than 2^32 instructions")
}
