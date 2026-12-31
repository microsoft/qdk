// Copyright (c) Microsoft Corporation.
// Licensed under the MIT License.

//! Which operation each quantum instruction of a [`QirProgram`] names.
//! What building a program refuses is tested in `check/tests.rs`.

use crate::bytecode::encoding::{OPID_CX, OPID_H};
use crate::bytecode::{AdaptiveProgram, Op};
use crate::qir::test_utils::{copy_of, gate, program, ret};
use crate::qir::{QirCall, QirGate, QirMachine, QirProgram, QirStop};

/// Builds `bytecode`, which has no fault.
fn built(bytecode: &AdaptiveProgram<u64>) -> QirProgram {
    QirProgram::new(copy_of(bytecode)).expect("the program has no fault")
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
