// Copyright (c) Microsoft Corporation.
// Licensed under the MIT License.

use super::{CallSource, PreparedQuantumCalls};
use crate::qir::program::check::CheckedCall;
use crate::qir::quantum_instruction_encoding::{CallOperand, CallOperands};
use crate::qir::{QirCall, QirGate, QirInstruction};

/// A program pushed in parts, as a stream would push it, may end a part
/// inside a run of prebuilt calls. Here the part is `H q0; CX q0 q1`, cut
/// from `H q0; CX q0 q1; RET` before its `RET`, which would end the run.
/// Finishing the part ends the run, so a context at `H` appends both calls
/// as one slice.
#[test]
fn finishing_a_part_ended_inside_a_run_ends_the_run() {
    let mut calls = PreparedQuantumCalls::with_capacity(2);
    calls.push(Some(&gate(QirGate::H, [0, 0])));
    calls.push(Some(&gate(QirGate::Cx, [0, 1])));
    let calls = calls.finish();

    let Some(&CallSource::Prebuilt { first, end, .. }) = calls.source(0) else {
        panic!("precondition: H's call is prebuilt");
    };
    assert_eq!(
        calls.prebuilt(0, first, end),
        [
            QirCall::Gate {
                gate: QirGate::H,
                qubits: (0, None),
                angle: None,
            },
            QirCall::Gate {
                gate: QirGate::Cx,
                qubits: (0, Some(1)),
                angle: None,
            },
        ],
    );
}

/// The call of `gate` on the constant `qubits`, as the check decodes it;
/// a one-qubit gate's second qubit is not read.
fn gate(gate: QirGate, [first, second]: [u32; 2]) -> CheckedCall {
    CheckedCall {
        instruction: QirInstruction::Gate(gate),
        operands: CallOperands {
            qubits: [CallOperand::Known(first), CallOperand::Known(second)],
            ..CallOperands::NONE
        },
    }
}
