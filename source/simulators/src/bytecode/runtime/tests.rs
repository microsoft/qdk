// Copyright (c) Microsoft Corporation.
// Licensed under the MIT License.

use super::*;
use crate::{
    bytecode::{Block, Function},
    noise_config::CumulativeNoiseConfig,
    seed::Seed,
    stabilizer_simulator::StabilizerSimulator,
};
use std::sync::Arc;

const RECORD_INT: u64 = 4;

fn instr(opcode: u64, dst: u64, src: [u64; 2], aux: [u64; 3]) -> Instruction<u64> {
    Instruction::from_tuple((opcode, dst, src[0], src[1], aux[0], aux[1], aux[2], 0))
}

fn constant(dst: u64, value: u64) -> Instruction<u64> {
    instr(u64::from(OP_CONST) | FLAG_SRC0_IMM, dst, [value, 0], [0; 3])
}

fn branch(cond: u64, if_true: u64, if_false: u64) -> Instruction<u64> {
    instr(u64::from(OP_BRANCH), 0, [cond, 0], [if_true, if_false, 0])
}

fn call(dst: u64, arg_count: u64, arg_offset: u64) -> Instruction<u64> {
    instr(u64::from(OP_CALL), dst, [0; 2], [0, arg_count, arg_offset])
}

fn call_return(src: u64) -> Instruction<u64> {
    instr(u64::from(OP_CALL_RETURN), 0, [src, 0], [0; 3])
}

fn record_int(src: u64) -> Instruction<u64> {
    instr(u64::from(OP_RECORD_OUTPUT), 0, [src, 0], [0, RECORD_INT, 0])
}

fn ret() -> Instruction<u64> {
    instr(u64::from(OP_RET) | FLAG_DST_IMM, 0, [0; 2], [0; 3])
}

/// Runs `blocks`, starting at block 0, with one function that starts at block 1
/// and takes its parameters in registers 0 and up.
fn run(blocks: &[Vec<Instruction<u64>>], call_args: Vec<u64>) -> Vec<i64> {
    let mut instructions = Vec::new();
    let mut block_table = Vec::new();
    for block in blocks {
        block_table.push(Block::from_tuple((
            instructions.len() as u64,
            block.len() as u64,
        )));
        instructions.extend_from_slice(block);
    }
    let program = AdaptiveProgram {
        num_qubits: 1,
        num_results: 0,
        num_registers: 8,
        entry_block: 0,
        instructions,
        block_table,
        function_table: vec![Function::from_tuple((1, 0, 0))],
        phi_entries: Vec::new(),
        switch_cases: Vec::new(),
        call_args,
        constant_data: Vec::new(),
        quantum_ops: Vec::new(),
    };
    let noise = Arc::new(CumulativeNoiseConfig::default());
    let mut sim = StabilizerSimulator::new(1, 0, Seed::new(0), noise);
    run_shot(&program, &mut sim)
        .into_iter()
        .map(|record| match record {
            OutputRecord::Int(value) => value,
            _ => panic!("expected an integer record"),
        })
        .collect()
}

#[test]
fn recursive_calls_keep_the_registers_of_every_caller() {
    // f(n) = if n != 0 { n + f(n - 1) } else { 0 }, where `n` is overwritten by each call.
    let blocks = [
        vec![
            constant(5, 4),
            call(6, 1, 0),
            record_int(6),
            record_int(5),
            ret(),
        ],
        vec![branch(0, 2, 3)],
        vec![
            instr(u64::from(OP_SUB) | FLAG_SRC1_IMM, 1, [0, 1], [0; 3]),
            call(2, 1, 1),
            instr(u64::from(OP_ADD), 3, [0, 2], [0; 3]),
            call_return(3),
        ],
        vec![call_return(0)],
    ];

    assert_eq!(run(&blocks, vec![5, 1]), [10, 4]);
}

#[test]
fn a_register_written_repeatedly_in_a_call_is_restored() {
    // The function overwrites register 5, which belongs to its caller, more than once.
    let blocks = [
        vec![
            constant(5, 7),
            call(6, 1, 0),
            record_int(6),
            record_int(5),
            ret(),
        ],
        vec![constant(5, 1), constant(5, 2), call_return(5)],
    ];

    assert_eq!(run(&blocks, vec![5]), [2, 7]);
}

#[test]
fn overlapping_arguments_are_read_before_parameters_are_written() {
    // f(a, b, swap) = if swap { f(b, a, false) } else { a - b }
    let blocks = [
        vec![
            constant(4, 10),
            constant(5, 3),
            constant(6, 1),
            call(7, 3, 0),
            record_int(7),
            ret(),
        ],
        vec![branch(2, 2, 3)],
        vec![constant(3, 0), call(4, 3, 3), call_return(4)],
        vec![instr(u64::from(OP_SUB), 3, [0, 1], [0; 3]), call_return(3)],
    ];

    assert_eq!(run(&blocks, vec![4, 5, 6, 1, 0, 3]), [-7]);
}
