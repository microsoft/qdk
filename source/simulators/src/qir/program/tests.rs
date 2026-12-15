// Copyright (c) Microsoft Corporation.
// Licensed under the MIT License.

//! What a [`QirProgram`] tells about its qubits and its two-qubit gates,
//! each gate counted once, whether a shot runs it many times or never; and
//! which operation each quantum instruction names. What building a program
//! refuses is tested in `check/tests.rs`.

use crate::bytecode::encoding::{
    FLAG_AUX1_IMM, FLAG_AUX2_IMM, FLAG_SRC0_IMM, OP_QUANTUM_GATE, OP_READ_RESULT, OPID_CX, OPID_H,
    OPID_MZ, OPID_RZZ,
};
use crate::bytecode::{AdaptiveProgram, Instruction, Op};
use crate::qir::test_utils::{SIZE, branch, copy_of, gate, jump, measure, op, program, ret};
use crate::qir::{QirCall, QirGate, QirMachine, QirProgram, QirStop, TwoQubitGate};

/// Builds `bytecode`, which has no fault.
fn built(bytecode: &AdaptiveProgram<u64>) -> QirProgram {
    QirProgram::new(copy_of(bytecode)).expect("the program has no fault")
}

/// An instruction of `opcode` reading the constant result 0 into
/// register 0.
fn reads(opcode: u8) -> Instruction<u64> {
    op(opcode, FLAG_SRC0_IMM)
}

/// A Bell pair, measured.
#[test]
fn a_program_has_its_bytecode_s_qubits() {
    let bytecode = program(&[&[
        gate(OPID_H, 0, 0),
        gate(OPID_CX, 0, 1),
        measure(OPID_MZ, 0, 0),
        measure(OPID_MZ, 1, 1),
        ret(),
    ]]);
    assert_eq!(built(&bytecode).qubits(), SIZE);
}

/// A program laid out as the compiler lays it out: its operation table
/// holds an entry for each quantum instruction, in the order it emits
/// them, here a `cx` then an `h`; so the instructions name their operations
/// by their places in the table (0 and 1), not by their ids. A shot's
/// batch holds the `cx`, then the `h`.
#[test]
fn a_quantum_instruction_s_operation_is_the_one_at_its_place_in_the_table() {
    let (cx, h) = (0, 1);
    let mut bytecode = program(&[&[gate(cx, 0, 1), gate(h, 0, 0), ret()]]);
    bytecode.quantum_ops = vec![
        Op::from_tuple((OPID_CX, 0, 0, 0, 0)),
        Op::from_tuple((OPID_H, 0, 0, 0, 0)),
    ];
    let program = built(&bytecode);
    let machine = QirMachine::new(&program);
    let mut context = machine.start_shot();
    let calls = [
        QirCall::Gate {
            gate: QirGate::Cx,
            qubits: (0, Some(1)),
            angle: None,
        },
        QirCall::Gate {
            gate: QirGate::H,
            qubits: (0, None),
            angle: None,
        },
    ];
    assert_eq!(
        machine.resume(&mut context, &[]),
        Ok(QirStop::Batch(&calls))
    );
}

/// A program whose first block, in the block table, is laid out after the
/// entry block: its gates are listed in the table's order.
#[test]
fn two_qubit_gates_are_listed_in_the_order_of_the_blocks() {
    let mut bytecode = program(&[
        &[gate(OPID_CX, 0, 1), jump(0)],
        &[gate(OPID_CX, 2, 3), ret()],
    ]);
    bytecode.block_table.swap(0, 1);
    bytecode.entry_block = 1;
    assert_eq!(
        built(&bytecode).two_qubit_gates(),
        [
            TwoQubitGate::Known { q1: 2, q2: 3 },
            TwoQubitGate::Known { q1: 0, q2: 1 },
        ]
    );
}

/// A program running a `cx` in a loop and an `rzz` in a block no shot
/// reaches, beside one-qubit gates and measurements: each two-qubit gate
/// is listed once, with its qubits in its operand order.
#[test]
fn two_qubit_gates_are_listed_once_each_in_operand_order() {
    let bytecode = program(&[
        &[gate(OPID_H, 0, 0), jump(1)],
        &[
            gate(OPID_CX, 2, 1),
            measure(OPID_MZ, 1, 0),
            reads(OP_READ_RESULT),
            branch(0, 1, 3),
        ],
        &[gate(OPID_RZZ, 3, 0), ret()],
        &[ret()],
    ]);
    assert_eq!(
        built(&bytecode).two_qubit_gates(),
        [
            TwoQubitGate::Known { q1: 2, q2: 1 },
            TwoQubitGate::Known { q1: 3, q2: 0 },
        ]
    );
}

/// Two-qubit gates whose first or second qubit is held in a register.
#[test]
fn a_two_qubit_gate_on_a_register_s_qubit_is_known_only_in_a_shot() {
    let bytecode = program(&[&[
        Instruction {
            aux0: OPID_CX,
            aux2: 1,
            ..op(OP_QUANTUM_GATE, FLAG_SRC0_IMM | FLAG_AUX2_IMM)
        },
        Instruction {
            aux0: OPID_CX,
            aux1: 1,
            ..op(OP_QUANTUM_GATE, FLAG_SRC0_IMM | FLAG_AUX1_IMM)
        },
        ret(),
    ]]);
    assert_eq!(
        built(&bytecode).two_qubit_gates(),
        [TwoQubitGate::FromRegisters, TwoQubitGate::FromRegisters]
    );
}
