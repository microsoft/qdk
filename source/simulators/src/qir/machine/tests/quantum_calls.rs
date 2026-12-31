// Copyright (c) Microsoft Corporation.
// Licensed under the MIT License.

//! The quantum calls a context makes: each call's operands, read from
//! constants or registers, and the trap on a qubit past the program's.

use super::{batches, both, trap};
use crate::MeasurementResult::{One, Zero};
use crate::OutputRecord;
use crate::bytecode::Instruction;
use crate::bytecode::encoding::{
    FLAG_AUX0_IMM, FLAG_AUX1_IMM, FLAG_AUX2_IMM, FLAG_SRC0_IMM, OP_MEASURE, OP_PEEK_LOSS,
    OP_QUANTUM_GATE, OPID_CX, OPID_CY, OPID_CZ, OPID_H, OPID_MOVE, OPID_MRESETZ, OPID_MX, OPID_MXX,
    OPID_MY, OPID_MYY, OPID_MZ, OPID_MZY, OPID_MZZ, OPID_RX, OPID_RXX, OPID_RY, OPID_RYY, OPID_RZ,
    OPID_RZZ, OPID_S, OPID_S_ADJ, OPID_SWAP, OPID_SX, OPID_SX_ADJ, OPID_T, OPID_T_ADJ, OPID_X,
    OPID_Y, OPID_Z,
};
use crate::qir::QirTrap;
use crate::qir::test_utils::{
    SIZE, gate, joint_measure, measure, op, program, record_result, reset, ret, set,
};

/// Calls of one, two and three operands (`x`, `rx`, `cx`, `rzz`, `mz`,
/// `mzz`), their qubits, angle and result constants, and read from
/// registers.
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
    constants.extend([
        measure(OPID_MZ, 1, 2),
        joint_measure(OPID_MZZ, 1, 2, 3),
        ret(),
    ]);
    let mut registers = vec![set(0, 1), set(1, 2), set(2, angle), set(3, 2)];
    registers.extend(gates.map(from_registers));
    registers.extend([
        Instruction {
            aux0: OPID_MZ,
            aux1: 0,
            aux2: 3,
            ..op(OP_MEASURE, 0)
        },
        set(3, 3),
        Instruction {
            aux0: OPID_MZZ,
            aux1: 0,
            aux2: 1,
            aux3: 3,
            ..op(OP_MEASURE, 0)
        },
        ret(),
    ]);
    let expected = [
        "x(qubit 1), rx(qubit 1, angle 0.25), cx(qubit 1, qubit 2), \
         rzz(qubit 1, qubit 2, angle 0.25), mz(qubit 1, result 2), \
         mzz(qubit 1, qubit 2, result 3)",
    ];
    assert_eq!(batches(&program(&[&constants])), expected, "constants");
    assert_eq!(batches(&program(&[&registers])), expected, "registers");
}

/// Every gate, called on qubits 3 then 1 at an angle of 0.5: a gate's
/// quantum call has as many qubits as the gate acts on, in the program's
/// order, and an angle only for a rotation.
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
    block.push(ret());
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

/// `mxx`, `myy` and `mzz` of qubits 3 then 1, into results 0 to 2, and
/// `mzy` of qubits 2 then 0, into result 3: a joint measurement's quantum
/// call has its basis, then its two qubits in the program's order, then
/// its result.
#[test]
fn a_joint_measurement_call_has_its_basis_and_its_qubits_in_order() {
    let bytecode = program(&[&[
        joint_measure(OPID_MXX, 3, 1, 0),
        joint_measure(OPID_MYY, 3, 1, 1),
        joint_measure(OPID_MZZ, 3, 1, 2),
        joint_measure(OPID_MZY, 2, 0, 3),
        ret(),
    ]]);
    assert_eq!(
        batches(&bytecode),
        [
            "mxx(qubit 3, qubit 1, result 0), myy(qubit 3, qubit 1, result 1), \
             mzz(qubit 3, qubit 1, result 2), mzy(qubit 2, qubit 0, result 3)"
        ]
    );
}

/// `x` on qubit 3, then `mzz` of qubits 0 and 1 into result 0, from
/// constants, and of qubits 2 and 3 into result 1, from registers, both
/// recorded: each records its qubits' parity, `Zero` then `One`.
#[test]
fn a_joint_measurement_reads_its_qubits_and_result_as_run_shot_does() {
    let bytecode = program(&[&[
        gate(OPID_X, 3, 0),
        joint_measure(OPID_MZZ, 0, 1, 0),
        set(0, 2),
        set(1, 3),
        set(2, 1),
        Instruction {
            aux0: OPID_MZZ,
            aux1: 0,
            aux2: 1,
            aux3: 2,
            ..op(OP_MEASURE, 0)
        },
        record_result(0),
        record_result(1),
        ret(),
    ]]);
    let (machine, run_shot) = both(&bytecode);
    assert_eq!(
        machine,
        [OutputRecord::Result(Zero), OutputRecord::Result(One)]
    );
    // COMPATIBILITY NOTE: this behavior was present in `run_shot`
    // (bytecode/runtime.rs, `dispatch_measure`: the qubits from aux1 and
    // aux2, the result from aux3, each by its flag), hence we keep it so
    // that the machine is a drop-in replacement.
    assert_eq!(machine, run_shot, "what `run_shot` records");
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

/// Calls on two qubits, one or both read from registers. The rows
/// partition them by where the repeated qubit comes from: the first qubit's
/// register, the second's, or both registers; the last row is a one-qubit
/// gate on qubit 0, from a register, whose unused second qubit is 0, and
/// runs.
#[test]
fn a_call_on_two_qubits_given_one_twice_is_a_trap() {
    let gate_on = |flags, q1, q2| Instruction {
        aux0: OPID_CX,
        aux1: q1,
        aux2: q2,
        ..op(OP_QUANTUM_GATE, FLAG_SRC0_IMM | flags)
    };
    let joint_measure_on_registers = Instruction {
        aux0: OPID_MZZ,
        aux1: 0,
        aux2: 0,
        aux3: 1,
        ..op(OP_MEASURE, 0)
    };
    let rows = [
        ("first from a register", gate_on(FLAG_AUX2_IMM, 0, 2)),
        ("second from a register", gate_on(FLAG_AUX1_IMM, 2, 0)),
        ("both from registers", joint_measure_on_registers),
    ];
    for (row, call) in rows {
        let bytecode = program(&[&[set(0, 2), set(1, 0), call, ret()]]);
        assert_eq!(
            trap(&bytecode),
            QirTrap::SameQubitTwice {
                instruction: 2,
                qubit: 2
            },
            "{row}"
        );
    }
    let one_qubit_gate = Instruction {
        aux0: OPID_X,
        aux1: 0,
        ..op(OP_QUANTUM_GATE, FLAG_SRC0_IMM)
    };
    let bytecode = program(&[&[set(0, 0), one_qubit_gate, ret()]]);
    assert_eq!(batches(&bytecode), ["x(qubit 0)"]);
}
