// Copyright (c) Microsoft Corporation.
// Licensed under the MIT License.

//! Finds the top-ISA instructions the runner calls on a program's behalf, by
//! their actions: the preparation of a program qubit before its first use,
//! and the X that restores a measured `|1⟩`. Also finds which outcome of a
//! call reports a block it consumes.
//!
//! The rules follow the qodec spec's principle that the action is
//! authoritative: an instruction is chosen for what it does, not for its
//! name. The name only breaks ties, in favor of the QIR gate of the
//! operation, such as `__quantum__qis__x__body`.

use crate::frames::is_frame;
use qodec_runtime_recipes::{
    Isa, PauliExpr, Signature, StepAction,
    action::action_clifford,
    pauli::{Clifford, Pauli, PauliOp},
};

/// The instructions a runner calls on a program's behalf. Each is found once,
/// and its error reported only if a program needs it.
pub(crate) struct Implicit {
    /// Prepares a block's first logical qubit in `|0⟩`.
    pub prepare: Result<usize, String>,
    /// Applies X to a block's first logical qubit.
    pub flip: Result<usize, String>,
}

impl Implicit {
    pub fn find(isa: &Isa) -> Self {
        // Each program qubit is a block of the top ISA's only type.
        if let Some(ty) = isa.types.only() {
            Self {
                prepare: find_prepare(isa, ty),
                flip: find_flip(isa, ty),
            }
        } else {
            let error = format!(
                "ISA `{}` has {} block types, but each program qubit needs a block of the only one",
                isa.name,
                isa.types.len()
            );
            Self {
                prepare: Err(error.clone()),
                flip: Err(error),
            }
        }
    }
}

/// How well an instruction fits: an instruction of the ISA's own comes
/// before a frame instruction, then instructions without flags, which never
/// reject a shot, then those that touch no other logical qubit of the block.
type Rank = (bool, bool, bool);

/// The instruction that prepares logical qubit 0 of a block of type `ty` in
/// `|0⟩`: it creates the block or resets it, and every step stabilizes a
/// positive single-qubit Z. It may prepare the block's other logical qubits
/// too, since they hold no program data.
fn find_prepare(isa: &Isa, ty: usize) -> Result<usize, String> {
    let width = isa.types.caps[ty];
    let candidates = isa.instructions.iter().enumerate().filter_map(|(id, sig)| {
        if !is_static(sig) || !types_of(&sig.outputs).eq([ty]) {
            return None;
        }
        let creates = sig.inputs.is_empty();
        if !creates && !types_of(&sig.inputs).eq([ty]) {
            return None;
        }
        let mut targets = Vec::new();
        for step in &sig.action {
            let StepAction::Stabilize(paulis) = &step.action else {
                return None;
            };
            for p in paulis {
                targets.push(positive_z(p).filter(|&q| q < width)?);
            }
        }
        let mut distinct = targets.clone();
        distinct.sort_unstable();
        distinct.dedup();
        if distinct.len() != targets.len() || !targets.contains(&0) {
            return None;
        }
        let touches_others = (creates && width > 1) || targets.len() > 1;
        Some(((is_frame(sig), sig.flags > 0, touches_others), id))
    });
    choose(
        isa,
        candidates,
        "prepare",
        "a preparation of logical qubit 0 in |0>",
    )
}

/// The instruction that applies X to logical qubit 0 of a live block of type
/// `ty`, and nothing else.
fn find_flip(isa: &Isa, ty: usize) -> Result<usize, String> {
    let width = isa.types.caps[ty];
    let x = Clifford::from_pauli(&Pauli::single(0, PauliOp::X), width).ok();
    let candidates = isa.instructions.iter().enumerate().filter_map(|(id, sig)| {
        let in_place = types_of(&sig.inputs).eq([ty]) && types_of(&sig.outputs).eq([ty]);
        (in_place && is_static(sig) && !sig.action.is_empty())
            .then(|| action_clifford(&sig.action, width))
            .flatten()
            .filter(|c| Some(c) == x.as_ref())
            .map(|_| ((is_frame(sig), sig.flags > 0, false), id))
    });
    choose(isa, candidates, "x", "an X on logical qubit 0")
}

/// The best-ranked candidate. Among equals, the QIR gate of `operation`
/// wins; otherwise the choice is ambiguous.
fn choose(
    isa: &Isa,
    candidates: impl Iterator<Item = (Rank, usize)>,
    operation: &str,
    description: &str,
) -> Result<usize, String> {
    let candidates: Vec<(Rank, usize)> = candidates.collect();
    let Some(best) = candidates.iter().map(|(rank, _)| *rank).min() else {
        return Err(format!(
            "ISA `{}` has no instruction whose action is {description}",
            isa.name
        ));
    };
    let chosen: Vec<usize> = candidates
        .into_iter()
        .filter(|(rank, _)| *rank == best)
        .map(|(_, id)| id)
        .collect();
    if let [id] = chosen[..] {
        return Ok(id);
    }
    let gate = format!("__quantum__qis__{operation}__body");
    chosen
        .iter()
        .copied()
        .find(|&id| isa.instructions[id].mnemonic == gate)
        .ok_or_else(|| {
            let names: Vec<&str> = chosen
                .iter()
                .map(|&id| isa.instructions[id].mnemonic.as_str())
                .collect();
            format!(
                "ISA `{}` has several instructions whose action is {description}: {}",
                isa.name,
                names.join(", ")
            )
        })
}

/// The outcome of a call of `sig` that reports logical Z of the qubit at flat
/// index `offset`, which the call consumes: an `observe` of a positive
/// single-qubit Z there. `None` if there is none, or if the action is not
/// made of such measurements and fixed steps.
pub(crate) fn consumed_outcome(sig: &Signature, offset: usize) -> Option<usize> {
    let mut measured = Vec::new();
    for step in &sig.action {
        if step.guarded() {
            return None;
        }
        match &step.action {
            StepAction::Observe(paulis) => {
                for p in paulis {
                    measured.push(positive_z(p)?);
                }
            }
            StepAction::Stabilize(paulis) => {
                for p in paulis {
                    positive_z(p)?;
                }
            }
            StepAction::Pauli(PauliExpr::Param(_))
            | StepAction::Rotate {
                pauli: PauliExpr::Param(_),
                ..
            } => return None,
            StepAction::Clifford(_) | StepAction::Pauli(_) | StepAction::Rotate { .. } => {}
        }
    }
    measured.iter().position(|&q| q == offset)
}

/// The qubit of a literal, positive, single-qubit Z.
fn positive_z(p: &PauliExpr) -> Option<usize> {
    match p {
        PauliExpr::Literal(p) if !p.negative => match p.terms() {
            [(q, PauliOp::Z)] => Some(*q),
            _ => None,
        },
        _ => None,
    }
}

/// Whether a call of `sig` always does the same: no variadic operands, no
/// parameters, no guarded steps and no Paulis named by a parameter.
fn is_static(sig: &Signature) -> bool {
    let literal = |p: &PauliExpr| matches!(p, PauliExpr::Literal(_));
    sig.parameters.is_empty()
        && !sig.inputs.iter().chain(&sig.outputs).any(|o| o.variadic)
        && sig.action.iter().all(|step| {
            !step.guarded()
                && match &step.action {
                    StepAction::Clifford(_) => true,
                    StepAction::Pauli(p) | StepAction::Rotate { pauli: p, .. } => literal(p),
                    StepAction::Observe(paulis) | StepAction::Stabilize(paulis) => {
                        paulis.iter().all(literal)
                    }
                }
        })
}

fn types_of(operands: &[qodec_runtime_recipes::Operand]) -> impl Iterator<Item = usize> + '_ {
    operands.iter().map(|o| o.block)
}
