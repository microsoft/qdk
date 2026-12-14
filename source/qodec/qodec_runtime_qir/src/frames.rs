// Copyright (c) Microsoft Corporation.
// Licensed under the MIT License.

//! Pauli frames: Paulis a run applies without sampling noise, rather than as
//! physical gates.
//!
//! A decoder's Pauli corrections, the code's logical Pauli for a Pauli
//! instruction without a gadget, and the X that restores a measured `|1⟩`
//! without an instruction of its own, stand for updates of a Pauli frame.
//!
//! An encoder applies a Pauli through instructions of its lower ISA, so every
//! ISA of the qodec gets [`Signature::noiseless`] frame instructions
//! ([`with_frame_instructions`]): an X and a Z on each logical qubit of each
//! block type, without gadgets. [`GadgetEncoderPlan::plan`](qodec_runtime::GadgetEncoderPlan::plan)
//! resolves Pauli steps through those instructions alone, down to the bottom
//! ISA, where [`ActionTranslator`](qodec_runtime::ActionTranslator) emits
//! noiseless [`ActionOp::Pauli`](qodec_runtime::ActionOp::Pauli) operations.

use qodec_runtime::{
    ActionStep, Isa, LayerModel, Operand, PauliExpr, QodecModel, Signature, StepAction,
    pauli::{Pauli, PauliOp},
};
use std::sync::Arc;

/// The mnemonics of synthetic frame instructions start with this.
const PREFIX: &str = "__qdk_frame_";

/// `isa` with a noiseless frame instruction for X and for Z on each logical
/// qubit of each block type, after its own instructions.
fn extend(isa: &Isa) -> Isa {
    let mut isa = isa.clone();
    for (t, name) in isa.types.names.clone().iter().enumerate() {
        for q in 0..isa.types.caps[t] {
            for op in [PauliOp::X, PauliOp::Z] {
                let operand = Operand {
                    block: t,
                    variadic: false,
                };
                isa.instructions.push(Signature {
                    mnemonic: format!("{PREFIX}{}_{name}_{q}__", op.lower()),
                    inputs: vec![operand.clone()],
                    outputs: vec![operand],
                    action: vec![ActionStep {
                        condition: None,
                        action: StepAction::Pauli(PauliExpr::Literal(Pauli::single(q, op))),
                    }],
                    noiseless: true,
                    ..Signature::default()
                });
            }
        }
    }
    isa
}

/// `model` with noiseless frame instructions in every ISA.
#[must_use]
pub fn with_frame_instructions(model: &QodecModel) -> QodecModel {
    let top = Arc::new(extend(&model.top));
    let mut upper = Arc::clone(&top);
    let mut layers = Vec::with_capacity(model.layers.len());
    for layer in &model.layers {
        let lower = Arc::new(extend(&layer.lower));
        let mut gadget_of = layer.gadget_of.clone();
        gadget_of.resize(upper.instructions.len(), None);
        layers.push(Arc::new(LayerModel {
            upper,
            lower: Arc::clone(&lower),
            codes: layer.codes.clone(),
            gadgets: layer.gadgets.clone(),
            gadget_of,
        }));
        upper = lower;
    }
    QodecModel {
        layers,
        top,
        bottom: upper,
    }
}
