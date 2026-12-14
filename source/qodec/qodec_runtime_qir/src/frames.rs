// Copyright (c) Microsoft Corporation.
// Licensed under the MIT License.

//! Pauli frames: Paulis a run applies exactly, rather than as gates.
//!
//! A decoder's Pauli corrections, the code's logical Pauli for a Pauli
//! instruction without a gadget, and the X that restores a measured `|1⟩`
//! without an instruction of its own, are not physical operations: they stand
//! for updates of a Pauli frame. The runner applies them as Paulis that sample
//! no noise (see [`without_noise`](qdk_simulators::action_simulators::without_noise)).
//!
//! An encoder applies a Pauli through instructions of its lower ISA, so every
//! ISA of the qodec gets frame instructions ([`with_frame_instructions`]):
//! an X and a Z on each logical qubit of each block type, without gadgets. In
//! an encoded ISA, each is lowered as the code's logical operator, through the
//! frame instructions of the ISA below, down to the bottom, where it is the
//! Pauli on the qubit. Encoders apply Paulis with these instructions alone
//! ([`frame_fixes`]), so the ISA needs no Pauli instructions of its own. A
//! correction that isn't a Pauli runs as the lower ISA's own instructions.

use qodec_runtime_recipes::{
    ActionStep, Call, CompiledSelect, Correction, Design, Fault, Fixes, FrameDecoderPlan,
    GadgetEncoderPlan, Isa, LayerBlueprint, LayerModel, Never, Operand, PauliExpr, PlanError,
    QodecModel, Resolver, ResolverFixes, Signature, Stack, Step, StepAction,
    pauli::{Pauli, PauliOp},
};
use std::sync::Arc;

/// The mnemonics of frame instructions start with this.
const PREFIX: &str = "__qdk_frame_";

/// Whether `sig` is a frame instruction.
pub(crate) fn is_frame(sig: &Signature) -> bool {
    sig.mnemonic.starts_with(PREFIX)
}

/// `isa` with a frame instruction for X and for Z on each logical qubit of
/// each block type, after its own instructions.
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
                    ..Signature::default()
                });
            }
        }
    }
    isa
}

/// `model` with frame instructions in every ISA.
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

/// The [`Fixes`] of `layer`'s encoders: a Pauli with the frame instructions
/// of its lower ISA alone, and any other step with the lower ISA's own
/// instructions, as gates.
#[must_use]
pub fn frame_fixes(layer: &LayerModel) -> Arc<dyn Fixes> {
    // Hide every other instruction from the frame resolver, without changing
    // any instruction's index: it never matches a variadic instruction.
    let mut frames = (*layer.lower).clone();
    for sig in &mut frames.instructions {
        if !is_frame(sig) {
            sig.inputs = vec![Operand {
                block: 0,
                variadic: true,
            }];
        }
    }
    Arc::new(FrameFixes {
        frames: ResolverFixes::new(Arc::new(Resolver::new(&frames)), Arc::clone(&layer.lower)),
        gates: ResolverFixes::new(
            Arc::new(Resolver::new(&layer.lower)),
            Arc::clone(&layer.lower),
        ),
    })
}

/// See [`frame_fixes`].
struct FrameFixes {
    frames: ResolverFixes,
    gates: ResolverFixes,
}

impl Fixes for FrameFixes {
    fn resolve(
        &self,
        step: &Step,
        qubits: &[(u64, usize)],
        lower_type: &dyn Fn(u64) -> usize,
    ) -> Result<Vec<(Call, CompiledSelect)>, Fault> {
        match step {
            Step::Pauli(_) => self.frames.resolve(step, qubits, lower_type),
            _ => self.gates.resolve(step, qubits, lower_type),
        }
    }
}

/// The frame decoder on each layer's gadget encoder, which applies Paulis as
/// frame updates: [`FrameDecoding`](qodec_runtime_recipes::FrameDecoding) for
/// a model with frame instructions.
#[derive(Clone, Copy, Debug, Default)]
pub struct FrameDecoding;

impl Design for FrameDecoding {
    fn layer(&self, layer: &Arc<LayerModel>) -> Result<Box<dyn LayerBlueprint>, PlanError> {
        Ok(Box::new(Stack::new(
            FrameDecoderPlan::plan(layer)?,
            GadgetEncoderPlan::<Never>::plan(layer)?.with_fixes(frame_fixes(layer)),
        )))
    }
}

/// A layer's gadget encoder that accepts corrections, and applies them as
/// frame updates.
pub fn correcting_encoder(layer: &LayerModel) -> Result<GadgetEncoderPlan<Correction>, PlanError> {
    Ok(GadgetEncoderPlan::<Correction>::plan(layer)?.with_fixes(frame_fixes(layer)))
}
