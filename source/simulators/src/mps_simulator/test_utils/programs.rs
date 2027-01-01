// Copyright (c) Microsoft Corporation.
// Licensed under the MIT License.

//! The tests' programs, written in the Adaptive Profile bytecode block by
//! block, and the writer they use. Most instructions name their qubits and
//! results by constants, as the Python pass writes most of them; a few
//! read a qubit from a register, as a loop over an array does.

use crate::bytecode::{AdaptiveProgram, Block, Instruction, Op};
use crate::qir::QirProgram;

use crate::bytecode::encoding::{
    FLAG_AUX0_IMM, FLAG_AUX1_IMM, FLAG_AUX2_IMM, FLAG_AUX3_IMM, FLAG_DST_IMM, FLAG_SRC0_IMM,
    FLAG_SRC1_IMM, ICMP_ULT, OP_ADD, OP_BRANCH, OP_ICMP, OP_JUMP, OP_MEASURE, OP_MOV,
    OP_QUANTUM_GATE, OP_READ_RESULT, OP_READOUT_NOISE, OP_RECORD_OUTPUT, OP_RESET, OP_RET,
    OPID_CORRELATED_NOISE, OPID_CX, OPID_H, OPID_MZ, OPID_RESETZ, OPID_X,
};

/// A program of `blocks`, the first its entry block, on `qubits` qubits,
/// with as many results and registers, built.
pub(crate) fn program(qubits: u32, blocks: &[&[Instruction<u64>]]) -> QirProgram {
    program_with(qubits, qubits.max(1), blocks)
}

/// The bytecode of a program of `blocks`, the first its entry block, on
/// `qubits` qubits, with as many results and registers.
pub(crate) fn bytecode(qubits: u32, blocks: &[&[Instruction<u64>]]) -> AdaptiveProgram<u64> {
    bytecode_with(qubits, qubits.max(1), blocks)
}

/// A program of `blocks`, the first its entry block, on `qubits` qubits,
/// with `results` results and as many registers as either, built.
pub(crate) fn program_with(
    qubits: u32,
    results: u32,
    blocks: &[&[Instruction<u64>]],
) -> QirProgram {
    QirProgram::new(bytecode_with(qubits, results, blocks))
        .expect("the test's program has no fault")
}

/// The bytecode of [`program_with`]'s program.
fn bytecode_with(
    qubits: u32,
    results: u32,
    blocks: &[&[Instruction<u64>]],
) -> AdaptiveProgram<u64> {
    let mut instructions = Vec::new();
    let mut block_table = Vec::new();
    for block in blocks {
        block_table.push(Block {
            instr_offset: instructions.len() as u64,
            instr_count: block.len() as u64,
        });
        instructions.extend_from_slice(block);
    }
    AdaptiveProgram {
        num_qubits: qubits,
        num_results: results,
        num_registers: qubits.max(results).max(1),
        entry_block: 0,
        instructions,
        block_table,
        function_table: Vec::new(),
        phi_entries: Vec::new(),
        switch_cases: Vec::new(),
        call_args: Vec::new(),
        constant_data: Vec::new(),
        // One operation per id, at the index of its id.
        quantum_ops: (0..=OPID_CORRELATED_NOISE)
            .map(|op_id| Op::from_tuple((op_id, 0, 0, 0, 0)))
            .collect(),
    }
}

/// An instruction of `opcode` whose fields are zero and, but for those
/// `flags` marks constant, registers.
fn op(opcode: u8, flags: u64) -> Instruction<u64> {
    Instruction {
        opcode: u64::from(opcode) | flags,
        ..Instruction::default()
    }
}

/// The gate of operation id `operation` on qubit `q1` (and `q2`, for a
/// two-qubit gate), with the angle `angle` (read by a rotation only).
pub(crate) fn gate(operation: u64, q1: u64, q2: u64, angle: f64) -> Instruction<u64> {
    Instruction {
        src0: angle.to_bits(),
        aux0: operation,
        aux1: q1,
        aux2: q2,
        ..op(
            OP_QUANTUM_GATE,
            FLAG_SRC0_IMM | FLAG_AUX1_IMM | FLAG_AUX2_IMM,
        )
    }
}

/// A one-qubit gate of operation id `operation`, with no angle.
pub(crate) fn gate1(operation: u64, qubit: u64) -> Instruction<u64> {
    gate(operation, qubit, 0, 0.0)
}

/// A two-qubit gate of operation id `operation`, with no angle.
pub(crate) fn gate2(operation: u64, q1: u64, q2: u64) -> Instruction<u64> {
    gate(operation, q1, q2, 0.0)
}

/// The two-qubit gate of operation id `operation` (no angle) on the qubits
/// held in registers `r1` and `r2`.
pub(crate) fn gate2_from_registers(operation: u64, r1: u64, r2: u64) -> Instruction<u64> {
    Instruction {
        aux0: operation,
        aux1: r1,
        aux2: r2,
        ..op(OP_QUANTUM_GATE, FLAG_SRC0_IMM)
    }
}

/// Register `dst` set to register `src` plus `constant`.
pub(crate) fn add(dst: u64, src: u64, constant: u64) -> Instruction<u64> {
    Instruction {
        dst,
        src0: src,
        src1: constant,
        ..op(OP_ADD, FLAG_SRC1_IMM)
    }
}

/// Register `dst` set to 1 when register `src` is below `constant`
/// (unsigned), to 0 otherwise.
pub(crate) fn below(dst: u64, src: u64, constant: u64) -> Instruction<u64> {
    Instruction {
        dst,
        src0: src,
        src1: constant,
        ..op(OP_ICMP, FLAG_SRC1_IMM | (u64::from(ICMP_ULT) << 8))
    }
}

/// The measurement of operation id `operation` (`mz`, `mresetz`, `mx` or
/// `my`) of `qubit` into `result`.
pub(crate) fn measure(operation: u64, qubit: u64, result: u64) -> Instruction<u64> {
    Instruction {
        aux0: operation,
        aux1: qubit,
        aux2: result,
        ..op(OP_MEASURE, FLAG_AUX1_IMM | FLAG_AUX2_IMM)
    }
}

/// `mz` of `qubit` into the result of the same number.
pub(crate) fn mz(qubit: u64) -> Instruction<u64> {
    measure(OPID_MZ, qubit, qubit)
}

/// The joint measurement of operation id `operation` (`mxx`, `myy`, `mzz`
/// or `mzy`) of qubits `q1` and `q2` into `result`.
pub(crate) fn joint_measure(operation: u64, q1: u64, q2: u64, result: u64) -> Instruction<u64> {
    Instruction {
        aux0: operation,
        aux1: q1,
        aux2: q2,
        aux3: result,
        ..op(OP_MEASURE, FLAG_AUX1_IMM | FLAG_AUX2_IMM | FLAG_AUX3_IMM)
    }
}

/// The reset of `qubit`.
pub(crate) fn reset(qubit: u64) -> Instruction<u64> {
    Instruction {
        aux0: OPID_RESETZ,
        aux1: qubit,
        ..op(OP_RESET, FLAG_AUX1_IMM)
    }
}

/// Readout noise on `result`, which reads each value as the other with
/// probability `flip`.
pub(crate) fn readout_noise(flip: f64, result: u64) -> Instruction<u64> {
    Instruction {
        aux0: flip.to_bits(),
        aux1: flip.to_bits(),
        aux2: result,
        ..op(
            OP_READOUT_NOISE,
            FLAG_AUX0_IMM | FLAG_AUX1_IMM | FLAG_AUX2_IMM,
        )
    }
}

/// Register `register` set to `value`.
pub(crate) fn set(register: u64, value: u64) -> Instruction<u64> {
    Instruction {
        dst: register,
        src0: value,
        ..op(OP_MOV, FLAG_SRC0_IMM)
    }
}

/// `result` read into register `register`.
pub(crate) fn read_result(register: u64, result: u64) -> Instruction<u64> {
    Instruction {
        dst: register,
        src0: result,
        ..op(OP_READ_RESULT, FLAG_SRC0_IMM)
    }
}

/// A branch to `taken` when register `condition` holds 1, to `other` when
/// it holds 0; a trap when it holds anything else.
pub(crate) fn branch(condition: u64, taken: u64, other: u64) -> Instruction<u64> {
    Instruction {
        src0: condition,
        aux0: taken,
        aux1: other,
        ..op(OP_BRANCH, 0)
    }
}

/// A jump to `block`.
pub(crate) fn jump(block: u64) -> Instruction<u64> {
    Instruction {
        dst: block,
        ..op(OP_JUMP, 0)
    }
}

/// The output of `result` recorded.
pub(crate) fn record_result(result: u64) -> Instruction<u64> {
    Instruction {
        src0: result,
        ..op(OP_RECORD_OUTPUT, FLAG_SRC0_IMM)
    }
}

/// The program's return, with exit code 0.
pub(crate) fn ret() -> Instruction<u64> {
    op(OP_RET, FLAG_DST_IMM)
}

/// A coin (`h` and `mz` of qubit 0, into result 0) whose value is copied
/// by a branch: on 1, an `x` flips qubit 1, which is then read into its
/// result. Every shot records the coin twice; the shots that read 0 and
/// those that read 1 run different second batches.
pub(crate) fn coin_copied_by_a_branch() -> QirProgram {
    let (flip, join) = (1, 2);
    program(
        2,
        &[
            &[
                gate1(OPID_H, 0),
                mz(0),
                read_result(0, 0),
                branch(0, flip, join),
            ],
            &[gate1(OPID_X, 1), jump(join)],
            &[mz(1), record_result(0), record_result(1), ret()],
        ],
    )
}

/// `coins` coins: `h` and `mz` of each qubit, into its result, all in one
/// batch. Every shot records its coins' values.
pub(crate) fn coins(coins: u32) -> QirProgram {
    let mut block: Vec<_> = (0..u64::from(coins))
        .flat_map(|qubit| [gate1(OPID_H, qubit), mz(qubit)])
        .collect();
    block.push(ret());
    program(coins, &[&block])
}

/// Three Bell pairs, on qubits `i` and `i + 3` for `i` below 3, made by a
/// loop whose `cx` reads both qubits from registers, then each qubit
/// measured. Every shot records each pair's two values equal.
pub(crate) fn bell_pairs_from_registers_in_a_loop() -> QirProgram {
    let (counter, partner, again) = (0, 1, 2);
    let (pair, measure_all) = (1, 2);
    let mut measures: Vec<_> = (0..6).map(mz).collect();
    measures.push(ret());
    program(
        6,
        &[
            &[
                gate1(OPID_H, 0),
                gate1(OPID_H, 1),
                gate1(OPID_H, 2),
                set(counter, 0),
                jump(pair),
            ],
            &[
                add(partner, counter, 3),
                gate2_from_registers(OPID_CX, counter, partner),
                add(counter, counter, 1),
                below(again, counter, 3),
                branch(again, pair, measure_all),
            ],
            &measures,
        ],
    )
}
