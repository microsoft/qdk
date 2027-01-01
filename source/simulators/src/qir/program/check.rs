// Copyright (c) Microsoft Corporation.
// Licensed under the MIT License.

//! The check of a bytecode program, run once when a [`QirProgram`] is
//! built. What it checks, and what it leaves to the run, is in
//! [`QirProgram::new`]'s `# Errors`.
//!
//! The bytecode comes from a producer the machine does not control. So
//! the check refuses, before any shot runs, every fault [`QirError`]
//! names, and reports them all ([`QirFaults`]), so that the producer can
//! fix them at once. The machine relies on it, and reads the indices it
//! accepted unchecked. Checking an instruction also decodes what the
//! program prepares from it: a quantum one as a call ([`CheckedCall`]),
//! given to the preparation as the check goes, and the registers each
//! block writes ([`CheckedInstructions`]).

#[cfg(test)]
mod tests;

use super::super::QirInstruction;
use super::super::fault::{QirError, QirFault, QirFaultSite, QirFaults, SideTable};
use super::super::quantum_instruction_encoding::{
    self, CallOperand, CallOperands, Encoding, QIR_INSTRUCTIONS, Shape,
};
#[cfg(doc)]
use super::QirProgram;
use super::written_registers::Span;
use super::{successors, table_range};
use crate::bytecode::encoding::{
    FCMP_TRUE, FLAG_AUX0_IMM, FLAG_AUX1_IMM, FLAG_AUX2_IMM, FLAG_AUX3_IMM, FLAG_DST_IMM,
    FLAG_SRC0_IMM, FLAG_SRC1_IMM, ICMP_UGE, OP_ADD, OP_ALLOCA, OP_AND, OP_ASHR, OP_BRANCH, OP_CALL,
    OP_CALL_RETURN, OP_CONST, OP_FADD, OP_FCMP, OP_FDIV, OP_FMUL, OP_FPEXT, OP_FPTOSI, OP_FPTOUI,
    OP_FPTRUNC, OP_FREM, OP_FSUB, OP_GEP, OP_ICMP, OP_INTTOPTR, OP_JUMP, OP_LOAD, OP_LSHR,
    OP_MEASURE, OP_MOV, OP_MUL, OP_NOP, OP_OR, OP_PEEK_LOSS, OP_PHI, OP_QUANTUM_GATE, OP_READ_LOSS,
    OP_READ_RESULT, OP_READOUT_NOISE, OP_RECORD_OUTPUT, OP_RESET, OP_RET, OP_SDIV, OP_SELECT,
    OP_SEXT, OP_SHL, OP_SITOFP, OP_SREM, OP_STORE, OP_SUB, OP_SWITCH, OP_TRUNC, OP_UDIV, OP_UITOFP,
    OP_UREM, OP_WRITE_RESULT, OP_XOR, OP_ZEXT, RECORD_ARRAY, RECORD_BOOL, RECORD_DOUBLE,
    RECORD_INT, RECORD_RESULT, RECORD_TUPLE, VOID_RETURN,
};
use crate::bytecode::{AdaptiveProgram, Function, Instruction};
use std::ops::Range;

/// A quantum instruction of the bytecode, as a call of a [`QirInstruction`],
/// with its operands as building the program gives them.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct CheckedCall {
    pub(super) instruction: QirInstruction,
    pub(super) operands: CallOperands,
}

/// What the check decodes of a program's instructions, apart from their
/// calls, which it gives as it goes ([`check`]), and what it learns of
/// them as a whole.
pub(super) struct CheckedInstructions {
    /// For each block, by index in the block table, the span of the
    /// registers its instructions write: a `CALL`'s is the one it keeps its
    /// function's value in. The registers a `CALL` copies its arguments
    /// into are not counted here: they are its function's. Empty for a
    /// program that calls no function, which no function call saves
    /// registers for.
    pub(super) written_registers: Vec<Span>,
    /// The program's function calls.
    pub(super) function_calls: FunctionCalls,
    /// Whether the program records output (`RECORD_OUTPUT`).
    pub(super) records_output: bool,
}

/// What a program's `CALL`s say of its functions, found in one pass over
/// its instructions before the check, because checking an instruction
/// needs to know of the calls made elsewhere.
pub(super) struct FunctionCalls {
    /// For each function of the table, the most arguments a `CALL` of it
    /// passes, which it copies into that many parameter registers; `None`
    /// for a function no `CALL` names, which never runs.
    pub(super) arguments: Vec<Option<usize>>,
    /// Whether a call keeps its function's value, so that a run reads the
    /// value a `CALL_RETURN` names: the check checks that value, and a
    /// [`QirProgram`] decodes it, only then.
    keeps_value: bool,
}

impl FunctionCalls {
    /// The function calls of `bytecode`. A `CALL` of a function past the
    /// table names none here; the check refuses it.
    fn of(bytecode: &AdaptiveProgram<u64>) -> Self {
        let mut calls = FunctionCalls {
            arguments: vec![None; bytecode.function_table.len()],
            keeps_value: false,
        };
        let instructions = bytecode.instructions.iter();
        for call in instructions.filter(|instruction| instruction.primary_opcode() == OP_CALL) {
            calls.keeps_value |= call.dst != VOID_RETURN;
            let function = usize::try_from(call.aux0).ok();
            if let Some(arguments) = function.and_then(|function| calls.arguments.get_mut(function))
            {
                let count = usize::try_from(call.aux1).unwrap_or(usize::MAX);
                *arguments = Some(arguments.unwrap_or(0).max(count));
            }
        }
        calls
    }

    /// Whether the program calls a function, so that a run saves
    /// registers at a call: the check notes the register each instruction
    /// writes only then.
    fn any(&self) -> bool {
        self.arguments.iter().any(Option::is_some)
    }

    /// The functions a `CALL` names, by index in the function table.
    fn called(&self) -> impl Iterator<Item = usize> + '_ {
        self.arguments
            .iter()
            .enumerate()
            .filter_map(|(function, arguments)| arguments.map(|_| function))
    }
}

/// Checks `bytecode`, and decodes its instructions, giving `prepare` each
/// instruction's call in their order (`None` for a classical one) as the
/// check reaches it. Every fault is reported: those of the program's entry
/// block, then of each block and each function, in their order, then those
/// of the instructions, in theirs. With a fault, what `prepare` was given
/// is to be dropped.
pub(super) fn check(
    bytecode: &AdaptiveProgram<u64>,
    mut prepare: impl FnMut(Option<&CheckedCall>),
) -> Result<CheckedInstructions, QirFaults> {
    let mut check = Check::new(bytecode);
    for index in 0..bytecode.instructions.len() {
        prepare(check.instruction(index).as_ref());
    }
    if check.faults.is_empty() {
        Ok(CheckedInstructions {
            written_registers: check.written_registers,
            function_calls: check.function_calls,
            records_output: check.records_output,
        })
    } else {
        Err(QirFaults(check.faults))
    }
}

/// The first and last of the registers a call with `arguments` arguments
/// copies them into, from `function`'s first parameter register on, when
/// it has any: a call with none names no register, whatever the base. The
/// check checks the last, and a [`QirProgram`] decodes the first, only
/// then.
fn parameter_registers(function: &Function<u64>, arguments: u64) -> Option<(u64, u64)> {
    let first = function.param_base_reg;
    (arguments > 0).then(|| (first, first.saturating_add(arguments - 1)))
}

/// The check of one program, as it goes.
struct Check<'a> {
    bytecode: &'a AdaptiveProgram<u64>,
    faults: Vec<QirFault>,
    /// The instructions of each block; `None` when its range is refused.
    blocks: Vec<Option<Range<usize>>>,
    /// The block each instruction belongs to (the first, when blocks
    /// overlap).
    owners: Vec<Option<usize>>,
    /// The blocks a run reaches from the entry block through jumps,
    /// branches and switches alone, so with no call to return from.
    outside_functions: Vec<bool>,
    /// The predecessors of each block: the blocks whose terminator (a
    /// jump, a branch, or a switch's default or case) goes to it, each
    /// once, in ascending order; every such edge counts, also from a block
    /// no run reaches.
    predecessors: Vec<Vec<usize>>,
    /// The blocks a run enters when the program starts or a call does,
    /// with no edge for a `PHI` to read: the program's entry block, and the
    /// entry blocks of the functions a `CALL` names. A function no `CALL`
    /// names never runs: the Python bindings give a program with no
    /// function a function at block 0, as they fill each empty table with
    /// a default entry.
    entry_blocks: Vec<bool>,
    /// The program's function calls, found before the check.
    function_calls: FunctionCalls,
    /// The registers each block writes, as checked so far
    /// ([`CheckedInstructions::written_registers`]).
    written_registers: Vec<Span>,
    /// Whether an instruction checked so far records output.
    records_output: bool,
    /// The last instruction checked so far that no `PHI` may follow in
    /// its block ([`may_precede_phi`]). The instructions are checked in
    /// their order, so a `PHI` follows it in its block when the block
    /// starts at or before it.
    last_barring_phis: Option<usize>,
}

/// An operand field of an instruction.
#[derive(Clone, Copy)]
enum Field {
    Dst,
    Src0,
    Src1,
    Aux0,
    Aux1,
    Aux2,
    Aux3,
}

impl Field {
    /// The field's word in `instruction`.
    fn word(self, instruction: &Instruction<u64>) -> u64 {
        match self {
            Field::Dst => instruction.dst,
            Field::Src0 => instruction.src0,
            Field::Src1 => instruction.src1,
            Field::Aux0 => instruction.aux0,
            Field::Aux1 => instruction.aux1,
            Field::Aux2 => instruction.aux2,
            Field::Aux3 => instruction.aux3,
        }
    }

    /// The flag that makes the field a constant rather than a register.
    fn constant_flag(self) -> u64 {
        match self {
            Field::Dst => FLAG_DST_IMM,
            Field::Src0 => FLAG_SRC0_IMM,
            Field::Src1 => FLAG_SRC1_IMM,
            Field::Aux0 => FLAG_AUX0_IMM,
            Field::Aux1 => FLAG_AUX1_IMM,
            Field::Aux2 => FLAG_AUX2_IMM,
            Field::Aux3 => FLAG_AUX3_IMM,
        }
    }
}

/// What an operand field gives a run: a constant, or a register's value.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum Source {
    Constant(u64),
    Register(u32),
}

/// Whether an instruction with `opcode` ends its block.
fn is_terminator(opcode: u8) -> bool {
    matches!(
        opcode,
        OP_RET | OP_JUMP | OP_BRANCH | OP_SWITCH | OP_CALL_RETURN
    )
}

/// Whether `instruction` may come before a `PHI` in its block: another
/// `PHI`, or a `MOV` of an immediate, which the adaptive pass puts there
/// to load a `PHI`'s constant value into a register.
fn may_precede_phi(instruction: &Instruction<u64>) -> bool {
    match instruction.primary_opcode() {
        OP_PHI => true,
        OP_MOV => instruction.has_flag(FLAG_SRC0_IMM),
        _ => false,
    }
}

impl<'a> Check<'a> {
    /// The check of `bytecode`, with its entry block, blocks and functions
    /// checked.
    fn new(bytecode: &'a AdaptiveProgram<u64>) -> Self {
        let function_calls = FunctionCalls::of(bytecode);
        let mut check = Check {
            bytecode,
            faults: Vec::new(),
            blocks: Vec::new(),
            owners: vec![None; bytecode.instructions.len()],
            outside_functions: Vec::new(),
            predecessors: Vec::new(),
            entry_blocks: Vec::new(),
            written_registers: if function_calls.any() {
                vec![Span::default(); bytecode.block_table.len()]
            } else {
                Vec::new()
            },
            function_calls,
            records_output: false,
            last_barring_phis: None,
        };
        check.block(QirFaultSite::Program, bytecode.entry_block);
        for index in 0..bytecode.block_table.len() {
            let range = check.block_range(index);
            check.blocks.push(range);
        }
        for (index, function) in bytecode.function_table.iter().enumerate() {
            check.block(QirFaultSite::Function(index), function.entry_block_id);
        }
        check.outside_functions = check.reached([bytecode.entry_block]);
        let called: Vec<u64> = check
            .function_calls
            .called()
            .map(|function| bytecode.function_table[function].entry_block_id)
            .collect();
        check.entry_blocks = check.marked([bytecode.entry_block].into_iter().chain(called));
        check.predecessors = vec![Vec::new(); check.blocks.len()];
        for block in 0..check.blocks.len() {
            for target in check.successors(block) {
                if let Some(target) = check.index(target) {
                    // Blocks go in ascending order, so a block already
                    // pushed for a target is its last.
                    if check.predecessors[target].last() != Some(&block) {
                        check.predecessors[target].push(block);
                    }
                }
            }
        }
        check
    }

    /// The index of `block` in the block table, when it is in range.
    fn index(&self, block: u64) -> Option<usize> {
        usize::try_from(block)
            .ok()
            .filter(|block| *block < self.blocks.len())
    }

    /// The blocks `blocks` marked, by index in the block table; blocks out
    /// of range are skipped: they are refused anyway.
    fn marked(&self, blocks: impl IntoIterator<Item = u64>) -> Vec<bool> {
        let mut marked = vec![false; self.blocks.len()];
        for block in blocks {
            if let Some(block) = self.index(block) {
                marked[block] = true;
            }
        }
        marked
    }

    /// The blocks the terminator of the block at `index` goes to
    /// ([`successors`]). None when the block's range is refused.
    fn successors(&self, index: usize) -> Vec<u64> {
        let Some(range) = &self.blocks[index] else {
            return Vec::new();
        };
        successors(self.bytecode, &self.bytecode.instructions[range.end - 1])
    }

    fn fault(&mut self, at: QirFaultSite, error: QirError) {
        self.faults.push(QirFault { at, error });
    }

    /// Checks the block at `index` of the block table: in range, not empty,
    /// sharing no instruction with an earlier block, ending with a
    /// terminator. Gives its instructions, when in range.
    fn block_range(&mut self, index: usize) -> Option<Range<usize>> {
        let at = QirFaultSite::Block(index);
        let block = self.bytecode.block_table[index];
        let instructions = self.bytecode.instructions.len();
        if block.instr_count == 0 {
            self.fault(at, QirError::EmptyBlock);
            return None;
        }
        let range = usize::try_from(block.instr_offset)
            .ok()
            .zip(usize::try_from(block.instr_count).ok())
            .and_then(|(offset, count)| Some(offset..offset.checked_add(count)?))
            .filter(|range| range.end <= instructions);
        let Some(range) = range else {
            self.fault(
                at,
                QirError::BlockPastInstructions {
                    offset: block.instr_offset,
                    count: block.instr_count,
                    instructions,
                },
            );
            return None;
        };
        let mut earlier = None;
        for owner in &mut self.owners[range.clone()] {
            match owner {
                Some(block) => earlier = earlier.or(Some(*block)),
                None => *owner = Some(index),
            }
        }
        if let Some(earlier) = earlier {
            self.fault(at, QirError::BlocksOverlap { earlier });
        }
        let last = &self.bytecode.instructions[range.end - 1];
        if !is_terminator(last.primary_opcode()) {
            self.fault(at, QirError::NoTerminator);
        }
        Some(range)
    }

    /// The blocks a run reaches from the blocks `from` with no call or
    /// return: those blocks, and the targets of their jumps, branches and
    /// switches, by index in the block table. Blocks out of range are
    /// skipped: they are refused anyway.
    fn reached(&self, from: impl IntoIterator<Item = u64>) -> Vec<bool> {
        let mut marked = vec![false; self.blocks.len()];
        let mut pending: Vec<u64> = from.into_iter().collect();
        while let Some(block) = pending.pop() {
            let Some(block) = self.index(block) else {
                continue;
            };
            if marked[block] {
                continue;
            }
            marked[block] = true;
            pending.extend(self.successors(block));
        }
        marked
    }

    /// The range of `table` from `offset` holding `count` entries, when the
    /// table holds them ([`table_range`]).
    fn side_table_range(&self, table: SideTable, offset: u64, count: u64) -> Option<Range<usize>> {
        table_range(self.side_table_len(table), offset, count)
    }

    fn side_table_len(&self, table: SideTable) -> usize {
        match table {
            SideTable::PhiEntries => self.bytecode.phi_entries.len(),
            SideTable::SwitchCases => self.bytecode.switch_cases.len(),
            SideTable::CallArgs => self.bytecode.call_args.len(),
        }
    }

    /// Checks that `table` holds `count` entries from `offset`, and gives
    /// their range.
    fn side_table(
        &mut self,
        at: QirFaultSite,
        table: SideTable,
        offset: u64,
        count: u64,
    ) -> Option<Range<usize>> {
        let range = self.side_table_range(table, offset, count);
        if range.is_none() {
            let len = self.side_table_len(table);
            self.fault(
                at,
                QirError::PastSideTable {
                    table,
                    offset,
                    count,
                    len,
                },
            );
        }
        range
    }

    /// Checks that the call arguments hold `count` entries from `offset`,
    /// each naming a register.
    fn call_arguments(&mut self, at: QirFaultSite, offset: u64, count: u64) {
        if let Some(arguments) = self.side_table(at, SideTable::CallArgs, offset, count) {
            for argument in arguments {
                self.register(at, self.bytecode.call_args[argument]);
            }
        }
    }

    /// Checks that `block` is in the block table.
    fn block(&mut self, at: QirFaultSite, block: u64) {
        let blocks = self.bytecode.block_table.len();
        if !usize::try_from(block).is_ok_and(|block| block < blocks) {
            self.fault(at, QirError::NoSuchBlock { block, blocks });
        }
    }

    /// Checks that `register` is one of the program's, and gives it.
    fn register(&mut self, at: QirFaultSite, register: u64) -> Option<u32> {
        let registers = self.bytecode.num_registers;
        let checked = u32::try_from(register)
            .ok()
            .filter(|register| *register < registers);
        if checked.is_none() {
            self.fault(
                at,
                QirError::NoSuchRegister {
                    register,
                    registers,
                },
            );
        }
        checked
    }

    /// Checks that `register`, which a run writes at the instruction
    /// `at`, is one of the program's, and notes it as written by the
    /// instruction's block, when the program calls a function.
    fn writes(&mut self, at: QirFaultSite, register: u64) {
        let checked = self.register(at, register);
        if let (QirFaultSite::Instruction(index), Some(register)) = (at, checked)
            && let Some(block) = self.owners[index]
            && let Some(written) = self.written_registers.get_mut(block)
        {
            written.add(register as usize);
        }
    }

    /// What `field` of `instruction` gives a run, its register checked.
    fn source(
        &mut self,
        at: QirFaultSite,
        instruction: &Instruction<u64>,
        field: Field,
    ) -> Option<Source> {
        let word = field.word(instruction);
        if instruction.has_flag(field.constant_flag()) {
            Some(Source::Constant(word))
        } else {
            self.register(at, word).map(Source::Register)
        }
    }

    /// Checks the fields a run reads from `instruction`.
    fn reads(&mut self, at: QirFaultSite, instruction: &Instruction<u64>, fields: &[Field]) {
        for field in fields {
            self.source(at, instruction, *field);
        }
    }

    /// The qubit a call acts on, from `source`.
    fn qubit(&mut self, at: QirFaultSite, source: Option<Source>) -> Option<CallOperand<u32>> {
        match source? {
            Source::Register(register) => Some(CallOperand::InRegister(register)),
            Source::Constant(qubit) => {
                let qubits = self.bytecode.num_qubits;
                let checked = u32::try_from(qubit).ok().filter(|qubit| *qubit < qubits);
                if checked.is_none() {
                    self.fault(at, QirError::NoSuchQubit { qubit, qubits });
                }
                checked.map(CallOperand::Known)
            }
        }
    }

    /// The result an instruction or a call uses, from `source`.
    fn result(&mut self, at: QirFaultSite, source: Option<Source>) -> Option<CallOperand<u32>> {
        match source? {
            Source::Register(register) => Some(CallOperand::InRegister(register)),
            Source::Constant(result) => {
                let results = self.bytecode.num_results;
                let checked = u32::try_from(result)
                    .ok()
                    .filter(|result| *result < results);
                if checked.is_none() {
                    self.fault(at, QirError::NoSuchResult { result, results });
                }
                checked.map(CallOperand::Known)
            }
        }
    }

    /// The real number a call takes, from `source`: a constant holds its
    /// bits.
    fn real(source: Option<Source>) -> Option<CallOperand<f64>> {
        Some(match source? {
            Source::Register(register) => CallOperand::InRegister(register),
            Source::Constant(bits) => CallOperand::Known(f64::from_bits(bits)),
        })
    }

    /// Checks where the instruction at `index`, with `opcode`, lies: in a
    /// block; a terminator at its block's end; a return from a function
    /// inside one.
    fn placement(&mut self, at: QirFaultSite, index: usize, opcode: u8) {
        let Some(block) = self.owners[index] else {
            self.fault(at, QirError::OutsideBlocks);
            return;
        };
        let end = self.blocks[block].as_ref().map(|range| range.end);
        if is_terminator(opcode) && end != Some(index + 1) {
            self.fault(at, QirError::TerminatorInsideBlock);
        }
        if opcode == OP_CALL_RETURN && self.outside_functions[block] {
            self.fault(at, QirError::ReturnOutsideFunction);
        }
    }

    /// Checks the instruction at `index`, and decodes it when it is a
    /// quantum one.
    fn instruction(&mut self, index: usize) -> Option<CheckedCall> {
        use Field::{Aux0, Aux1, Dst, Src0, Src1};
        let at = QirFaultSite::Instruction(index);
        let instruction = self.bytecode.instructions[index];
        let opcode = instruction.primary_opcode();
        self.placement(at, index, opcode);
        if !may_precede_phi(&instruction) {
            self.last_barring_phis = Some(index);
        }
        match opcode {
            OP_NOP => {}
            OP_RET => self.reads(at, &instruction, &[Dst]),
            OP_JUMP => self.edges(at, &[instruction.dst]),
            OP_BRANCH => {
                self.reads(at, &instruction, &[Src0]);
                self.edges(at, &[instruction.aux0, instruction.aux1]);
            }
            OP_SWITCH => self.switch(at, &instruction),
            OP_CALL => self.call(at, &instruction),
            OP_CALL_RETURN => {
                if self.function_calls.keeps_value {
                    self.reads(at, &instruction, &[Src0]);
                }
            }
            OP_QUANTUM_GATE | OP_MEASURE | OP_RESET | OP_PEEK_LOSS | OP_READOUT_NOISE => {
                return self.quantum(at, &instruction);
            }
            OP_READ_RESULT | OP_READ_LOSS => {
                // A constant result past the program's is refused, though
                // `run_shot` reads it as `Zero`. No write can ever reach it.
                let result = self.source(at, &instruction, Src0);
                self.result(at, result);
                self.writes(at, instruction.dst);
            }
            OP_WRITE_RESULT => {
                self.reads(at, &instruction, &[Src0]);
                let result = self.source(at, &instruction, Src1);
                self.result(at, result);
            }
            OP_RECORD_OUTPUT => {
                self.records_output = true;
                self.record_output(at, &instruction);
            }
            OP_ADD | OP_SUB | OP_MUL | OP_UDIV | OP_SDIV | OP_UREM | OP_SREM | OP_AND | OP_OR
            | OP_XOR | OP_SHL | OP_LSHR | OP_ASHR | OP_FADD | OP_FSUB | OP_FMUL | OP_FDIV
            | OP_FREM => {
                self.computes(at, &instruction, &[Src0, Src1]);
            }
            OP_ICMP | OP_FCMP => {
                let predicate = instruction.sub_opcode();
                let last = if opcode == OP_ICMP {
                    ICMP_UGE
                } else {
                    FCMP_TRUE
                };
                if predicate > last {
                    self.fault(at, QirError::UnknownPredicate { predicate });
                }
                self.computes(at, &instruction, &[Src0, Src1]);
            }
            // An `ALLOCA` reads its words, not the address in `src1`: a
            // run allocates past the context's memory.
            OP_ZEXT | OP_SEXT | OP_TRUNC | OP_FPEXT | OP_FPTRUNC | OP_INTTOPTR | OP_FPTOSI
            | OP_SITOFP | OP_FPTOUI | OP_UITOFP | OP_MOV | OP_LOAD | OP_ALLOCA => {
                self.computes(at, &instruction, &[Src0]);
            }
            OP_CONST => self.computes(at, &instruction, &[]),
            OP_SELECT => self.computes(at, &instruction, &[Src0, Aux0, Aux1]),
            OP_STORE => self.reads(at, &instruction, &[Src0, Src1]),
            OP_GEP => self.computes(at, &instruction, &[Src0, Src1, Aux0]),
            OP_PHI => {
                let entries = self.side_table(
                    at,
                    SideTable::PhiEntries,
                    instruction.aux0,
                    instruction.aux1,
                );
                if let Some(entries) = entries.clone() {
                    for entry in entries {
                        self.register(at, self.bytecode.phi_entries[entry].val_reg);
                    }
                }
                self.writes(at, instruction.dst);
                if let Some(block) = self.owners[index] {
                    self.phi_placement(at, block);
                    self.phi_edges(at, block, entries);
                }
            }
            _ => self.fault(at, QirError::UnknownOpcode { opcode }),
        }
        None
    }

    /// Checks an instruction that reads `fields` and writes its `dst`.
    fn computes(&mut self, at: QirFaultSite, instruction: &Instruction<u64>, fields: &[Field]) {
        self.reads(at, instruction, fields);
        self.writes(at, instruction.dst);
    }

    /// Checks that the `PHI` being checked, in `block`, follows in its
    /// block only `PHI`s and `MOV`s of an immediate, naming the last
    /// instruction before it that is neither.
    fn phi_placement(&mut self, at: QirFaultSite, block: usize) {
        // DISCUSS COMPATIBILITY: unlike LLVM, the `MOV`s are accepted (the
        // test says why; `QirError::PhiAfterInstruction` too).
        let start = self.blocks[block]
            .as_ref()
            .map(|range| range.start)
            .expect("an instruction's owner is a block of an accepted range");
        if let Some(instruction) = self.last_barring_phis
            && instruction >= start
        {
            self.fault(at, QirError::PhiAfterInstruction { instruction });
        }
    }

    /// Checks that a `PHI` of `block`, with the entries `entries` when
    /// their range is in their table, has a value on every edge into
    /// `block`, as a bytecode the pass makes from valid QIR does
    /// ([`QirError`] says why): `block` is no entry block, and an entry
    /// names each of its predecessors.
    fn phi_edges(&mut self, at: QirFaultSite, block: usize, entries: Option<Range<usize>>) {
        if self.entry_blocks[block] {
            self.fault(at, QirError::PhiInEntryBlock { block });
        }
        let Some(entries) = entries else {
            return;
        };
        // Every edge counts, also one no run takes. An entry for a block
        // that is no predecessor is accepted: no run reads it.
        let entries = &self.bytecode.phi_entries[entries];
        let missing: Vec<usize> = self.predecessors[block]
            .iter()
            .copied()
            .filter(|predecessor| {
                !entries
                    .iter()
                    .any(|entry| entry.block_id == *predecessor as u64)
            })
            .collect();
        for predecessor in missing {
            self.fault(at, QirError::MissingPhiEntry { block, predecessor });
        }
    }

    fn switch(&mut self, at: QirFaultSite, instruction: &Instruction<u64>) {
        self.reads(at, instruction, &[Field::Src0]);
        let mut targets = vec![instruction.aux0];
        if let Some(cases) = self.side_table(
            at,
            SideTable::SwitchCases,
            instruction.aux1,
            instruction.aux2,
        ) {
            let cases = &self.bytecode.switch_cases[cases];
            targets.extend(cases.iter().map(|case| case.target_block));
        }
        self.edges(at, &targets);
    }

    /// Checks the edges with which a jump, a branch or a switch ends its
    /// block: each of `targets`, the blocks it goes to, is in the block
    /// table.
    fn edges(&mut self, at: QirFaultSite, targets: &[u64]) {
        for target in targets {
            self.block(at, *target);
        }
    }

    /// Checks a `RECORD_OUTPUT`, by the kind of output it records.
    fn record_output(&mut self, at: QirFaultSite, instruction: &Instruction<u64>) {
        use Field::Src0;
        match instruction.aux1 {
            // A result, refused past the program's as for a read.
            RECORD_RESULT => {
                let result = self.source(at, instruction, Src0);
                self.result(at, result);
            }
            RECORD_BOOL | RECORD_INT | RECORD_DOUBLE => self.reads(at, instruction, &[Src0]),
            // They only mark the output's shape, and read nothing.
            // Apart from the wildcard, which is the same, to name them.
            #[allow(clippy::match_same_arms)]
            RECORD_ARRAY | RECORD_TUPLE => {}
            // Not a kind the pass writes: as `run_shot`, a run records
            // nothing for it.
            _ => {}
        }
    }

    fn call(&mut self, at: QirFaultSite, instruction: &Instruction<u64>) {
        let functions = self.bytecode.function_table.len();
        let function = usize::try_from(instruction.aux0)
            .ok()
            .and_then(|function| self.bytecode.function_table.get(function).copied());
        if function.is_none() {
            self.fault(
                at,
                QirError::NoSuchFunction {
                    function: instruction.aux0,
                    functions,
                },
            );
        }
        let count = instruction.aux1;
        self.call_arguments(at, instruction.aux2, count);
        // The last register the arguments are copied into must exist.
        if let Some((_, last)) = function.and_then(|function| parameter_registers(&function, count))
        {
            self.register(at, last);
        }
        if instruction.dst != VOID_RETURN {
            self.writes(at, instruction.dst);
        }
    }

    /// Checks a quantum instruction, and decodes it as a call.
    fn quantum(&mut self, at: QirFaultSite, instruction: &Instruction<u64>) -> Option<CheckedCall> {
        use Field::{Aux0, Aux1, Aux2, Aux3, Src0};
        let (encoding, fields): (_, &[Field]) = match instruction.primary_opcode() {
            OP_PEEK_LOSS => (Encoding::PeekLoss, &[Aux0, Aux1]),
            OP_READOUT_NOISE => (Encoding::ReadoutNoise, &[Aux0, Aux1, Aux2]),
            opcode => {
                let op_id = self.operation(at, instruction.aux0)?;
                let (encoding, fields): (_, &[Field]) = match opcode {
                    // A run reads all three fields, whatever the gate.
                    OP_QUANTUM_GATE => (Encoding::Gate(op_id), &[Aux1, Aux2, Src0]),
                    OP_MEASURE => (Encoding::Measure(op_id), &[Aux1, Aux2]),
                    _ => (Encoding::Reset(op_id), &[Aux1]),
                };
                if quantum_instruction_encoding::position(encoding).is_none() {
                    self.fault(at, QirError::UnsupportedOperation { op_id });
                    return None;
                }
                (encoding, fields)
            }
        };
        let (_, called) = QIR_INSTRUCTIONS[quantum_instruction_encoding::position(encoding)?];
        let shape = quantum_instruction_encoding::shape(called);
        // A joint measurement's result follows its two qubits; other
        // measurements leave that field unread.
        let fields: &[Field] = if shape == Shape::TwoQubitsResult {
            &[Aux1, Aux2, Aux3]
        } else {
            fields
        };
        let sources: Vec<Option<Source>> = fields
            .iter()
            .map(|field| self.source(at, instruction, *field))
            .collect();
        let mut operands = CallOperands::NONE;
        // Each operand is checked before any is dropped, so that every
        // fault is reported; an operand is `None` only where one was.
        let complete = match shape {
            Shape::Qubit => self.qubits(at, &mut operands, &sources[..1]),
            Shape::TwoQubits => self.qubits(at, &mut operands, &sources[..2]),
            Shape::QubitAngle => {
                let qubit = self.qubits(at, &mut operands, &sources[..1]);
                Self::reals(&mut operands, &sources[2..3]) && qubit
            }
            Shape::TwoQubitsAngle => {
                let qubits = self.qubits(at, &mut operands, &sources[..2]);
                Self::reals(&mut operands, &sources[2..3]) && qubits
            }
            Shape::QubitResult => {
                let qubit = self.qubits(at, &mut operands, &sources[..1]);
                operands.result = self.result(at, sources[1]);
                operands.result.is_some() && qubit
            }
            Shape::TwoQubitsResult => {
                let qubits = self.qubits(at, &mut operands, &sources[..2]);
                operands.result = self.result(at, sources[2]);
                operands.result.is_some() && qubits
            }
            Shape::ReadoutNoise => {
                let reals = Self::reals(&mut operands, &sources[..2]);
                operands.result = self.result(at, sources[2]);
                operands.result.is_some() && reals
            }
        };
        complete.then_some(CheckedCall {
            instruction: called,
            operands,
        })
    }

    /// Checks the qubits a call acts on, from `sources`, into `operands`'s
    /// first qubits; whether each is known or held in a register. Two known
    /// qubits must differ; the run checks those held in registers.
    fn qubits(
        &mut self,
        at: QirFaultSite,
        operands: &mut CallOperands,
        sources: &[Option<Source>],
    ) -> bool {
        let mut complete = true;
        for (slot, source) in operands.qubits.iter_mut().zip(sources) {
            match self.qubit(at, *source) {
                Some(qubit) => *slot = qubit,
                None => complete = false,
            }
        }
        if complete
            && sources.len() == 2
            && let [CallOperand::Known(q1), CallOperand::Known(q2)] = operands.qubits
            && q1 == q2
        {
            self.fault(at, QirError::SameQubitTwice { qubit: q1 });
            complete = false;
        }
        complete
    }

    /// The real numbers a call takes, from `sources`, into `operands`'s
    /// first reals; whether each is known or held in a register.
    fn reals(operands: &mut CallOperands, sources: &[Option<Source>]) -> bool {
        let mut complete = true;
        for (slot, source) in operands.reals.iter_mut().zip(sources) {
            match Self::real(*source) {
                Some(real) => *slot = real,
                None => complete = false,
            }
        }
        complete
    }

    /// Checks that the quantum operation table holds `operation`, and gives
    /// its operation id.
    fn operation(&mut self, at: QirFaultSite, operation: u64) -> Option<u64> {
        let operations = &self.bytecode.quantum_ops;
        let op_id = usize::try_from(operation)
            .ok()
            .and_then(|index| operations.get(index))
            .map(|operation| operation.op_id);
        if op_id.is_none() {
            let operations = operations.len();
            self.fault(
                at,
                QirError::NoSuchOperation {
                    operation,
                    operations,
                },
            );
        }
        op_id
    }
}
