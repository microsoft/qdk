// Copyright (c) Microsoft Corporation.
// Licensed under the MIT License.

#[cfg(test)]
mod tests;

use std::ops::Sub;

use qsc_data_structures::{
    attrs::Attributes,
    measurement::{JointMeasurementBasis, MeasurementBasis},
};
use rustc_hash::{FxHashMap, FxHashSet};

use crate::{
    builder,
    debug::InstructionDbgMetadata,
    rir::{Block, CallableId, CallableType, Instruction, Literal, Operand, Program},
};

/// Reindexes qubits after they have been measured or reset. This ensures there is no qubit reuse in
/// the program. As part of the pass, reset callables are removed and mresetz calls are replaced with
/// mz calls.
///
/// - Single-qubit measurements (`m`, `mx`, `my`) whose qubit is reused later in the block first
///   transfer the qubit's state, in the measurement basis, to a fresh qubit that replaces it.
/// - Joint measurements (`mxx`, `myy`, `mzz`, `mzy`) are always decomposed into a parity check on a
///   fresh ancilla, which is measured with `mz`. The measured qubits keep their IDs, since only the
///   ancilla is measured, and the native joint measurement callables are removed from the program.
///
/// Note that this pass has several assumptions:
/// 1. Only one callable has a body, which is the entry point callable.
/// 2. The entry point callable is a single block.
/// 3. No dynamic qubits are used.
///
/// The pass will panic if the input program violates any of these assumptions.
pub(crate) fn reindex_qubits(program: &mut Program) {
    validate_assumptions(program);

    // Get measurement callable IDs if they exist in the program
    let measurement_ids = MeasurementIds::from_program(program);

    let mut pass = ReindexQubitPass::new(
        measurement_ids,
        // For this calculation, qubit IDs can never be lower than zero but a program may not use
        // any qubits. Since `highest_used_id` is only needed for remapping pass and a program without any
        // qubits won't do any remapping, it's safe to treat this as 1 and let `highest_used_id` default
        // to zero.
        program.num_qubits.max(1).sub(1),
    );
    let Some((block_id, mut block)) = program.blocks.drain().next() else {
        panic!("program should have at least one block");
    };

    // Walk the block in reverse to find the measurements whose qubits are reused later, and record
    // the callables the rewrite needs. This avoids nested loops over the instructions when reindexing.
    pass.scan_for_qubit_reuse(program, &block);

    // Find or add the callables recorded by the scan: `mz`, the state-transfer and parity-check gates.
    pass.find_add_required_callables(program);

    // Perform the reindexing on the single entry block.
    pass.reindex_qubits_in_block(program, &mut block);
    program.blocks.insert(block_id, block);
    program.num_qubits = pass.highest_used_id + 1;
    if pass.rewrote {
        program.attrs |= Attributes::QdkReindexedQubits;
    }

    // All reset, mresetz functions and joint measurement calls should be removed, so remove them from the callables.
    program.callables.retain(|id, callable| {
        callable.call_type != CallableType::Reset
            && !matches!(
                pass.measurement_ids.kind(id),
                Some(MeasurementKind::Joint(_) | MeasurementKind::ResetZ)
            )
    });
}

/// Callables the pass may add to the program.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
enum CallableToAdd {
    M,
    CX,
    CY,
    H,
    S,
}

impl CallableToAdd {
    // All callables, in the order they are added to the program. The order only affects the
    // callable IDs, and so the expected output in tests.
    const GATES: [Self; 5] = [Self::M, Self::CX, Self::CY, Self::H, Self::S];

    /// The QIR name of the callable.
    fn name(self) -> &'static str {
        match self {
            Self::M => "__quantum__qis__m__body",
            Self::CX => "__quantum__qis__cx__body",
            Self::CY => "__quantum__qis__cy__body",
            Self::H => "__quantum__qis__h__body",
            Self::S => "__quantum__qis__s__body",
        }
    }
}

/// IDs of the gate callables emitted by the state transfers and parity checks, set by
/// `find_add_required_callables` for the gates the scan found to be needed.
#[derive(Default)]
struct GateIds {
    cx: Option<CallableId>,
    cy: Option<CallableId>,
    h: Option<CallableId>,
    s: Option<CallableId>,
}

/// How a measurement callable acts on its qubit arguments, in argument order.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum MeasurementKind {
    /// One qubit measured in the given basis, without reset (`m`, `mx`, `my`).
    Single(MeasurementBasis),
    /// Parity of two qubits, with one basis per qubit argument (`mxx`, `myy`, `mzz`, `mzy`).
    Joint(JointMeasurementBasis),
    /// Z measurement followed by reset (`mresetz`); always rewritten to `mz` by this pass.
    ResetZ,
}

/// Measurement callables recognized by this pass, by QIR name.
const MEASUREMENT_CALLABLES: [(&str, MeasurementKind); 8] = {
    use JointMeasurementBasis::{XX, YY, ZY, ZZ};
    use MeasurementBasis::{X, Y, Z};
    use MeasurementKind::{Joint, ResetZ, Single};
    [
        ("__quantum__qis__m__body", Single(Z)),
        ("__quantum__qis__mx__body", Single(X)),
        ("__quantum__qis__my__body", Single(Y)),
        ("__quantum__qis__mresetz__body", ResetZ),
        ("__quantum__qis__mxx__body", Joint(XX)),
        ("__quantum__qis__myy__body", Joint(YY)),
        ("__quantum__qis__mzz__body", Joint(ZZ)),
        ("__quantum__qis__mzy__body", Joint(ZY)),
    ]
};

/// The measurement callables declared in the program, keyed by callable ID.
struct MeasurementIds {
    id_map: FxHashMap<CallableId, MeasurementKind>,
    /// Kept separately because the pass emits `mz` calls directly.
    mz: Option<CallableId>,
}

impl MeasurementIds {
    /// Collects the program's measurement callables in a single scan of its callables.
    fn from_program(program: &Program) -> Self {
        let mut id_map = FxHashMap::default();
        let mut mz = None;
        for (callable_id, callable) in program.callables.iter() {
            if let Some(&(_, kind)) = MEASUREMENT_CALLABLES
                .iter()
                .find(|(name, _)| *name == callable.name)
            {
                id_map.insert(callable_id, kind);
                if kind == MeasurementKind::Single(MeasurementBasis::Z) {
                    mz = Some(callable_id);
                }
            }
        }
        Self { id_map, mz }
    }

    /// Returns the measurement kind of `call_id`, or `None` if it isn't a recognized measurement.
    fn kind(&self, call_id: CallableId) -> Option<MeasurementKind> {
        self.id_map.get(&call_id).copied()
    }

    /// Records an `mz` callable added by the pass, keeping `kind` consistent with `mz`.
    fn set_mz(&mut self, call_id: CallableId) {
        self.mz = Some(call_id);
        self.id_map
            .insert(call_id, MeasurementKind::Single(MeasurementBasis::Z));
    }
}

struct ReindexQubitPass {
    measurement_ids: MeasurementIds,
    /// Callables the rewrite needs, found by `scan_for_qubit_reuse`.
    required_gates: FxHashSet<CallableToAdd>,
    gate_ids: GateIds,
    /// Indices of single-qubit measurements whose qubit is reused later in the block.
    instrs_to_transfer: FxHashSet<usize>,
    /// Highest qubit ID used so far, including fresh qubits and ancillas added by the pass.
    highest_used_id: u32,
    /// Whether the pass changed the program: inserted gates, or replaced or removed a measurement
    /// or reset.
    rewrote: bool,
}

impl ReindexQubitPass {
    fn new(measurement_ids: MeasurementIds, highest_used_id: u32) -> Self {
        Self {
            measurement_ids,
            required_gates: FxHashSet::default(),
            gate_ids: GateIds::default(),
            instrs_to_transfer: FxHashSet::default(),
            highest_used_id,
            rewrote: false,
        }
    }

    /// Walks the block in reverse to find the single-qubit measurements whose qubits are reused later
    /// in the block, and records the callables the rewrite needs.
    fn scan_for_qubit_reuse(&mut self, program: &Program, block: &Block) {
        let mut instrs_to_reindex = FxHashSet::default();
        let mut qubits_seen: FxHashSet<u32> = FxHashSet::default();

        let instrs = &block.0;
        for (i, instr) in instrs.iter().enumerate().rev() {
            if let Instruction::Call(call_id, args, _, _) = instr {
                let callable = program.get_callable(*call_id);
                let qubits = args.iter().filter_map(|arg| match arg {
                    Operand::Literal(Literal::Qubit(id)) => Some(*id),
                    _ => None,
                });

                if let Some(kind) = self.measurement_ids.kind(*call_id) {
                    if let MeasurementKind::Single(basis) = kind
                        && qubits.clone().any(|qubit| qubits_seen.contains(&qubit))
                    {
                        use CallableToAdd::{CX, CY, H, S};
                        let gates: &[CallableToAdd] = match basis {
                            MeasurementBasis::X => &[H, CX],
                            MeasurementBasis::Y => &[H, CY, S],
                            MeasurementBasis::Z => &[CX],
                        };
                        self.required_gates.extend(gates);
                        instrs_to_reindex.insert(i);
                    }
                    if let MeasurementKind::Joint(joint_basis) = kind {
                        // Joint measurements are always reindexed to a parity check on an ancilla.
                        use CallableToAdd::{CX, CY, H, M};
                        let gates: &[CallableToAdd] = match joint_basis {
                            JointMeasurementBasis::XX => &[H, CX],
                            JointMeasurementBasis::YY => &[H, CY],
                            JointMeasurementBasis::ZZ => &[CX],
                            JointMeasurementBasis::ZY => &[CX, H, CY],
                        };
                        self.required_gates.extend(gates);
                        if self.measurement_ids.mz.is_none() {
                            self.required_gates.insert(M);
                        }
                    }
                    if MeasurementKind::ResetZ == kind && self.measurement_ids.mz.is_none() {
                        self.required_gates.insert(CallableToAdd::M);
                    }
                }

                if callable.call_type == CallableType::Reset {
                    for qubit in qubits {
                        qubits_seen.remove(&qubit);
                    }
                } else {
                    for qubit in qubits {
                        qubits_seen.insert(qubit);
                    }
                }
            }
        }
        self.instrs_to_transfer = instrs_to_reindex;
    }

    /// Finds or adds the callables recorded by `scan_for_qubit_reuse`, adding any missing ones in the
    /// order of `CallableToAdd::GATES`.
    fn find_add_required_callables(&mut self, program: &mut Program) {
        for gate in CallableToAdd::GATES {
            if !self.required_gates.contains(&gate) {
                continue;
            }
            let id =
                find_callable(program, gate.name()).unwrap_or_else(|| add_callable(program, gate));
            match gate {
                CallableToAdd::M => self.measurement_ids.set_mz(id),
                CallableToAdd::CX => self.gate_ids.cx = Some(id),
                CallableToAdd::CY => self.gate_ids.cy = Some(id),
                CallableToAdd::H => self.gate_ids.h = Some(id),
                CallableToAdd::S => self.gate_ids.s = Some(id),
            }
        }
    }

    /// Rewrites the block in a single forward pass:
    /// - Resets are dropped, and a reset qubit that was used before gets a fresh ID.
    /// - Every qubit argument is replaced with its current mapped ID.
    /// - Single-qubit measurements of reused qubits are preceded by a state transfer to a fresh qubit,
    ///   which replaces the measured qubit from then on.
    /// - `mresetz` becomes `mz`, and the measured qubit gets a fresh ID.
    /// - Joint measurements become parity checks on a fresh ancilla.
    fn reindex_qubits_in_block(&mut self, program: &Program, block: &mut Block) {
        let mut map = FxHashMap::default();
        let mut used_qubits: FxHashSet<u32> = FxHashSet::default();
        let mut next_qubit_id = self.highest_used_id + 1;
        let instrs = std::mem::take(&mut block.0);
        for (i, instr) in instrs.iter().enumerate() {
            // Assume qubits only appear in void call instructions.
            match instr {
                Instruction::Call(call_id, args, _, _)
                    if program.get_callable(*call_id).call_type == CallableType::Reset =>
                {
                    self.rewrote = true;
                    // Generate any new qubit ids and skip adding the instruction.
                    for arg in args {
                        if let Operand::Literal(Literal::Qubit(qubit_id)) = arg
                            && used_qubits.contains(qubit_id)
                        {
                            map.insert(*qubit_id, next_qubit_id);
                            next_qubit_id += 1;
                        }
                    }
                }
                Instruction::Call(call_id, args, None, metadata) => {
                    let mut ids_used = Vec::new();

                    // Map the qubit args, if any, and copy over the instruction.
                    let new_args = args
                        .iter()
                        .map(|arg| match arg {
                            Operand::Literal(Literal::Qubit(qubit_id)) => {
                                ids_used.push(*qubit_id);
                                match map.get(qubit_id) {
                                    Some(mapped_id) => {
                                        // If the qubit has already been mapped, use the mapped id.
                                        self.highest_used_id = self.highest_used_id.max(*mapped_id);
                                        Operand::Literal(Literal::Qubit(*mapped_id))
                                    }
                                    None => *arg,
                                }
                            }
                            _ => *arg,
                        })
                        .collect::<Vec<_>>();
                    used_qubits.extend(ids_used.iter());

                    if let Some(kind) = self.measurement_ids.kind(*call_id) {
                        match kind {
                            MeasurementKind::Single(basis) => {
                                if self.instrs_to_transfer.contains(&i) {
                                    self.rewrote = true;
                                    // Since the call was to m* and the qubit is reused later in the block, the new qubit replacing this
                                    // one must mirror the old qubit's state in the measurement basis. Achieve this by entangling the
                                    // qubits before the m* call (see `emit_state_transfer_instrs`).
                                    self.emit_state_transfer_instrs(
                                        block,
                                        basis,
                                        qubit_arg(&new_args, 0),
                                        next_qubit_id,
                                        metadata.as_deref(),
                                    );
                                    push_call_instr(block, *call_id, new_args, metadata.clone());
                                    self.highest_used_id = self.highest_used_id.max(next_qubit_id);
                                } else {
                                    // The call was to m* and the qubit is not reused later in the block, so there is no need to remap it at
                                    // all as this is the last operation. Skip the rest of the logic.
                                    push_call_instr(block, *call_id, new_args, metadata.clone());
                                    continue;
                                }
                            }
                            MeasurementKind::Joint(joint_basis) => {
                                self.rewrote = true;
                                // Always replace m** with a parity check on a fresh ancilla. The measured qubits are not
                                // measured directly, so they keep their IDs and need no remapping.
                                self.emit_parity_check(
                                    block,
                                    joint_basis,
                                    &new_args,
                                    next_qubit_id,
                                    metadata.clone(),
                                );
                                self.highest_used_id = self.highest_used_id.max(next_qubit_id);
                                next_qubit_id += 1;
                                continue;
                            }
                            MeasurementKind::ResetZ => {
                                self.rewrote = true;
                                push_call_instr(
                                    block,
                                    self.measurement_ids
                                        .mz
                                        .expect("MZ must be set if MResetZ is used"),
                                    new_args,
                                    metadata.clone(),
                                );
                            }
                        }
                    } else {
                        push_call_instr(block, *call_id, new_args, metadata.clone());
                    }
                    if program.get_callable(*call_id).call_type == CallableType::Measurement {
                        // Generate any new qubit ids after a measurement.
                        for arg in args {
                            if let Operand::Literal(Literal::Qubit(qubit_id)) = arg {
                                map.insert(*qubit_id, next_qubit_id);
                                next_qubit_id += 1;
                            }
                        }
                    }
                }
                _ => {
                    // Copy over the instruction.
                    block.0.push(instr.clone());
                }
            }
        }
    }

    /// Emits the gates that copy the measured qubit's state, in the measurement basis, onto a fresh
    /// qubit in |0⟩. In execution order:
    /// - X: H on the new qubit, then CNOT from the new qubit to the old qubit.
    /// - Y: H on the new qubit, CY from the new qubit to the old qubit, then S on the new qubit.
    /// - Z: CNOT from the old qubit to the new qubit.
    ///
    /// These come from rotating the Z-basis transfer into each basis and simplifying as shown below,
    /// where 1 is the old qubit and 2 is the new qubit, and operators act right to left:
    /// - X: `(H_1 H_2){CNOT}_{1,2}(H_1 I_2) = {CNOT}_{2,1}(I_1 H_2)`.
    /// - Y: `(S_1 S_2){CNOT}_{2,1}(Adj(S_1) H_2) = (I_1 S_2){CY}_{2,1}(I_1 H_2)`, using
    ///   `{CY}_{2,1} = S_1 {CNOT}_{2,1} Adj(S_1)`.
    ///
    /// # Panics
    /// Panics if the required gate IDs are not set.
    fn emit_state_transfer_instrs(
        &self,
        block: &mut Block,
        basis: MeasurementBasis,
        old_qubit_id: u32,
        new_qubit_id: u32,
        metadata: Option<&InstructionDbgMetadata>,
    ) {
        let mut emit = |gate_id: Option<CallableId>, qubits: &[u32]| {
            push_call_instr(
                block,
                gate_id.expect("gate for single-qubit measurement reindexing must be set"),
                qubits
                    .iter()
                    .map(|&q| Operand::Literal(Literal::Qubit(q)))
                    .collect(),
                metadata.copied().map(Box::new),
            );
        };
        if basis == MeasurementBasis::X || basis == MeasurementBasis::Y {
            emit(self.gate_ids.h, &[new_qubit_id]);
        }
        match basis {
            MeasurementBasis::X => {
                emit(self.gate_ids.cx, &[new_qubit_id, old_qubit_id]);
            }
            MeasurementBasis::Y => {
                emit(self.gate_ids.cy, &[new_qubit_id, old_qubit_id]);
                emit(self.gate_ids.s, &[new_qubit_id]);
            }
            MeasurementBasis::Z => {
                emit(self.gate_ids.cx, &[old_qubit_id, new_qubit_id]);
            }
        }
    }

    /// Replaces a joint measurement with a parity check: emits the parity-transfer gates onto the
    /// ancilla, then measures the ancilla with `mz` into the joint measurement's result. `new_args`
    /// are the joint measurement's remapped arguments: two qubits, then the result.
    ///
    /// # Panics
    /// Panics if the qubit arguments are not qubit literals or the required callable IDs are not set.
    fn emit_parity_check(
        &self,
        block: &mut Block,
        joint_basis: JointMeasurementBasis,
        new_args: &[Operand],
        ancilla_qubit_id: u32,
        metadata: Option<Box<InstructionDbgMetadata>>,
    ) {
        self.emit_parity_transfer_instrs(
            block,
            joint_basis,
            qubit_arg(new_args, 0),
            qubit_arg(new_args, 1),
            ancilla_qubit_id,
            metadata.as_deref(),
        );
        let mz_id = self
            .measurement_ids
            .mz
            .expect("MZ must be set if joint measurement is used");
        let ancilla_args = vec![
            Operand::Literal(Literal::Qubit(ancilla_qubit_id)),
            new_args[2], // Result ID
        ];
        push_call_instr(block, mz_id, ancilla_args, metadata);
    }

    /// Emits basis-dependent parity-transfer gates for a joint measurement, with the ancilla in |0⟩.
    /// Afterwards, the ancilla's Z value is the measured parity. In execution order:
    /// - ZZ: CNOT from the first qubit to the ancilla, then CNOT from the second qubit to the ancilla.
    /// - XX: H on the ancilla, CNOT from the ancilla to each qubit, then H on the ancilla.
    /// - YY: H on the ancilla, CY from the ancilla to each qubit, then H on the ancilla.
    /// - ZY: CNOT from the first qubit to the ancilla, H on the ancilla, CY from the ancilla to the
    ///   second qubit, then H on the ancilla.
    ///
    /// Z parity is copied onto the ancilla in the Z basis, with a CNOT onto it. X and Y parity are
    /// collected with the ancilla in the X basis, by phase kickback from a controlled X or Y on each
    /// qubit. The measured qubits' eigenstates in their measurement bases are left unchanged.
    ///
    /// # Panics
    /// Panics if the required gate IDs are not set.
    fn emit_parity_transfer_instrs(
        &self,
        block: &mut Block,
        joint_basis: JointMeasurementBasis,
        first_qubit_id: u32,
        second_qubit_id: u32,
        ancilla_qubit_id: u32,
        metadata: Option<&InstructionDbgMetadata>,
    ) {
        let GateIds { cx, cy, h, .. } = self.gate_ids;
        let mut emit = |gate: Option<CallableId>, qubits: &[u32]| {
            push_call_instr(
                block,
                gate.expect("gate should have been added"),
                qubits
                    .iter()
                    .map(|&q| Operand::Literal(Literal::Qubit(q)))
                    .collect(),
                metadata.copied().map(Box::new),
            );
        };
        match joint_basis {
            JointMeasurementBasis::XX => {
                emit(h, &[ancilla_qubit_id]);
                emit(cx, &[ancilla_qubit_id, first_qubit_id]);
                emit(cx, &[ancilla_qubit_id, second_qubit_id]);
                emit(h, &[ancilla_qubit_id]);
            }
            JointMeasurementBasis::YY => {
                emit(h, &[ancilla_qubit_id]);
                emit(cy, &[ancilla_qubit_id, first_qubit_id]);
                emit(cy, &[ancilla_qubit_id, second_qubit_id]);
                emit(h, &[ancilla_qubit_id]);
            }
            JointMeasurementBasis::ZZ => {
                emit(cx, &[first_qubit_id, ancilla_qubit_id]);
                emit(cx, &[second_qubit_id, ancilla_qubit_id]);
            }
            JointMeasurementBasis::ZY => {
                emit(cx, &[first_qubit_id, ancilla_qubit_id]);
                emit(h, &[ancilla_qubit_id]);
                emit(cy, &[ancilla_qubit_id, second_qubit_id]);
                emit(h, &[ancilla_qubit_id]);
            }
        }
    }
}

/// Appends a call to `call_id` with the given arguments and no return variable.
fn push_call_instr(
    block: &mut Block,
    call_id: CallableId,
    new_args: Vec<Operand>,
    metadata: Option<Box<InstructionDbgMetadata>>,
) {
    block
        .0
        .push(Instruction::Call(call_id, new_args, None, metadata));
}

/// Extracts the qubit ID from the argument at the specified index.
///
/// # Panics
/// Panics if the argument at the specified index is not a qubit literal.
fn qubit_arg(args: &[Operand], index: usize) -> u32 {
    match args.get(index) {
        Some(Operand::Literal(Literal::Qubit(id))) => *id,
        _ => panic!("Expected argument {index} to be a qubit literal"),
    }
}

/// Checks the pass's assumptions about the program's shape.
///
/// # Panics
/// Panics if a callable other than the entry point has a body, or the program has more than one block.
fn validate_assumptions(program: &Program) {
    // Ensure only one callable with a body exists.
    for (callable_id, callable) in program.callables.iter() {
        assert!(
            callable.body.is_none() || callable_id == program.entry,
            "Only the entry point callable should have a body"
        );
    }

    // Ensure the program is a single block, as optimized reindexing across multiple blocks is not supported.
    assert_eq!(
        program.blocks.iter().count(),
        1,
        "Reindexing qubits across multiple blocks is not supported"
    );
}

/// Returns the ID of the callable named `name`, if the program declares it.
fn find_callable(program: &Program, name: &str) -> Option<CallableId> {
    for (callable_id, callable) in program.callables.iter() {
        if callable.name == name {
            return Some(callable_id);
        }
    }
    None
}

/// Adds the declaration of `name` to the program under the next unused callable ID, and returns it.
fn add_callable(program: &mut Program, name: CallableToAdd) -> CallableId {
    let op_id = CallableId(
        program
            .callables
            .iter()
            .map(|(id, _)| id.0)
            .max()
            .expect("should be at least one callable")
            + 1,
    );
    match name {
        CallableToAdd::M => program.callables.insert(op_id, builder::m_decl()),
        CallableToAdd::CX => program.callables.insert(op_id, builder::cx_decl()),
        CallableToAdd::CY => program.callables.insert(op_id, builder::cy_decl()),
        CallableToAdd::H => program.callables.insert(op_id, builder::h_decl()),
        CallableToAdd::S => program.callables.insert(op_id, builder::s_decl()),
    }
    op_id
}
