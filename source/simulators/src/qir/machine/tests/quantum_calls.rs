// Copyright (c) Microsoft Corporation.
// Licensed under the MIT License.

//! The quantum calls a context makes: each call's operands, read from
//! constants or registers, and the trap on a qubit past the program's.

use super::{batches, trap};
use crate::bytecode::Instruction;
use crate::bytecode::encoding::{
    FLAG_AUX0_IMM, FLAG_AUX1_IMM, FLAG_AUX2_IMM, FLAG_SRC0_IMM, OP_MEASURE, OP_PEEK_LOSS,
    OP_QUANTUM_GATE, OPID_CX, OPID_CY, OPID_CZ, OPID_H, OPID_MOVE, OPID_MRESETZ, OPID_MX, OPID_MY,
    OPID_MZ, OPID_RX, OPID_RXX, OPID_RY, OPID_RYY, OPID_RZ, OPID_RZZ, OPID_S, OPID_S_ADJ,
    OPID_SWAP, OPID_SX, OPID_SX_ADJ, OPID_T, OPID_T_ADJ, OPID_X, OPID_Y, OPID_Z,
};
use crate::qir::QirTrap;
use crate::qir::test_utils::{SIZE, gate, measure, op, program, reset, ret, set};

/// Calls of one, two and three operands (`x`, `rx`, `cx`, `rzz`, `mz`),
/// their qubits, angle and result constants, and read from registers.
#[test]
fn a_quantum_call_has_its_operands_values_constant_or_from_registers() {
    let angle = 0.25f64.to_bits();
    let constant = |op_id| Instruction {
        src0: angle,
        aux0: op_id,
        aux1: 1,
        aux2: 2,
        ..op(
            OP_QUANTUM_GATE,
            FLAG_SRC0_IMM | FLAG_AUX1_IMM | FLAG_AUX2_IMM,
        )
    };
    let from_registers = |op_id| Instruction {
        src0: 2,
        aux0: op_id,
        aux1: 0,
        aux2: 1,
        ..op(OP_QUANTUM_GATE, 0)
    };
    let gates = [OPID_X, OPID_RX, OPID_CX, OPID_RZZ];
    let mut constants: Vec<_> = gates.map(constant).into();
    constants.extend([measure(OPID_MZ, 1, 2), ret()]);
    let mut registers = vec![set(0, 1), set(1, 2), set(2, angle), set(3, 2)];
    registers.extend(gates.map(from_registers));
    registers.extend([
        Instruction {
            aux0: OPID_MZ,
            aux1: 0,
            aux2: 3,
            ..op(OP_MEASURE, 0)
        },
        ret(),
    ]);
    let expected = [
        "x(qubit 1), rx(qubit 1, angle 0.25), cx(qubit 1, qubit 2), \
         rzz(qubit 1, qubit 2, angle 0.25), mz(qubit 1, result 2)",
    ];
    assert_eq!(batches(&program(&[&constants])), expected, "constants");
    assert_eq!(batches(&program(&[&registers])), expected, "registers");
}

/// Every gate, called on qubits 3 then 1 at an angle of 0.5,
/// and `cx` on qubit 2 twice: a gate's quantum call has as many qubits as
/// the gate
/// acts on, in the program's order and not checked distinct, and an angle
/// only for a rotation.
#[test]
fn a_gate_call_has_its_gate_s_qubits_in_order_and_an_angle_only_for_a_rotation() {
    let called = |op_id, q1, q2| Instruction {
        src0: 0.5f64.to_bits(),
        aux0: op_id,
        aux1: q1,
        aux2: q2,
        ..op(
            OP_QUANTUM_GATE,
            FLAG_SRC0_IMM | FLAG_AUX1_IMM | FLAG_AUX2_IMM,
        )
    };
    let gates = [
        OPID_X,
        OPID_Y,
        OPID_Z,
        OPID_H,
        OPID_S,
        OPID_S_ADJ,
        OPID_T,
        OPID_T_ADJ,
        OPID_SX,
        OPID_SX_ADJ,
        OPID_RX,
        OPID_RY,
        OPID_RZ,
        OPID_CX,
        OPID_CZ,
        OPID_RXX,
        OPID_RYY,
        OPID_RZZ,
        OPID_SWAP,
        OPID_CY,
    ];
    let mut block: Vec<_> = gates.iter().map(|&op_id| called(op_id, 3, 1)).collect();
    block.extend([called(OPID_CX, 2, 2), ret()]);
    let expected = [
        "x(qubit 3)",
        "y(qubit 3)",
        "z(qubit 3)",
        "h(qubit 3)",
        "s(qubit 3)",
        "s_adj(qubit 3)",
        "t(qubit 3)",
        "t_adj(qubit 3)",
        "sx(qubit 3)",
        "sx_adj(qubit 3)",
        "rx(qubit 3, angle 0.5)",
        "ry(qubit 3, angle 0.5)",
        "rz(qubit 3, angle 0.5)",
        "cx(qubit 3, qubit 1)",
        "cz(qubit 3, qubit 1)",
        "rxx(qubit 3, qubit 1, angle 0.5)",
        "ryy(qubit 3, qubit 1, angle 0.5)",
        "rzz(qubit 3, qubit 1, angle 0.5)",
        "swap(qubit 3, qubit 1)",
        "cy(qubit 3, qubit 1)",
        "cx(qubit 2, qubit 2)",
    ];
    assert_eq!(batches(&program(&[&block])), [expected.join(", ")]);
}

/// `move`, `mresetz`, `mx`, `my`, `reset` and a loss check, each on
/// qubit 2, the measurements into results 1, 0 and 2 and the check into
/// result 3: each quantum call has the operands its instruction takes, in
/// their order.
#[test]
fn a_quantum_call_that_is_no_gate_has_its_instruction_s_operands() {
    let bytecode = program(&[&[
        gate(OPID_MOVE, 2, 0),
        measure(OPID_MRESETZ, 2, 1),
        measure(OPID_MX, 2, 0),
        measure(OPID_MY, 2, 2),
        reset(2),
        Instruction {
            aux0: 2,
            aux1: 3,
            ..op(OP_PEEK_LOSS, FLAG_AUX0_IMM | FLAG_AUX1_IMM)
        },
        ret(),
    ]]);
    assert_eq!(
        batches(&bytecode),
        [
            "move(qubit 2), mresetz(qubit 2, result 1), mx(qubit 2, result 0), \
             my(qubit 2, result 2), reset(qubit 2), \
             peek_loss(qubit 2, result 3)"
        ]
    );
}

/// A gate on the qubit just past the program's, held in a register, and on
/// the qubit 2^32 + 1, which is not qubit 1 cut to 32 bits.
#[test]
fn a_qubit_past_the_program_s_is_a_trap() {
    let gate_on_register = Instruction {
        aux0: OPID_X,
        aux1: 0,
        ..op(OP_QUANTUM_GATE, FLAG_SRC0_IMM)
    };
    for qubit in [SIZE.into(), (1 << 32) + 1] {
        let bytecode = program(&[&[set(0, qubit), gate_on_register, ret()]]);
        assert_eq!(
            trap(&bytecode),
            QirTrap::NoSuchQubit {
                instruction: 1,
                qubit,
                qubits: SIZE
            },
            "qubit {qubit}"
        );
    }
}
