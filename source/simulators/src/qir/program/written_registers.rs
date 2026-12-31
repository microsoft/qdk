// Copyright (c) Microsoft Corporation.
// Licensed under the MIT License.

//! The registers each function of a program writes
//! ([`WrittenRegisters`]), learned when the program is built.
//!
//! It exists so that a [`QirMachine`]'s function call saves only the
//! registers its function can overwrite. Every function call runs on the
//! one register file, and its return gives the caller back each register
//! as the call found it, but the one the call keeps the function's value
//! in. Without it, each call would save the whole file, and its return
//! copy it back.
//!
//! The cases that need it:
//!
//! - a chemistry program lowered from QIR holds a register for each value
//!   of its entry function, over a million for a large molecule, while each
//!   of its few functions writes a handful, and a shot calls them hundreds
//!   of thousands of times;
//! - a recursive function: each call saves the registers of the outer
//!   activation that the inner one overwrites.
//!
//! The bytecode does not say which registers a function writes: a
//! function's entry names only its entry block and its first parameter
//! register, and the lowering's numbering of registers by function is not
//! checked. So building the program learns them from the bytecode itself.

#[cfg(test)]
mod tests;

#[cfg(doc)]
use super::super::QirMachine;
#[cfg(doc)]
use super::check::{CheckedInstructions, FunctionCalls};
use super::successors;
use crate::bytecode::{AdaptiveProgram, Block};
use std::ops::Range;

/// The registers each function of a program writes, apart from the
/// function calls it makes, as one span of consecutive registers per
/// function: from the lowest to the highest of its parameter registers,
/// which a call copies its arguments into, and of the registers the
/// instructions of its blocks write, a `CALL`'s kept value included. Its
/// blocks are those a run reaches from its entry block through jumps,
/// branches and switches.
///
/// A function call saves its function's span, and its return restores it.
/// That gives the caller back every register: no register outside the span
/// changes in the function's run, since each call it makes restores its
/// own function's span. So a span must hold every register its function
/// writes, and may hold more, which come back unchanged: the whole file is
/// always a correct span, for instance for a function whose blocks are
/// not all known yet. The current implementation keeps one
/// span rather than the exact set, because a call then saves with one
/// copy, as cheap as the whole file of a small program, and the lowering
/// numbers each function's registers consecutively, so for its programs
/// the span is the exact set.
#[derive(Debug)]
pub(in crate::qir) struct WrittenRegisters {
    /// Each function's span, by its index in the function table; empty for
    /// a function no `CALL` names, which never runs, and none at all for a
    /// program that calls no function.
    spans: Vec<Range<usize>>,
}

impl WrittenRegisters {
    /// The registers each function of `bytecode` writes, the bytecode
    /// checked: `arguments` gives, for each function, the most arguments a
    /// `CALL` of it passes, or `None` when none names it
    /// ([`FunctionCalls::arguments`]), and `block_spans` the registers each
    /// block writes ([`CheckedInstructions::written_registers`]), which is
    /// empty for a program that calls no function.
    pub(super) fn new(
        bytecode: &AdaptiveProgram<u64>,
        arguments: &[Option<usize>],
        block_spans: &[Span],
    ) -> Self {
        if block_spans.is_empty() {
            return Self { spans: Vec::new() };
        }
        let mut reached = vec![usize::MAX; bytecode.block_table.len()];
        let spans = arguments
            .iter()
            .enumerate()
            .map(|(function, parameters)| {
                let Some(parameters) = *parameters else {
                    return 0..0;
                };
                let mut span = Span(parameter_registers(bytecode, function, parameters));
                let entry = bytecode.function_table[function].entry_block_id;
                for block in blocks_reached(bytecode, entry, function, &mut reached) {
                    span.join(&block_spans[block]);
                }
                span.0
            })
            .collect();
        Self { spans }
    }

    /// The registers `function`, an index of the function table that a
    /// `CALL` names, writes.
    #[inline]
    pub(in crate::qir) fn of(&self, function: usize) -> Range<usize> {
        self.spans[function].clone()
    }
}

/// The smallest span of consecutive registers holding every register
/// added to it; empty when none is.
#[derive(Clone, Debug, Default)]
pub(super) struct Span(Range<usize>);

impl Span {
    /// Widens the span to hold `register`.
    pub(super) fn add(&mut self, register: usize) {
        let span = &mut self.0;
        if span.start == span.end {
            *span = register..register + 1;
        } else {
            span.start = span.start.min(register);
            span.end = span.end.max(register + 1);
        }
    }

    /// Widens the span to hold every register of `other`.
    fn join(&mut self, other: &Span) {
        if other.0.start < other.0.end {
            self.add(other.0.start);
            self.add(other.0.end - 1);
        }
    }
}

/// The first `count` parameter registers of `function`, an index of
/// `bytecode`'s function table.
// The check refused a call whose last parameter register is past the
// program's registers.
#[allow(clippy::cast_possible_truncation)]
fn parameter_registers(
    bytecode: &AdaptiveProgram<u64>,
    function: usize,
    count: usize,
) -> Range<usize> {
    if count == 0 {
        // Its base may be any word: a call with no arguments names none.
        return 0..0;
    }
    let first = bytecode.function_table[function].param_base_reg as usize;
    first..first + count
}

/// The blocks a run of `function` reaches from its `entry` block through
/// jumps, branches and switches, by index in the block table, each once.
/// `reached` marks the blocks found, by the function that found them, so
/// that one table serves every function.
fn blocks_reached(
    bytecode: &AdaptiveProgram<u64>,
    entry: u64,
    function: usize,
    reached: &mut [usize],
) -> Vec<usize> {
    let mut blocks = Vec::new();
    let mut pending = vec![entry];
    while let Some(block) = pending.pop() {
        let block = usize::try_from(block).expect("the check refused a block past the table");
        if reached[block] == function {
            continue;
        }
        reached[block] = function;
        blocks.push(block);
        let instructions = instruction_range(&bytecode.block_table[block]);
        let terminator = &bytecode.instructions[instructions.end - 1];
        pending.extend(successors(bytecode, terminator));
    }
    blocks
}

/// The indices of `block`'s instructions in the bytecode.
fn instruction_range(block: &Block<u64>) -> Range<usize> {
    let start = usize::try_from(block.instr_offset)
        .expect("the check refused a block past the instructions");
    let count = usize::try_from(block.instr_count)
        .expect("the check refused a block past the instructions");
    start..start + count
}
