// Copyright (c) Microsoft Corporation.
// Licensed under the MIT License.

use super::{
    read,
    spec::{self, compile_select, encode_arg, matches},
};
use qodec::{InstructionSet, Qodec, SelectPattern};
use qodec_runtime::{
    ActionOp, ActionTranslator, Adapter, BasicReadout, BlockRef, Blueprint, Call, Compiler,
    CompilerPlan, Composition, Correction, Design, Encoder, Executor, Fault, FaultKind,
    FrameDecoder, FrameDecoderPlan, FrameDecoding, GadgetEncoder, GadgetEncoderPlan, Generator,
    Guard, Isa, LayerBlueprint, LayerModel, Lower, Never, OwnedParam, Passive, PlanError,
    QodecLayer, QodecPlan, QodecRuntimeError, Record, Reply, Resources, Rounds, Runtime, Status,
    Step, TypeChecker, UntilReadyPlan,
    action::Predicate,
    check_pauli_corrections, compose, from_fn,
    parity::{Basis, Parity},
    pauli::{Pauli, PauliOp},
    resolver::Resolver,
    runtime as shot,
};
use rustc_hash::FxHashMap;
use smallvec::SmallVec;
use std::{cell::RefCell, collections::VecDeque, fmt::Write as _, sync::Arc};

/// Runs `input` on an executor and returns what it appends, in a fresh buffer.
trait Answer<T, E>: Executor<Output = Vec<T>, ReturnTy = Result<(), E>> {
    fn answer(&mut self, input: Self::Input) -> Result<Vec<T>, E> {
        let mut output = Vec::new();
        self.execute(input, &mut output).map(|()| output)
    }
}

impl<T, E, X: Executor<Output = Vec<T>, ReturnTy = Result<(), E>> + ?Sized> Answer<T, E> for X {}

// ── Spec helpers ────────────────────────────────────────────────────────────

#[test]
fn compile_select_rejects_conflicts_and_unknown_flags() {
    let flags = vec!["f0".to_string()];
    let conflicting: SelectPattern = [("f0".to_string(), 0), ("flags[0]".to_string(), 1)].into();
    assert!(compile_select(&flags, &[conflicting]).is_err());
    let unknown: SelectPattern = [("nope".to_string(), 0)].into();
    assert!(compile_select(&flags, &[unknown]).is_err());
}

// ── End-to-end ──────────────────────────────────────────────────────────────

/// Repetition-3 artifacts shared by the bundles below. Besides `R`, `M`, `CX`,
/// `X` and `Z`, the physical ISA has a non-destructive `MZ` and a classically
/// controlled `XIF`, which `measure_reset` uses to feed a readout into a `bit`
/// parameter.
const REPETITION3_ARTIFACTS: &str = r#"
---
repetition3.isa.yaml:
  name: repetition3
  blocks: {repetition3: 1}
  instructions:
    - {mnemonic: prepare_z, description: '', out: [repetition3], action: [stabilize: Z_0]}
    - {mnemonic: idle, description: '', in: [repetition3], out: [repetition3]}
    - {mnemonic: __quantum__qis__m__body, description: '', in: [repetition3], action: [observe: Z_0]}
    - {mnemonic: __quantum__qis__mresetz__body, description: '', in: [repetition3], out: [repetition3], action: [observe: Z_0, stabilize: Z_0]}
    - {mnemonic: measure_reset, description: '', in: [repetition3], out: [repetition3], action: [observe: Z_0, stabilize: Z_0]}
    - {mnemonic: __quantum__qis__x__body, description: '', in: [repetition3], out: [repetition3], action: [pauli: X_0]}
    - {mnemonic: __quantum__qis__z__body, description: '', in: [repetition3], out: [repetition3], action: [pauli: Z_0]}
    - {mnemonic: logical_x, description: '', in: [repetition3], out: [repetition3], action: [pauli: X_0]}
    - {mnemonic: discard, description: '', in: [repetition3]}
---
physical.isa.yaml:
  name: physical
  blocks: {qubit: 1}
  instructions:
    - {mnemonic: R, description: '', out: [qubit], action: [stabilize: Z_0]}
    - {mnemonic: M, description: '', in: [qubit], action: [observe: Z_0]}
    - {mnemonic: MZ, description: '', in: [qubit], out: [qubit], action: [observe: Z_0]}
    - {mnemonic: CX, description: '', in: [qubit, qubit], out: [qubit, qubit], action: [clifford: {X_0: X_0 X_1, Z_1: Z_0 Z_1}]}
    - {mnemonic: X, description: '', in: [qubit], out: [qubit], action: [pauli: X_0]}
    - {mnemonic: Z, description: '', in: [qubit], out: [qubit], action: [pauli: Z_0]}
    - {mnemonic: XIF, description: '', in: [qubit], out: [qubit], parameters: {c: bit}, action: [{pauli: X_0, if: [c]}]}
---
repetition3.code.yaml:
  name: repetition3
  stabilizers: [Z_0 Z_1, Z_1 Z_2]
  x: [X_0 X_1 X_2]
  z: [Z_0]
---
prepare_z.gadget.yaml:
  circuit: {source: [{R: [0]}, {R: [1]}, {R: [2]}]}
---
idle.gadget.yaml:
  circuit:
    source: [{R: [3]}, {R: [4]}, {CX: [0, 3]}, {CX: [1, 3]}, {CX: [1, 4]}, {CX: [2, 4]}, {M: [3]}, {M: [4]}]
  checks:
    - ["circuit.readouts[0]", "in[0].stabilizers[0]"]
    - ["circuit.readouts[1]", "in[0].stabilizers[1]"]
    - ["circuit.readouts[0]", "out[0].stabilizers[0]"]
    - ["circuit.readouts[1]", "out[0].stabilizers[1]"]
---
m.gadget.yaml:
  circuit: {source: [{M: [0]}, {M: [1]}, {M: [2]}]}
  checks:
    - ["circuit.readouts[0]", "circuit.readouts[1]", "in[0].stabilizers[0]"]
    - ["circuit.readouts[1]", "circuit.readouts[2]", "in[0].stabilizers[1]"]
  readouts: [["circuit.readouts[0]", "in[0].z[0]"]]
---
mresetz.gadget.yaml:
  circuit: {source: [{M: [0]}, {M: [1]}, {M: [2]}, {R: [0]}, {R: [1]}, {R: [2]}]}
  checks:
    - ["circuit.readouts[0:2]", "in[0].stabilizers[0]"]
    - ["circuit.readouts[1, 2]", "in[0].stabilizers[1]"]
  readouts: [["circuit.readouts[0]", "in[0].z[0]"]]
---
measure_reset.gadget.yaml:
  circuit:
    source:
      - MZ: [0]
      - MZ: [1]
      - MZ: [2]
      - XIF: [0, {c: "circuit.readouts[0]"}]
      - XIF: [1, {c: "circuit.readouts[1]"}]
      - XIF: [2, {c: "circuit.readouts[2]"}]
  checks:
    - ["circuit.readouts[0]", "circuit.readouts[1]", "in[0].stabilizers[0]"]
    - ["circuit.readouts[1]", "circuit.readouts[2]", "in[0].stabilizers[1]"]
  readouts: [["circuit.readouts[0]", "in[0].z[0]"]]
---
x.gadget.yaml:
  circuit: {source: [{X: [0]}, {X: [1]}, {X: [2]}]}
---
z.gadget.yaml:
  circuit: {source: [{Z: [0]}]}
"#;

/// The repetition3 layer. `logical_x` and `discard` have no gadget, so the
/// layer runs them as a logical Pauli and a release.
const REPETITION3_LAYER: &str = r"    - instruction_set: repetition3.isa.yaml
      codes: {repetition3: repetition3.code.yaml}
      gadgets:
        prepare_z: prepare_z.gadget.yaml
        idle: idle.gadget.yaml
        __quantum__qis__m__body: m.gadget.yaml
        __quantum__qis__mresetz__body: mresetz.gadget.yaml
        measure_reset: measure_reset.gadget.yaml
        __quantum__qis__x__body: x.gadget.yaml
        __quantum__qis__z__body: z.gadget.yaml
";

fn repetition3() -> Qodec {
    let bundle = format!(
        "qodec.yaml:\n  name: repetition3\n  layers:\n{REPETITION3_LAYER}    - instruction_set: physical.isa.yaml\n{REPETITION3_ARTIFACTS}"
    );
    Qodec::from_bundle_str(&bundle).expect("bundle should load")
}

/// A logical layer with a trivial one-qubit code, to put on top of
/// repetition3. `flip` and `phase` have no gadget.
const LOGICAL_LAYER: &str = r"    - instruction_set: logical.isa.yaml
      codes: {lq: trivial.code.yaml}
      gadgets:
        prepare: prepare.gadget.yaml
        measure: measure.gadget.yaml
";

const LOGICAL_ARTIFACTS: &str = r#"
---
logical.isa.yaml:
  name: logical
  blocks: {lq: 1}
  instructions:
    - {mnemonic: prepare, description: '', out: [lq], action: [stabilize: Z_0]}
    - {mnemonic: measure, description: '', in: [lq], action: [observe: Z_0]}
    - {mnemonic: flip, description: '', in: [lq], out: [lq], action: [pauli: X_0]}
    - {mnemonic: phase, description: '', in: [lq], out: [lq], action: [pauli: Z_0]}
---
trivial.code.yaml:
  name: trivial
  stabilizers: []
  x: [X_0]
  z: [Z_0]
---
prepare.gadget.yaml:
  circuit: {source: [{prepare_z: [0]}]}
---
measure.gadget.yaml:
  circuit: {source: [{__quantum__qis__m__body: [0]}]}
  readouts: [["circuit.readouts[0]", "in[0].z[0]"]]
"#;

/// A logical layer with a trivial one-qubit code on top of repetition3.
fn logical_over_repetition3() -> Qodec {
    let bundle = format!(
        "qodec.yaml:\n  name: logical\n  layers:\n{LOGICAL_LAYER}{REPETITION3_LAYER}    - instruction_set: physical.isa.yaml\n{LOGICAL_ARTIFACTS}{REPETITION3_ARTIFACTS}"
    );
    Qodec::from_bundle_str(&bundle).expect("bundle should load")
}

/// [`logical_over_repetition3`] without `measure_reset`, whose gadget feeds a
/// readout into a later call: every gadget left can be lowered ahead of time.
fn non_adaptive_logical_over_repetition3() -> Qodec {
    let instruction = "    - {mnemonic: measure_reset, description: '', in: [repetition3], out: [repetition3], action: [observe: Z_0, stabilize: Z_0]}\n";
    let gadget = "        measure_reset: measure_reset.gadget.yaml\n";
    assert!(REPETITION3_ARTIFACTS.contains(instruction) && REPETITION3_LAYER.contains(gadget));
    let bundle = format!(
        "qodec.yaml:\n  name: logical\n  layers:\n{LOGICAL_LAYER}{}    - instruction_set: physical.isa.yaml\n{LOGICAL_ARTIFACTS}{}",
        REPETITION3_LAYER.replace(gadget, ""),
        REPETITION3_ARTIFACTS.replace(instruction, ""),
    );
    Qodec::from_bundle_str(&bundle).expect("bundle should load")
}

/// A second trivial-code layer on top of [`logical_over_repetition3`], so that
/// two layers sit above the one that lowers to the physical ISA. `flip` has no
/// gadget; the logical layer applies it with its own `flip`, and it needs a
/// `z` Pauli there too, which `phase` provides.
fn outer_over_logical_over_repetition3() -> Qodec {
    let bundle = format!(
        r#"qodec.yaml:
  name: outer
  layers:
    - instruction_set: outer.isa.yaml
      codes: {{oq: trivial.code.yaml}}
      gadgets:
        prepare: outer_prepare.gadget.yaml
        measure: outer_measure.gadget.yaml
{LOGICAL_LAYER}{REPETITION3_LAYER}    - instruction_set: physical.isa.yaml
---
outer.isa.yaml:
  name: outer
  blocks: {{oq: 1}}
  instructions:
    - {{mnemonic: prepare, description: '', out: [oq], action: [stabilize: Z_0]}}
    - {{mnemonic: measure, description: '', in: [oq], action: [observe: Z_0]}}
    - {{mnemonic: flip, description: '', in: [oq], out: [oq], action: [pauli: X_0]}}
---
outer_prepare.gadget.yaml:
  circuit: {{source: [{{prepare: [0]}}]}}
---
outer_measure.gadget.yaml:
  circuit: {{source: [{{measure: [0]}}]}}
  readouts: [["circuit.readouts[0]", "in[0].z[0]"]]
{LOGICAL_ARTIFACTS}{REPETITION3_ARTIFACTS}"#
    );
    Qodec::from_bundle_str(&bundle).expect("bundle should load")
}

/// A classical simulator of computational-basis states, enough for the
/// repetition code's Z-basis circuits. It grows on demand, or models a fixed
/// device that fails ids it cannot hold. It logs every instruction it runs.
#[derive(Default)]
struct BitSim {
    mnemonics: Vec<String>,
    bits: Vec<bool>,
    fixed_size: Option<usize>,
    batches: usize,
    fail: bool,
    /// Qubits that suffer a bit-flip error right before their next measurement.
    flips: Vec<usize>,
    log: Vec<Call>,
}

impl BitSim {
    /// A simulator in its initial state, which grows on demand.
    fn new(isa: &InstructionSet) -> Self {
        Self {
            mnemonics: isa
                .instructions
                .iter()
                .map(|i| i.mnemonic.clone())
                .collect(),
            ..Self::default()
        }
    }

    /// A simulator with a fixed number of qubits.
    fn fixed(isa: &InstructionSet, qubits: usize) -> Self {
        Self {
            bits: vec![false; qubits],
            fixed_size: Some(qubits),
            ..Self::new(isa)
        }
    }

    /// Returns to the initial state, for reuse in another shot.
    fn reset(&mut self) {
        self.bits.fill(false);
    }

    /// Makes room for qubit `q`, or fails if the simulator has a fixed size.
    fn hold(&mut self, q: usize) -> Result<(), String> {
        if q < self.bits.len() {
            Ok(())
        } else if self.fixed_size.is_some() {
            Err(format!("qubit {q} is out of range"))
        } else {
            self.bits.resize(q + 1, false);
            Ok(())
        }
    }

    /// How many instructions named `mnemonic` it ran.
    fn count(&self, mnemonic: &str) -> usize {
        self.log
            .iter()
            .filter(|c| self.mnemonics[c.instruction_id] == mnemonic)
            .count()
    }
}

impl Executor for BitSim {
    type Input = Vec<Call>;
    type Output = Vec<BasicReadout>;
    type ReturnTy = Result<(), String>;

    fn execute(
        &mut self,
        instructions: Vec<Call>,
        results: &mut Vec<BasicReadout>,
    ) -> Result<(), String> {
        self.batches += 1;
        if self.fail {
            return Err("boom".to_string());
        }
        for ins in &instructions {
            self.log.push(ins.clone());
            for p in &ins.parameters {
                if let OwnedParam::Block(b) = p {
                    self.hold(usize::try_from(*b).expect("small id"))?;
                }
            }
            let q = |i: usize| match ins.parameters[i] {
                OwnedParam::Block(b) => usize::try_from(b).expect("small id"),
                ref other => panic!("expected a block, got {other:?}"),
            };
            match self.mnemonics[ins.instruction_id].as_str() {
                "R" => self.bits[q(0)] = false,
                "M" | "MZ" => {
                    if let Some(i) = self.flips.iter().position(|&f| f == q(0)) {
                        self.flips.swap_remove(i);
                        self.bits[q(0)] ^= true;
                    }
                    results.push(BasicReadout::new(
                        &[Some(self.bits[q(0)])],
                        &[],
                        Status::default(),
                    ));
                }
                "CX" => {
                    if self.bits[q(0)] {
                        self.bits[q(1)] ^= true;
                    }
                }
                "X" => self.bits[q(0)] ^= true,
                "Z" => {}
                "XIF" => {
                    if ins.parameters[1] == OwnedParam::Bool(true) {
                        self.bits[q(0)] ^= true;
                    }
                }
                other => return Err(format!("unsupported instruction {other}")),
            }
        }
        Ok(())
    }
}

/// The plan of the top layer of `qodec`.
fn top_layer_plan(qodec: &Qodec) -> Arc<LayerModel> {
    Arc::clone(&read(qodec).expect("qodec reads").layers[0])
}

/// `qodec`, read and assembled by `design`.
fn qodec_plan(qodec: &Qodec, design: &dyn Design) -> Result<QodecPlan, PlanError> {
    QodecPlan::new(&read(qodec)?, design)
}

/// `layer`, from the top ISA of `qodec` to its second ISA, over a fresh
/// simulator.
fn on_sim<L>(qodec: &Qodec, layer: L) -> Runtime<L, BitSim, String> {
    let layers = qodec.layers();
    let (top, lower) = (&layers[0].instruction_set, &layers[1].instruction_set);
    let isa = |isa| Arc::new(spec::isa(isa).expect("ISA reads"));
    Runtime::new(layer, BitSim::new(lower), &isa(top), &isa(lower))
}

/// The reference layer, assembled by hand from its pieces.
type FrameLayer = Composition<Passive<FrameDecoder>, GadgetEncoder>;

/// One shot of the top layer of `qodec`, directly over a fresh simulator.
fn single_layer(qodec: &Qodec) -> Runtime<FrameLayer, BitSim, String> {
    let plan = top_layer_plan(qodec);
    let blueprint = compose(
        FrameDecoderPlan::plan(&plan).expect("decoder plans"),
        GadgetEncoderPlan::<Never>::plan(&plan).expect("encoder plans"),
    );
    on_sim(qodec, blueprint.instantiate())
}

fn support(layer: &Runtime<FrameLayer, BitSim, String>, label: u64) -> Vec<u64> {
    layer
        .layer()
        .b
        .live_block(label)
        .expect("live")
        .support
        .clone()
}

fn op(isa: &Arc<InstructionSet>, mnemonic: &str, blocks: &[u64]) -> Call {
    Call {
        instruction_id: index_of(isa, mnemonic),
        parameters: blocks.iter().map(|&b| OwnedParam::Block(b)).collect(),
    }
}

fn index_of(isa: &InstructionSet, mnemonic: &str) -> usize {
    isa.instructions
        .iter()
        .position(|i| i.mnemonic == mnemonic)
        .unwrap_or_else(|| panic!("no instruction `{mnemonic}`"))
}

fn outcomes(batch: &[BasicReadout]) -> Vec<Option<bool>> {
    batch.iter().flat_map(|r| r.outcomes.clone()).collect()
}

fn one_block() -> Resources {
    Resources::blocks([("repetition3".to_string(), 1)])
}

const M: &str = "__quantum__qis__m__body";
const X: &str = "__quantum__qis__x__body";

#[test]
fn required_resources_include_scratch() {
    let qodec = repetition3();
    let plan = top_layer_plan(&qodec);
    // Three data qubits per block, plus the idle gadget's two ancillas.
    assert_eq!(
        plan.required_resources(&one_block()),
        Ok(Resources::qubits(5))
    );
    assert_eq!(
        plan.required_resources(&Resources::qubits(2)),
        Ok(Resources::qubits(8))
    );
}

#[test]
fn logical_measurements_follow_logical_gates() {
    let qodec = repetition3();
    let isa = Arc::clone(&qodec.layers()[0].instruction_set);
    let mut layer = single_layer(&qodec);

    let batch = layer
        .answer(vec![op(&isa, "prepare_z", &[0]), op(&isa, M, &[0])])
        .expect("runs");
    assert_eq!(outcomes(&batch), vec![Some(false)]);

    let batch = layer
        .answer(vec![
            op(&isa, "prepare_z", &[0]),
            op(&isa, X, &[0]),
            op(&isa, "idle", &[0]),
            op(&isa, "__quantum__qis__z__body", &[0]),
            op(&isa, "idle", &[0]),
            op(&isa, M, &[0]),
        ])
        .expect("runs");
    assert_eq!(outcomes(&batch), vec![Some(true)]);
    assert_eq!(batch[0].status, Status::default());
}

#[test]
fn logical_paulis_apply_the_code_operator() {
    let qodec = repetition3();
    let isa = Arc::clone(&qodec.layers()[0].instruction_set);
    let mut layer = single_layer(&qodec);
    // `logical_x` has no gadget, so this applies the code's logical X, X on all
    // three data qubits, as Pauli corrections.
    let batch = layer
        .answer(vec![
            op(&isa, "prepare_z", &[0]),
            op(&isa, "logical_x", &[0]),
            op(&isa, "idle", &[0]),
            op(&isa, M, &[0]),
        ])
        .expect("runs");
    assert_eq!(outcomes(&batch), vec![Some(true)]);
    assert_eq!(layer.executor().count("X"), 3);
}

#[test]
fn mresetz_reports_then_resets() {
    let qodec = repetition3();
    let isa = Arc::clone(&qodec.layers()[0].instruction_set);
    let mut layer = single_layer(&qodec);
    let batch = layer
        .answer(vec![
            op(&isa, "prepare_z", &[0]),
            op(&isa, X, &[0]),
            op(&isa, "__quantum__qis__mresetz__body", &[0]),
            op(&isa, M, &[0]),
        ])
        .expect("runs");
    assert_eq!(outcomes(&batch), vec![Some(true), Some(false)]);
}

#[test]
fn non_adaptive_batches_cost_one_lower_batch() {
    let qodec = repetition3();
    let isa = Arc::clone(&qodec.layers()[0].instruction_set);
    let mut layer = single_layer(&qodec);
    layer
        .answer(vec![
            op(&isa, "prepare_z", &[0]),
            op(&isa, "idle", &[0]),
            op(&isa, M, &[0]),
        ])
        .expect("runs");
    assert_eq!(layer.executor().batches, 1);
}

#[test]
fn bit_parameters_thread_earlier_readouts() {
    let qodec = repetition3();
    let isa = Arc::clone(&qodec.layers()[0].instruction_set);
    let mut layer = single_layer(&qodec);
    let batch = layer
        .answer(vec![
            op(&isa, "prepare_z", &[0]),
            op(&isa, X, &[0]),
            op(&isa, "measure_reset", &[0]),
            op(&isa, M, &[0]),
        ])
        .expect("runs");
    assert_eq!(outcomes(&batch), vec![Some(true), Some(false)]);
    // `measure_reset` waits for `circuit.readouts[0]`, which takes a second
    // lower batch. The encoder holds the calls after it meanwhile.
    assert_eq!(layer.executor().batches, 2);
}

#[test]
fn contradicting_syndromes_are_inconsistent() {
    let qodec = repetition3();
    let isa = Arc::clone(&qodec.layers()[0].instruction_set);
    let mut layer = single_layer(&qodec);
    layer
        .answer(vec![op(&isa, "prepare_z", &[0]), op(&isa, "idle", &[0])])
        .expect("runs");
    // A bit flip on the middle data qubit between two syndrome rounds.
    let data = usize::try_from(support(&layer, 0)[1]).expect("small id");
    layer.executor_mut().bits[data] ^= true;
    let batch = layer
        .answer(vec![op(&isa, "idle", &[0]), op(&isa, M, &[0])])
        .expect("runs");
    assert_eq!(outcomes(&batch), vec![None]);
    assert!(batch[0].status.inconsistent);
}

#[test]
fn lower_ids_are_allocated_on_demand_and_reused() {
    let qodec = repetition3();
    let isa = Arc::clone(&qodec.layers()[0].instruction_set);
    let mut layer = single_layer(&qodec);
    layer
        .answer(vec![
            op(&isa, "prepare_z", &[0]),
            op(&isa, "prepare_z", &[1]),
        ])
        .expect("runs");
    // Fresh ids, densely from 0.
    assert_eq!(support(&layer, 0), vec![0, 1, 2]);
    assert_eq!(support(&layer, 1), vec![3, 4, 5]);

    // Released ids are reused, lowest first, before any fresh one.
    let batch = layer
        .answer(vec![
            op(&isa, "discard", &[0]),
            op(&isa, "prepare_z", &[2]),
            op(&isa, X, &[2]),
            op(&isa, M, &[2]),
        ])
        .expect("runs after release");
    assert_eq!(outcomes(&batch), vec![Some(true)]);
    assert_eq!(layer.executor().bits.len(), 6);
}

#[test]
fn malformed_calls_are_rejected_without_losing_the_shot() {
    let qodec = repetition3();
    let isa = Arc::clone(&qodec.layers()[0].instruction_set);
    let mut layer = single_layer(&qodec);
    let err = layer
        .answer(vec![Call {
            instruction_id: 99,
            parameters: SmallVec::new(),
        }])
        .expect_err("unknown id");
    assert!(matches!(err, QodecRuntimeError::Rejected(_)));
    assert!(!layer.is_poisoned());
    let batch = layer
        .answer(vec![op(&isa, "prepare_z", &[0]), op(&isa, M, &[0])])
        .expect("the shot goes on");
    assert_eq!(outcomes(&batch), vec![Some(false)]);
}

#[test]
fn faults_lose_the_shot() {
    let qodec = repetition3();
    let isa = Arc::clone(&qodec.layers()[0].instruction_set);
    let mut layer = single_layer(&qodec);
    let err = layer
        .answer(vec![op(&isa, "idle", &[0])])
        .expect_err("block 0 is not live");
    let QodecRuntimeError::Fault(fault) = err else {
        panic!("expected a fault, got {err:?}");
    };
    assert_eq!(fault.kind, FaultKind::InvalidInstruction);
    assert!(layer.is_poisoned());
    let err = layer
        .answer(vec![op(&isa, "prepare_z", &[0])])
        .expect_err("poisoned");
    assert_eq!(err, QodecRuntimeError::Poisoned);
}

#[test]
fn type_checkers_reject_ill_typed_batches_whole_without_losing_the_shot() {
    let qodec = repetition3();
    let isa = Arc::clone(&qodec.layers()[0].instruction_set);
    let mut checked = compose(
        TypeChecker::new(&Arc::new(spec::isa(&isa).expect("ISA reads"))),
        single_layer(&qodec),
    );
    // `prepare_z 0` is fine, but block 1 is not live, so nothing runs.
    let err = checked
        .answer(vec![op(&isa, "prepare_z", &[0]), op(&isa, "idle", &[1])])
        .expect_err("block 1 is not live");
    let QodecRuntimeError::Rejected(fault) = err else {
        panic!("expected a rejection, got {err:?}");
    };
    assert_eq!(
        (fault.kind, fault.detail.as_str()),
        (FaultKind::InvalidInstruction, "block 1 is not live")
    );
    let runtime = &checked.b;
    assert!(!runtime.is_poisoned());
    assert_eq!(runtime.executor().batches, 0);
    assert!(runtime.layer().b.live_block(0).is_none());

    let batch = checked
        .answer(vec![op(&isa, "prepare_z", &[0]), op(&isa, M, &[0])])
        .expect("the shot goes on");
    assert_eq!(outcomes(&batch), vec![Some(false)]);
}

#[test]
fn lower_errors_lose_the_shot() {
    let qodec = repetition3();
    let isa = Arc::clone(&qodec.layers()[0].instruction_set);
    let mut layer = single_layer(&qodec);
    layer.executor_mut().fail = true;
    let err = layer
        .answer(vec![op(&isa, "prepare_z", &[0])])
        .expect_err("lower fails");
    assert_eq!(err, QodecRuntimeError::Bottom("boom".to_string()));
    assert!(layer.is_poisoned());
    layer.executor_mut().fail = false;
    let err = layer
        .answer(vec![op(&isa, "prepare_z", &[0])])
        .expect_err("poisoned");
    assert_eq!(err, QodecRuntimeError::Poisoned);

    // The shot is lost; the next one starts clean.
    let mut layer = single_layer(&qodec);
    let batch = layer
        .answer(vec![op(&isa, "prepare_z", &[0]), op(&isa, M, &[0])])
        .expect("runs");
    assert_eq!(outcomes(&batch), vec![Some(false)]);
}

#[test]
fn required_resources_reject_unknown_block_types() {
    let qodec = logical_over_repetition3();
    let model = read(&qodec).expect("qodec reads");
    let unknown = Resources::blocks([("nope".to_string(), 1)]);
    assert!(model.required_resources(unknown).is_err());
}

// ── Arguments ───────────────────────────────────────────────────────────────

#[test]
fn list_arguments_are_type_errors() {
    use qodec::{Argument, ParameterKind};
    // The spec's YAML would let `[1, 2]` supply an `integer` parameter, element
    // by element. The runtime rejects it (see `spec::matches`).
    assert!(!matches(
        ParameterKind::Integer,
        &Argument::QubitList(vec![1, 2])
    ));
    assert!(!matches(
        ParameterKind::Integer,
        &Argument::QubitList(Vec::new())
    ));
    let names = Argument::StringList(vec!["a".to_string()]);
    assert!(!matches(ParameterKind::String, &names));
    assert_eq!(encode_arg(&names), None);

    // A qodec whose gadget passes a list loads, but fails to read, even if no
    // program would invoke the gadget.
    let bundle = r"qodec.yaml:
  name: lists
  layers:
    - instruction_set: logical.isa.yaml
      codes: {lq: trivial.code.yaml}
      gadgets:
        prepare: prepare.gadget.yaml
        tagged: tagged.gadget.yaml
    - instruction_set: physical.isa.yaml
---
logical.isa.yaml:
  name: logical
  blocks: {lq: 1}
  instructions:
    - {mnemonic: prepare, description: '', out: [lq], action: [stabilize: Z_0]}
    - {mnemonic: tagged, description: '', in: [lq], out: [lq]}
---
physical.isa.yaml:
  name: physical
  blocks: {qubit: 1}
  instructions:
    - {mnemonic: R, description: '', out: [qubit], action: [stabilize: Z_0]}
    - {mnemonic: tag, description: '', in: [qubit], out: [qubit], parameters: {targets: integer}}
---
trivial.code.yaml:
  name: trivial
  stabilizers: []
  x: [X_0]
  z: [Z_0]
---
prepare.gadget.yaml:
  circuit: {source: [{R: [0]}]}
---
tagged.gadget.yaml:
  circuit: {source: [{tag: [0, targets: [1, 2]]}]}
";
    let qodec = Qodec::from_bundle_str(bundle).expect("bundle should load");
    assert_eq!(
        read(&qodec).err(),
        Some(PlanError(
            "layer 0: gadget `tagged`: call `tag`: argument `targets` of kind `integer` does not take this value"
                .to_string()
        ))
    );
}

// ── Failing early ───────────────────────────────────────────────────────────

/// A qodec of one layer, from a logical ISA with `logical_blocks` to a
/// physical ISA with `physical_blocks`. `logical` and `physical` are each
/// ISA's instructions; `gadgets` are the layer's, as (mnemonic, document). The
/// layer binds the trivial one-qubit code to block type `lq`.
fn one_layer(
    logical_blocks: &str,
    logical: &[&str],
    physical_blocks: &str,
    physical: &[&str],
    gadgets: &[(&str, &str)],
) -> Qodec {
    let mut bundle = String::from(
        "qodec.yaml:\n  name: one_layer\n  layers:\n    - instruction_set: logical.isa.yaml\n      codes: {lq: trivial.code.yaml}\n      gadgets:\n",
    );
    for (mnemonic, _) in gadgets {
        writeln!(bundle, "        {mnemonic}: {mnemonic}.gadget.yaml").expect("writes");
    }
    bundle += "    - instruction_set: physical.isa.yaml\n";
    for (name, blocks, instructions) in [
        ("logical", logical_blocks, logical),
        ("physical", physical_blocks, physical),
    ] {
        writeln!(
            bundle,
            "---\n{name}.isa.yaml:\n  name: {name}\n  blocks: {blocks}\n  instructions:"
        )
        .expect("writes");
        for instruction in instructions {
            writeln!(bundle, "    - {instruction}").expect("writes");
        }
    }
    bundle +=
        "---\ntrivial.code.yaml:\n  name: trivial\n  stabilizers: []\n  x: [X_0]\n  z: [Z_0]\n";
    for (mnemonic, document) in gadgets {
        write!(bundle, "---\n{mnemonic}.gadget.yaml:\n{document}").expect("writes");
    }
    Qodec::from_bundle_str(&bundle).expect("bundle should load")
}

const PREPARE: &str = "{mnemonic: prepare, description: '', out: [lq], action: [stabilize: Z_0]}";
const R: &str = "{mnemonic: R, description: '', out: [qubit], action: [stabilize: Z_0]}";
const PREPARE_GADGET: (&str, &str) = ("prepare", "  circuit: {source: [{R: [0]}]}\n");

#[test]
fn instructions_that_cannot_be_lowered_fail_to_plan() {
    // `hadamard` has no gadget, and is neither a logical Pauli nor a release.
    // No program needs to call it for the qodec to fail.
    let hadamard = "{mnemonic: hadamard, description: '', in: [lq], out: [lq], action: [clifford: {X_0: Z_0, Z_0: X_0}]}";
    let qodec = one_layer(
        "{lq: 1}",
        &[PREPARE, hadamard],
        "{qubit: 1}",
        &[R],
        &[PREPARE_GADGET],
    );
    assert_eq!(
        qodec_plan(&qodec, &FrameDecoding).err(),
        Some(PlanError(
            "layer 0: no gadget implements `hadamard`, and it is neither a Pauli-only instruction nor a release"
                .to_string()
        ))
    );
}

#[test]
fn actions_that_cannot_be_read_fail_to_read() {
    let read_error = |instruction: &str| {
        let qodec = one_layer(
            "{lq: 1}",
            &[PREPARE, instruction],
            "{qubit: 1}",
            &[R],
            &[PREPARE_GADGET],
        );
        read(&qodec).err().map(|e| e.0)
    };
    // The spec lets a rotation angle name only a `number` or `integer`.
    assert_eq!(
        read_error(
            "{mnemonic: tilt, description: '', in: [lq], out: [lq], parameters: {label: string}, action: [rotate: {pauli: Z_0, angle: label}]}"
        ),
        Some(
            "layer 0: `tilt`, action step 0: the angle names no `number` or `integer` parameter `label`"
                .to_string()
        )
    );
    // A Clifford tableau maps literal generators to literal images.
    assert_eq!(
        read_error(
            "{mnemonic: twist, description: '', in: [lq], out: [lq], parameters: {p: pauli}, action: [clifford: {X_0: p}]}"
        ),
        Some(
            "layer 0: `twist`, action step 0: a `clifford` step maps literal Paulis, not the parameter `p`"
                .to_string()
        )
    );
    // A condition reads `bit` parameters, and outcomes already measured.
    assert_eq!(
        read_error(
            "{mnemonic: maybe, description: '', in: [lq], out: [lq], parameters: {n: integer}, action: [{pauli: X_0, if: [n]}]}"
        ),
        Some("layer 0: `maybe`, action step 0: `n` names no `bit` parameter".to_string())
    );
    assert_eq!(
        read_error(
            "{mnemonic: early, description: '', in: [lq], out: [lq], action: [{pauli: X_0, if: ['outcomes[0]']}, observe: Z_0]}"
        ),
        Some(
            "layer 0: `early`, action step 0: `outcomes[0]` is read before it is measured"
                .to_string()
        )
    );
    // The number of outcomes is fixed.
    assert_eq!(
        read_error(
            "{mnemonic: peek, description: '', in: [lq], out: [lq], parameters: {b: bit}, action: [{observe: Z_0, if: [b]}]}"
        ),
        Some(
            "layer 0: `peek`, action step 0: an `observe` step can't be guarded: the number of outcomes must not vary"
                .to_string()
        )
    ); // Past the boundary, only an unconditional `stabilize` introduces a
    // temporary, and only then may other steps use it.
    assert_eq!(
        read_error(
            "{mnemonic: spill, description: '', in: [lq], out: [lq], action: [clifford: {X_0: X_0 X_1, Z_1: Z_0 Z_1}]}"
        ),
        Some(
            "layer 0: `spill`, action step 0: flat index 1 is past the boundary, and no earlier unconditional `stabilize` introduces it"
                .to_string()
        )
    );
    assert_eq!(
        read_error(
            "{mnemonic: hedge, description: '', in: [lq], out: [lq], parameters: {b: bit}, action: [{stabilize: Z_1, if: [b]}]}"
        ),
        Some(
            "layer 0: `hedge`, action step 0: flat index 1 is past the boundary, and no earlier unconditional `stabilize` introduces it"
                .to_string()
        )
    );
}

#[test]
fn conditions_are_read_with_their_predicates() {
    let qodec = one_layer(
        "{lq: 1}",
        &[
            PREPARE,
            "{mnemonic: fix, description: '', in: [lq], out: [lq], parameters: {b: bit}, action: [observe: Z_0, {pauli: X_0, unless: ['outcomes[0]', b]}]}",
        ],
        "{qubit: 1}",
        &[R],
        &[PREPARE_GADGET],
    );
    let model = read(&qodec).expect("reads");
    let fix = model
        .top
        .instructions
        .iter()
        .find(|i| i.mnemonic == "fix")
        .expect("fix");
    let condition = fix.action[1].condition.clone().expect("guarded");
    assert_eq!(
        condition.predicates,
        [Predicate::Outcome(0), Predicate::Param("b".to_string())]
    );
    assert!(condition.invert);
    // `unless`: it applies when the parity is 0.
    assert!(condition.holds(|_| true));
    assert!(!condition.holds(|p| matches!(p, Predicate::Param(_))));
    assert!(!fix.action[0].guarded());
}

#[test]
fn forwarded_parameters_must_fit_their_use() {
    let qodec = |kind: &str| {
        let rotate = format!(
            "{{mnemonic: rotate, description: '', in: [lq], out: [lq], parameters: {{theta: {kind}}}, action: [rotate: {{pauli: Z_0, angle: theta}}]}}"
        );
        one_layer(
            "{lq: 1}",
            &[PREPARE, &rotate],
            "{qubit: 1}",
            &[
                R,
                "{mnemonic: RZ, description: '', in: [qubit], out: [qubit], parameters: {steps: integer}, action: [rotate: {pauli: Z_0, angle: steps}]}",
            ],
            &[
                PREPARE_GADGET,
                (
                    "rotate",
                    "  circuit:\n    source: [RZ: [0, steps: theta]]\n  parameter_bindings: {theta: circuit.source.theta}\n",
                ),
            ],
        )
    };
    // Every `integer` is an `integer`, but not every `number` is.
    assert!(read(&qodec("integer")).is_ok());
    assert_eq!(
        read(&qodec("number")).err(),
        Some(PlanError(
            "layer 0: gadget `rotate`: call `RZ`: argument `steps` of kind `integer` does not take every value of the forwarded `number` parameter `theta`"
                .to_string()
        ))
    );
}

#[test]
fn encodings_of_a_block_type_must_agree() {
    // `prepare` leaves an `lq` on a `qubit`, but `measure` takes it from a
    // `spare`: the block that one outputs would never fit the other.
    let qodec = one_layer(
        "{lq: 1}",
        &[
            PREPARE,
            "{mnemonic: measure, description: '', in: [lq], action: [observe: Z_0]}",
        ],
        "{qubit: 1, spare: 1}",
        &[
            R,
            "{mnemonic: MS, description: '', in: [spare], action: [observe: Z_0]}",
        ],
        &[
            (
                "prepare",
                "  circuit: {source: [{R: [0]}], out: {\"0\": qubit}}\n  out: [{lq: [0]}]\n",
            ),
            (
                "measure",
                "  circuit: {source: [{MS: [0]}], in: {\"0\": spare}}\n  in: [{lq: [0]}]\n  readouts: [[\"circuit.readouts[0]\", \"in[0].z[0]\"]]\n",
            ),
        ],
    );
    assert_eq!(
        read(&qodec).err(),
        Some(PlanError(
            "layer 0: gadgets `measure` and `prepare` encode block type `lq` on different lower block types"
                .to_string()
        ))
    );
}

#[test]
fn logical_paulis_need_a_code() {
    // `flip` has no gadget, so it would apply the logical X of `bare`'s code,
    // but the layer binds none.
    let qodec = one_layer(
        "{lq: 1, bare: 1}",
        &[
            PREPARE,
            "{mnemonic: flip, description: '', in: [bare], out: [bare], action: [pauli: X_0]}",
        ],
        "{qubit: 1}",
        &[
            R,
            "{mnemonic: X, description: '', in: [qubit], out: [qubit], action: [pauli: X_0]}",
            "{mnemonic: Z, description: '', in: [qubit], out: [qubit], action: [pauli: Z_0]}",
        ],
        &[PREPARE_GADGET],
    );
    assert_eq!(
        qodec_plan(&qodec, &FrameDecoding).err(),
        Some(PlanError(
            "layer 0: `flip`: the layer binds no code to block type `bare`, so no logical operator applies it"
                .to_string()
        ))
    );
}

// ── Corrections ─────────────────────────────────────────────────────────────

/// A logical layer over a physical ISA with no Pauli instructions. With `flip`,
/// the logical layer has a Pauli-only instruction without a gadget.
fn logical_over_pauli_free_isa(flip: bool) -> Qodec {
    let flip = if flip {
        "    - {mnemonic: flip, description: '', in: [lq], out: [lq], action: [pauli: X_0]}\n"
    } else {
        ""
    };
    let bundle = format!(
        r#"qodec.yaml:
  name: pauli_free
  layers:
    - instruction_set: logical.isa.yaml
      codes: {{lq: trivial.code.yaml}}
      gadgets:
        prepare: prepare.gadget.yaml
        measure: measure.gadget.yaml
    - instruction_set: physical.isa.yaml
---
logical.isa.yaml:
  name: logical
  blocks: {{lq: 1}}
  instructions:
    - {{mnemonic: prepare, description: '', out: [lq], action: [stabilize: Z_0]}}
    - {{mnemonic: measure, description: '', in: [lq], action: [observe: Z_0]}}
{flip}---
physical.isa.yaml:
  name: physical
  blocks: {{qubit: 1}}
  instructions:
    - {{mnemonic: R, description: '', out: [qubit], action: [stabilize: Z_0]}}
    - {{mnemonic: M, description: '', in: [qubit], action: [observe: Z_0]}}
---
trivial.code.yaml:
  name: trivial
  stabilizers: []
  x: [X_0]
  z: [Z_0]
---
prepare.gadget.yaml:
  circuit: {{source: [{{R: [0]}}]}}
---
measure.gadget.yaml:
  circuit: {{source: [{{M: [0]}}]}}
  readouts: [["circuit.readouts[0]", "in[0].z[0]"]]
"#
    );
    Qodec::from_bundle_str(&bundle).expect("bundle should load")
}

/// The executor below a wrapped decoder that never corrects: passes its
/// calls on, and keeps a copy of the records that come back.
struct Tap<'a, C> {
    below: &'a mut dyn Executor<Input = Vec<Lower<C>>, Output = Vec<Record>, ReturnTy = Result<(), Fault>>,
    records: Vec<Record>,
}

impl<C> Executor for Tap<'_, C> {
    type Input = Vec<Lower>;
    type Output = Vec<Record>;
    type ReturnTy = Result<(), Fault>;

    fn execute(&mut self, batch: Vec<Lower>, output: &mut Vec<Record>) -> Result<(), Fault> {
        let batch = batch
            .into_iter()
            .map(|m| match m {
                Lower::Call(call) => Lower::Call(call),
                Lower::Fix(never) => match never {},
            })
            .collect();
        let start = output.len();
        self.below.execute(batch, output)?;
        self.records.extend(output[start..].iter().cloned());
        Ok(())
    }
}

/// A decoder that never pends nor corrects.
trait PlainDecoder:
    Adapter<
        Input = Vec<Call>,
        Output = Vec<Reply>,
        ReturnTy = Result<(), Fault>,
        BelowInput = Vec<Lower>,
        BelowOutput = Vec<Record>,
        BelowReturnTy = Result<(), Fault>,
    >
{
}

impl<D> PlainDecoder for D where
    D: Adapter<
            Input = Vec<Call>,
            Output = Vec<Reply>,
            ReturnTy = Result<(), Fault>,
            BelowInput = Vec<Lower>,
            BelowOutput = Vec<Record>,
            BelowReturnTy = Result<(), Fault>,
        >
{
}

/// A decoder that corrects: after every `prepare_z`, it flips each code qubit
/// of the new block with an `X` correction. The decoder it wraps doesn't know,
/// so a measurement then reads 1. It sends one call at a time, so that its
/// corrections reach a block before any later call uses it (see
/// [`Decoder`](crate::Decoder)).
struct FlipPrepared<D> {
    inner: D,
    layer: Arc<LayerModel>,
    prepare: usize,
}

impl<D: PlainDecoder> Adapter for FlipPrepared<D> {
    type Input = Vec<Call>;
    type Output = Vec<Reply>;
    type ReturnTy = Result<(), Fault>;
    type BelowInput = Vec<Lower<Correction>>;
    type BelowOutput = Vec<Record>;
    type BelowReturnTy = Result<(), Fault>;

    fn adapt(
        &mut self,
        calls: Vec<Call>,
        output: &mut Vec<Reply>,
        below: &mut dyn Executor<
            Input = Vec<Lower<Correction>>,
            Output = Vec<Record>,
            ReturnTy = Result<(), Fault>,
        >,
    ) -> Result<(), Fault> {
        // Corrections have no records.
        let mut none = Vec::new();
        for call in calls {
            let mut tap = Tap {
                below: &mut *below,
                records: Vec::new(),
            };
            self.inner.adapt(vec![call], output, &mut tap)?;
            for record in tap.records {
                let Some(inv) = record
                    .invocation
                    .filter(|_| record.instruction == self.prepare)
                else {
                    continue;
                };
                let n = self.layer.gadgets[inv.gadget.0].outputs[0].code.n;
                let x_all = Pauli::new(false, (0..n).map(|q| (q, PauliOp::X)).collect())
                    .expect("distinct qubits");
                below.execute(
                    vec![Lower::Fix(Correction {
                        blocks: vec![inv.output_refs[0].clone()],
                        step: Step::Pauli(x_all),
                    })],
                    &mut none,
                )?;
            }
        }
        Ok(())
    }
}

#[test]
fn decoders_correct_live_blocks_through_their_encoder() {
    let qodec = repetition3();
    let isa = Arc::clone(&qodec.layers()[0].instruction_set);
    let plan = top_layer_plan(&qodec);
    let decoder = FlipPrepared {
        inner: FrameDecoderPlan::plan(&plan)
            .expect("decoder plans")
            .instantiate(),
        layer: Arc::clone(&plan),
        prepare: index_of(&isa, "prepare_z"),
    };
    let encoder = GadgetEncoderPlan::<Correction>::plan(&plan)
        .expect("the lower ISA has `x` and `z`")
        .instantiate();
    let mut layer = on_sim(&qodec, compose(decoder, encoder));
    let batch = layer
        .answer(vec![op(&isa, "prepare_z", &[0]), op(&isa, M, &[0])])
        .expect("runs");
    assert_eq!(outcomes(&batch), vec![Some(true)]);
    assert_eq!(layer.executor().count("X"), 3);
}

#[test]
fn only_encoders_that_take_corrections_need_lower_paulis() {
    let qodec = logical_over_pauli_free_isa(false);
    assert!(qodec_plan(&qodec, &FrameDecoding).is_ok());
    let plan = top_layer_plan(&qodec);
    assert!(GadgetEncoderPlan::<Never>::plan(&plan).is_ok());
    assert_eq!(
        GadgetEncoderPlan::<Correction>::plan(&plan).err(),
        Some(PlanError(
            "the lower ISA has no `X` Pauli on qubit 0 of block type `qubit`".to_string()
        ))
    );
}

#[test]
fn logical_paulis_need_lower_paulis_whatever_the_decoder() {
    let qodec = logical_over_pauli_free_isa(true);
    let err = qodec_plan(&qodec, &FrameDecoding)
        .err()
        .expect("`flip` is applied through `x` below");
    assert_eq!(
        err,
        PlanError(
            "layer 0: the lower ISA has no `X` Pauli on qubit 0 of block type `qubit`".to_string()
        )
    );
}

#[test]
fn pauli_corrections_need_lower_paulis_on_every_logical_qubit() {
    // A `pair` holds two qubits, and only the first has a `Z`.
    let bundle = r"qodec.yaml:
  name: pairs
  layers:
    - instruction_set: pairs.isa.yaml
---
pairs.isa.yaml:
  name: pairs
  blocks: {pair: 2}
  instructions:
    - {mnemonic: X0, description: '', in: [pair], out: [pair], action: [pauli: X_0]}
    - {mnemonic: Z0, description: '', in: [pair], out: [pair], action: [pauli: Z_0]}
    - {mnemonic: X1, description: '', in: [pair], out: [pair], action: [pauli: X_1]}
";
    let qodec = Qodec::from_bundle_str(bundle).expect("bundle should load");
    let isa = spec::isa(&qodec.layers()[0].instruction_set).expect("ISA reads");
    assert_eq!(
        check_pauli_corrections(&Resolver::new(&isa), &isa),
        Err(PlanError(
            "the lower ISA has no `Z` Pauli on qubit 1 of block type `pair`".to_string()
        ))
    );
}

// ── Controllers ─────────────────────────────────────────────────────────────

/// A decoder that holds each result until `rounds` QEC rounds ran on the
/// blocks its call left live, and asks for them at the end of a batch.
/// Wrapped around any decoder that never pends, it shows the `Pending`
/// protocol.
struct Delayed<D> {
    inner: D,
    layer: Arc<LayerModel>,
    rounds: usize,
    held: VecDeque<Held>,
    /// The live block of each label.
    live: FxHashMap<u64, BlockRef>,
}

struct Held {
    readout: BasicReadout,
    labels: Vec<u64>,
    /// Records on `labels` since this result.
    seen: usize,
}

impl<D: PlainDecoder> Adapter for Delayed<D> {
    type Input = Vec<Call>;
    type Output = Vec<Reply<Rounds>>;
    type ReturnTy = Result<(), Fault>;
    type BelowInput = Vec<Lower>;
    type BelowOutput = Vec<Record>;
    type BelowReturnTy = Result<(), Fault>;

    fn adapt(
        &mut self,
        calls: Vec<Call>,
        output: &mut Vec<Reply<Rounds>>,
        below: &mut dyn Executor<Input = Vec<Lower>, Output = Vec<Record>, ReturnTy = Result<(), Fault>>,
    ) -> Result<(), Fault> {
        let mut tap = Tap {
            below,
            records: Vec::new(),
        };
        let mut replies = Vec::new();
        self.inner.adapt(calls, &mut replies, &mut tap)?;
        let mut replies = replies.into_iter();
        for record in &tap.records {
            let (operands, outputs) = record
                .invocation
                .as_ref()
                .map(|inv| (inv.operands.clone(), inv.output_refs.clone()))
                .unwrap_or_default();
            for held in &mut self.held {
                if held.labels.iter().any(|l| operands.contains(l)) {
                    held.seen += 1;
                }
            }
            for r in record.ended() {
                if self.live.get(&r.label) == Some(r) {
                    self.live.remove(&r.label);
                }
            }
            for r in &outputs {
                self.live.insert(r.label, r.clone());
            }
            if self.layer.upper.instructions[record.instruction].has_result() {
                let reply = replies
                    .next()
                    .ok_or_else(|| Fault::protocol("a missing result"))?;
                self.held.push_back(Held {
                    readout: reply.into_ready(),
                    labels: outputs.iter().map(|r| r.label).collect(),
                    seen: 0,
                });
            }
        }

        while let Some(front) = self.held.front() {
            let live: Vec<BlockRef> = front
                .labels
                .iter()
                .filter_map(|l| self.live.get(l).cloned())
                .collect();
            if front.seen < self.rounds && !live.is_empty() {
                output.push(Reply::Pending(Rounds { blocks: live }));
                break;
            }
            if let Some(held) = self.held.pop_front() {
                output.push(Reply::Ready(held.readout));
            }
        }
        Ok(())
    }
}

struct DelayedPlan {
    layer: Arc<LayerModel>,
    frame: FrameDecoderPlan,
    rounds: usize,
}

impl Blueprint for DelayedPlan {
    type Instance = Delayed<Passive<FrameDecoder>>;

    fn instantiate(&self) -> Self::Instance {
        Delayed {
            inner: self.frame.instantiate(),
            layer: Arc::clone(&self.layer),
            rounds: self.rounds,
            held: VecDeque::new(),
            live: FxHashMap::default(),
        }
    }
}

/// The repetition3 layer with a [`Delayed`] frame decoder and an `UntilReady`
/// controller that finds `idle` by its action.
fn delayed_layer(
    qodec: &Qodec,
    rounds: usize,
    max_rounds: usize,
) -> impl Blueprint<Instance: QodecLayer> {
    let plan = top_layer_plan(qodec);
    compose(
        UntilReadyPlan::plan(&plan, max_rounds).expect("`idle` is a QEC round"),
        compose(
            DelayedPlan {
                layer: Arc::clone(&plan),
                frame: FrameDecoderPlan::plan(&plan).expect("decoder plans"),
                rounds,
            },
            GadgetEncoderPlan::<Never>::plan(&plan).expect("encoder plans"),
        ),
    )
}

#[test]
fn controllers_add_rounds_until_the_decoder_is_ready() {
    let qodec = repetition3();
    let isa = Arc::clone(&qodec.layers()[0].instruction_set);
    let mut layer = on_sim(&qodec, delayed_layer(&qodec, 2, 5).instantiate());

    // `mresetz` leaves block 0 live, so its result waits for two rounds, which
    // nothing else in the batch runs: the controller adds two `idle`s.
    let batch = layer
        .answer(vec![
            op(&isa, "prepare_z", &[0]),
            op(&isa, X, &[0]),
            op(&isa, "__quantum__qis__mresetz__body", &[0]),
        ])
        .expect("runs");
    assert_eq!(outcomes(&batch), vec![Some(true)]);
    assert_eq!(layer.executor().count("CX"), 2 * 4);
    assert_eq!(layer.executor().batches, 3);

    // A destructive measurement leaves no block to wait on.
    let batch = layer.answer(vec![op(&isa, M, &[0])]).expect("runs");
    assert_eq!(outcomes(&batch), vec![Some(false)]);
    assert_eq!(layer.executor().count("CX"), 2 * 4);
}

#[test]
fn controllers_give_up_on_decoders_that_never_get_ready() {
    let qodec = repetition3();
    let isa = Arc::clone(&qodec.layers()[0].instruction_set);
    let mut layer = on_sim(&qodec, delayed_layer(&qodec, 3, 2).instantiate());
    let err = layer
        .answer(vec![
            op(&isa, "prepare_z", &[0]),
            op(&isa, "__quantum__qis__mresetz__body", &[0]),
        ])
        .expect_err("three rounds needed, two allowed");
    let QodecRuntimeError::Fault(fault) = err else {
        panic!("expected a fault, got {err:?}");
    };
    assert_eq!(fault.kind, FaultKind::Protocol);
}

#[test]
fn rounds_are_found_by_their_action() {
    // The logical layer has no identity instruction on `lq`.
    let qodec = logical_over_repetition3();
    let err = UntilReadyPlan::plan(&top_layer_plan(&qodec), 1).expect_err("no round");
    assert_eq!(
        err,
        PlanError("no instruction runs a QEC round on `lq`".to_string())
    );
}

// ── Custom per-layer decoders ───────────────────────────────────────────────

struct MajorityPlan {
    records: Arc<qodec_runtime::RecordLayout>,
    frame: FrameDecoderPlan,
}

impl MajorityPlan {
    fn new(layer: &LayerModel) -> Result<Self, PlanError> {
        Ok(Self {
            records: Arc::new(qodec_runtime::RecordLayout::plan(layer)),
            frame: FrameDecoderPlan::plan(layer)?,
        })
    }
}

struct MajorityDecoder {
    frame: FrameDecoder,
}

impl qodec_runtime::Decode for MajorityDecoder {
    fn decode(&mut self, record: &Record) -> BasicReadout {
        if let [Some(a), Some(b), Some(c)] = record.bits.as_slice() {
            let majority = usize::from(*a) + usize::from(*b) + usize::from(*c) >= 2;
            let corrected = Record {
                bits: vec![Some(majority); 3],
                ..record.clone()
            };
            return self.frame.decode(&corrected);
        }
        self.frame.decode(record)
    }
}

impl Blueprint for MajorityPlan {
    type Instance = Passive<MajorityDecoder>;

    fn instantiate(&self) -> Self::Instance {
        Passive::new(
            Arc::clone(&self.records),
            MajorityDecoder {
                frame: self.frame.decoder(),
            },
        )
    }
}

struct MajorityAtBottom {
    bottom: Arc<InstructionSet>,
    picked: RefCell<Vec<(String, &'static str)>>,
}

impl MajorityAtBottom {
    fn new(bottom: &Arc<InstructionSet>) -> Self {
        Self {
            bottom: Arc::clone(bottom),
            picked: RefCell::default(),
        }
    }
}

impl Design for MajorityAtBottom {
    fn layer(
        &self,
        index: usize,
        layer: &Arc<LayerModel>,
    ) -> Result<Box<dyn LayerBlueprint>, PlanError> {
        let bottom = layer.lower.name == self.bottom.name;
        self.picked.borrow_mut().push((
            layer.upper.name.clone(),
            if bottom { "majority" } else { "frame" },
        ));
        if bottom {
            Ok(Box::new(compose(
                MajorityPlan::new(layer)?,
                GadgetEncoderPlan::<Never>::plan(layer)?,
            )))
        } else {
            FrameDecoding.layer(index, layer)
        }
    }
}

#[test]
fn designs_mix_decoders_per_layer() {
    let qodec = outer_over_logical_over_repetition3();
    let isa = Arc::clone(&qodec.layers()[0].instruction_set);
    let bottom_isa = Arc::clone(&qodec.layers()[3].instruction_set);
    let design = MajorityAtBottom::new(&bottom_isa);
    let qodec_plan = qodec_plan(&qodec, &design).expect("qodec plans");
    assert_eq!(
        design.picked.take(),
        [
            ("outer".to_string(), "frame"),
            ("logical".to_string(), "frame"),
            ("repetition3".to_string(), "majority"),
        ]
    );

    for flip in [false, true] {
        let mut ops = vec![op(&isa, "prepare", &[0])];
        if flip {
            ops.push(op(&isa, "flip", &[0]));
        }
        ops.push(op(&isa, "measure", &[0]));
        let batch = shot(&qodec_plan, BitSim::new(&bottom_isa))
            .answer(ops)
            .expect("runs");
        assert_eq!(outcomes(&batch), vec![Some(flip)]);
        assert_eq!(batch[0].status, Status::default());
    }

    let program = [
        op(&isa, "prepare", &[0]),
        op(&isa, "flip", &[0]),
        op(&isa, "measure", &[0]),
    ];
    let noisy = |qubit| BitSim {
        flips: vec![qubit],
        ..BitSim::new(&bottom_isa)
    };
    for qubit in 0..3 {
        let batch = shot(&qodec_plan, noisy(qubit))
            .answer(program.to_vec())
            .expect("runs");
        assert_eq!(outcomes(&batch), vec![Some(true)], "flip on qubit {qubit}");
        assert_eq!(batch[0].status, Status::default());
    }
}

// ── Whole qodecs ────────────────────────────────────────────────────────────

#[test]
fn single_layer_qodecs_pass_through_to_the_bottom_backend() {
    let bundle = r"qodec.yaml:
  name: physical_only
  layers:
    - instruction_set: physical.isa.yaml
---
physical.isa.yaml:
  name: physical
  blocks: {qubit: 1}
  instructions:
    - {mnemonic: R, description: '', out: [qubit], action: [stabilize: Z_0]}
    - {mnemonic: M, description: '', in: [qubit], action: [observe: Z_0]}
    - {mnemonic: X, description: '', in: [qubit], out: [qubit], action: [pauli: X_0]}
";
    let qodec = Qodec::from_bundle_str(bundle).expect("bundle should load");
    let isa = Arc::clone(&qodec.layers()[0].instruction_set);
    let model = read(&qodec).expect("qodec reads");
    assert!(model.layers.is_empty());
    let top = Resources::qubits(2);
    assert_eq!(model.required_resources(top.clone()), Ok(vec![top]));
    let qodec_plan = QodecPlan::new(&model, &FrameDecoding).expect("qodec plans");

    // Instructions reach the backend unchanged, with the caller's block ids.
    let mut runtime = shot(&qodec_plan, BitSim::new(&isa));
    let batch = runtime
        .answer(vec![
            op(&isa, "R", &[0]),
            op(&isa, "R", &[1]),
            op(&isa, "X", &[1]),
            op(&isa, "M", &[0]),
            op(&isa, "M", &[1]),
        ])
        .expect("runs");
    assert_eq!(outcomes(&batch), vec![Some(false), Some(true)]);
}

#[test]
fn qodec_plans_instantiate_a_fresh_runtime_per_shot() {
    let qodec = logical_over_repetition3();
    let isa = Arc::clone(&qodec.layers()[0].instruction_set);
    let bottom_isa = Arc::clone(&qodec.layers()[2].instruction_set);
    let qodec_plan = qodec_plan(&qodec, &FrameDecoding).expect("qodec plans");

    // A simulator built for the shot, owned by the runtime. `flip` has no gadget:
    // the top layer applies the logical X as a correction, which the middle
    // layer runs through its X gadget.
    let mut runtime = shot(&qodec_plan, BitSim::new(&bottom_isa));
    let batch = runtime
        .answer(vec![
            op(&isa, "prepare", &[0]),
            op(&isa, "flip", &[0]),
            op(&isa, "measure", &[0]),
        ])
        .expect("runs");
    assert_eq!(outcomes(&batch), vec![Some(true)]);
    let err = runtime
        .answer(vec![op(&isa, "measure", &[0])])
        .expect_err("block 0 was consumed");
    let QodecRuntimeError::Fault(fault) = err else {
        panic!("expected a fault, got {err:?}");
    };
    assert_eq!(
        (fault.kind, fault.layer),
        (FaultKind::InvalidInstruction, Some(0))
    );
    drop(runtime);

    // One simulator lent to two shots and reset by its owner in between. Block
    // ids and decoder state start over in every shot.
    let mut sim = BitSim::new(&bottom_isa);
    for flip in [true, false] {
        let mut ops = vec![op(&isa, "prepare", &[0])];
        if flip {
            ops.push(op(&isa, "flip", &[0]));
        }
        ops.push(op(&isa, "measure", &[0]));
        let batch = shot(&qodec_plan, &mut sim).answer(ops).expect("runs");
        assert_eq!(outcomes(&batch), vec![Some(flip)]);
        sim.reset();
    }
    // Three layers, one bottom batch per shot.
    assert_eq!(sim.batches, 2);
}

#[test]
fn plans_are_shared_by_shots_on_many_threads() {
    let qodec = logical_over_repetition3();
    let isa = Arc::clone(&qodec.layers()[0].instruction_set);
    let bottom_isa = Arc::clone(&qodec.layers()[2].instruction_set);
    let qodec_plan = qodec_plan(&qodec, &FrameDecoding).expect("qodec plans");
    let (plan, isa, bottom_isa) = (&qodec_plan, &isa, &bottom_isa);

    // `flip` has no gadget, so every shot that flips applies it as a
    // correction, through the resolver cache that all shots share.
    std::thread::scope(|scope| {
        let shots: Vec<_> = (0..8)
            .map(|t| {
                let flip = t % 2 == 1;
                scope.spawn(move || {
                    let mut ops = vec![op(isa, "prepare", &[0])];
                    if flip {
                        ops.push(op(isa, "flip", &[0]));
                    }
                    ops.push(op(isa, "measure", &[0]));
                    let batch = shot(plan, BitSim::new(bottom_isa))
                        .answer(ops)
                        .expect("runs");
                    (flip, outcomes(&batch))
                })
            })
            .collect();
        for handle in shots {
            let (flip, outcomes) = handle.join().expect("the shot's thread does not panic");
            assert_eq!(outcomes, vec![Some(flip)]);
        }
    });
}

#[test]
fn programs_need_not_know_their_size() {
    let qodec = logical_over_repetition3();
    let isa = Arc::clone(&qodec.layers()[0].instruction_set);
    let bottom_isa = Arc::clone(&qodec.layers()[2].instruction_set);
    let qodec_plan = qodec_plan(&qodec, &FrameDecoding).expect("qodec plans");
    let program = [
        op(&isa, "prepare", &[0]),
        op(&isa, "prepare", &[1]),
        op(&isa, "flip", &[1]),
        op(&isa, "measure", &[0]),
        op(&isa, "measure", &[1]),
    ];

    // The same plan runs a two-block program on a backend that grows on demand.
    let mut sim = BitSim::new(&bottom_isa);
    let batch = shot(&qodec_plan, &mut sim)
        .answer(program.to_vec())
        .expect("runs");
    assert_eq!(outcomes(&batch), vec![Some(false), Some(true)]);

    // A program that knows its size can size the backend upfront: three data
    // qubits per logical block, plus the idle gadget's two ancillas. Dense ids
    // keep the actual use within it.
    let required = read(&qodec)
        .expect("qodec reads")
        .required_resources(Resources::blocks([("lq".to_string(), 2)]))
        .expect("known block types");
    assert_eq!(
        required,
        vec![
            Resources::blocks([("lq".to_string(), 2)]),
            Resources::qubits(2),
            Resources::qubits(8),
        ]
    );
    assert!(sim.bits.len() <= required[2].qubits);

    // A fixed backend too small for the program fails the shot itself.
    let mut runtime = shot(&qodec_plan, BitSim::fixed(&bottom_isa, 3));
    let err = runtime.answer(program.to_vec()).expect_err("too small");
    assert_eq!(
        err,
        QodecRuntimeError::Bottom("qubit 3 is out of range".to_string())
    );
}

fn pauli(text: &str) -> Pauli {
    Pauli::parse(text).expect("valid Pauli")
}

// ── Compilers ───────────────────────────────────────────────────────────────

#[test]
fn compilers_lower_like_runtimes_without_decoders() {
    let qodec = non_adaptive_logical_over_repetition3();
    let isa = Arc::clone(&qodec.layers()[0].instruction_set);
    let bottom_isa = Arc::clone(&qodec.layers()[2].instruction_set);
    let qodec_plan = qodec_plan(&qodec, &FrameDecoding).expect("qodec plans");
    let program = [
        op(&isa, "prepare", &[0]),
        op(&isa, "flip", &[0]),
        op(&isa, "measure", &[0]),
    ];
    let compiled = Compiler::for_model(&read(&qodec).expect("qodec reads"))
        .expect("encoders plan")
        .lower(program.iter().cloned())
        .expect("not adaptive");

    let mut sim = BitSim::new(&bottom_isa);
    shot(&qodec_plan, &mut sim)
        .answer(program.to_vec())
        .expect("runs");
    assert_eq!(compiled, sim.log);
}

#[test]
fn encoders_expecting_no_results_keep_nothing_for_them() {
    let qodec = repetition3();
    let isa = Arc::clone(&qodec.layers()[0].instruction_set);
    let mut encoder = GadgetEncoderPlan::<Never>::plan(&top_layer_plan(&qodec))
        .expect("encoder plans")
        .instantiate();
    encoder.expect_no_results();
    let mut lowered = 0;
    let mut collect = from_fn(
        |calls: Vec<Call>, _: &mut Vec<Reply>| -> Result<(), Fault> {
            lowered += calls.len();
            Ok(())
        },
    );
    let mut records = Vec::new();
    encoder
        .adapt(
            vec![
                Lower::Call(op(&isa, "prepare_z", &[0])),
                Lower::Call(op(&isa, M, &[0])),
            ],
            &mut records,
            &mut collect,
        )
        .expect("lowers");
    // The measurement's record comes back with its bits unknown.
    assert_eq!(records.len(), 2);
    assert_eq!(records[1].bits, vec![None; 3]);
    // Three `R`s and three `M`s.
    assert_eq!(lowered, 6);
}

#[test]
fn encoders_expecting_no_results_fail_adaptive_gadgets() {
    let qodec = repetition3();
    let isa = Arc::clone(&qodec.layers()[0].instruction_set);
    let mut encoder = GadgetEncoderPlan::<Never>::plan(&top_layer_plan(&qodec))
        .expect("encoder plans")
        .instantiate();
    encoder.expect_no_results();
    let mut collect = from_fn(|_: Vec<Call>, _: &mut Vec<Reply>| -> Result<(), Fault> { Ok(()) });
    let err = encoder
        .adapt(
            vec![
                Lower::Call(op(&isa, "prepare_z", &[0])),
                Lower::Call(op(&isa, "measure_reset", &[0])),
            ],
            &mut Vec::new(),
            &mut collect,
        )
        .expect_err("`measure_reset` feeds a readout forward");
    assert_eq!(err.kind, FaultKind::NoImplementation);
}

#[test]
fn compilers_reject_qodecs_with_adaptive_gadgets() {
    // `measure_reset` feeds a readout into a later call. The compiler is
    // rejected when it is planned, whether a program would call it or not.
    let err = CompilerPlan::new(&read(&repetition3()).expect("qodec reads"))
        .err()
        .expect("`measure_reset` is adaptive");
    assert_eq!(
        err,
        PlanError(
            "layer 0: gadget `measure_reset` feeds a readout into a later call, so it can't be lowered ahead of time"
                .to_string()
        )
    );
}

#[test]
fn frame_aliases_are_memoized() {
    // readouts[i] = [readouts[i-1], readouts[i-1]] takes 2^depth time to expand
    // without the memo.
    let depth = 64;
    let mut readouts = vec!["    - [\"circuit.readouts[0]\"]".to_string()];
    for i in 1..depth {
        readouts.push(format!(
            "    - [\"readouts[{}]\", \"readouts[{}]\"]",
            i - 1,
            i - 1
        ));
    }
    let readouts = readouts.join("\n");
    let observes = vec!["Z_0"; depth].join(", ");
    let last = depth - 1;
    let bundle = format!(
        r#"qodec.yaml:
  name: chain
  layers:
    - instruction_set: chain.isa.yaml
      codes: {{repetition3: repetition3.code.yaml}}
      gadgets: {{chain: chain.gadget.yaml}}
    - instruction_set: physical.isa.yaml
---
chain.isa.yaml:
  name: chain
  blocks: {{repetition3: 1}}
  instructions:
    - {{mnemonic: chain, description: '', in: [repetition3], out: [repetition3], action: [observe: [{observes}]]}}
---
chain.gadget.yaml:
  circuit: {{source: [{{MZ: [0]}}]}}
  readouts:
{readouts}
  frames:
    "out[0].x[0]": ["readouts[{last}]"]
{REPETITION3_ARTIFACTS}"#
    );
    let qodec = Qodec::from_bundle_str(&bundle).expect("bundle should load");
    let layer = top_layer_plan(&qodec);
    let gadget = &layer.gadgets[layer.gadget_of[0].expect("chain has a gadget").0];
    // An even number of copies of readouts[0] cancels.
    let key = (0, Basis::X, 0);
    assert_eq!(gadget.frames[&key], Parity::default());
}

// ── The action translator ───────────────────────────────────────────────────

/// A call of instruction `mnemonic` of `isa` on blocks `operands`, with
/// arguments `args`.
fn bottom_call(isa: &Isa, mnemonic: &str, operands: &[u64], args: &[OwnedParam]) -> Call {
    let instruction_id = isa
        .instructions
        .iter()
        .position(|i| i.mnemonic == mnemonic)
        .expect("the instruction exists");
    let mut parameters: SmallVec<[OwnedParam; 2]> =
        operands.iter().map(|&b| OwnedParam::Block(b)).collect();
    parameters.extend(args.iter().cloned());
    Call {
        instruction_id,
        parameters,
    }
}

/// An action executor that records what it is given, and measures `true`
/// every time.
fn recorder(
    log: &RefCell<Vec<ActionOp>>,
) -> impl Executor<Input = Vec<ActionOp>, Output = Vec<Option<bool>>, ReturnTy = Result<(), String>> + '_
{
    from_fn(
        move |ops: Vec<ActionOp>, outcomes: &mut Vec<Option<bool>>| {
            let n = ops
                .iter()
                .map(|op| match op {
                    ActionOp::Observe(paulis) => paulis.len(),
                    _ => 0,
                })
                .sum();
            log.borrow_mut().extend(ops);
            outcomes.extend(std::iter::repeat_n(Some(true), n));
            Ok(())
        },
    )
}

#[test]
fn the_action_translator_runs_bottom_calls_as_their_actions() {
    let model = read(&repetition3()).expect("reads");
    let isa = Arc::clone(&model.bottom);
    let log = RefCell::new(Vec::new());
    let mut shot = compose(ActionTranslator::new(&isa), recorder(&log));
    let c = |m: &str, ops: &[u64], args: &[OwnedParam]| bottom_call(&isa, m, ops, args);
    let results = shot
        .answer(vec![
            c("R", &[7], &[]),
            c("R", &[8], &[]),
            c("CX", &[7, 8], &[]),
            c("XIF", &[8], &[OwnedParam::Int(1)]),
            c("XIF", &[8], &[OwnedParam::Bool(false)]),
            c("M", &[7], &[]),
            c("MZ", &[8], &[]),
        ])
        .expect("runs");
    assert_eq!(
        results,
        [
            BasicReadout::new(&[Some(true)], &[], Status::default()),
            BasicReadout::new(&[Some(true)], &[], Status::default())
        ]
    );
    assert_eq!(
        *log.borrow(),
        [
            ActionOp::Allocate(0),
            ActionOp::Stabilize {
                paulis: vec![pauli("Z_0")],
                guard: None
            },
            ActionOp::Allocate(1),
            ActionOp::Stabilize {
                paulis: vec![pauli("Z_1")],
                guard: None
            },
            ActionOp::Clifford {
                images: vec![
                    (Generator::X(0), pauli("X_0 X_1")),
                    (Generator::Z(1), pauli("Z_0 Z_1")),
                ],
                guard: None
            },
            // `if: [c]` with `c = 1` always applies, and with `c = 0` never.
            ActionOp::Pauli {
                pauli: pauli("X_1"),
                guard: None,
                noiseless: false,
            },
            ActionOp::Observe(vec![pauli("Z_0")]),
            ActionOp::Release(0),
            ActionOp::Observe(vec![pauli("Z_1")]),
        ]
    );
    // A released qubit is reused; a block that ended is gone.
    log.borrow_mut().clear();
    shot.answer(vec![c("R", &[9], &[])]).expect("runs");
    assert_eq!(log.borrow()[0], ActionOp::Allocate(0));
    assert_eq!(shot.a.qubits_of(8), Some(&[1][..]));
    assert_eq!(shot.a.qubits_of(9), Some(&[0][..]));
    assert_eq!(shot.a.qubits_used(), 2);
    let err = shot.answer(vec![c("M", &[7], &[])]).expect_err("7 ended");
    assert!(err.contains("block 7 is not live"), "{err}");
}

#[test]
fn guards_on_outcomes_read_the_outcomes_of_their_call() {
    let measure_reset = "{mnemonic: MR, description: '', in: [qubit], out: [qubit], action: [observe: Z_0, {pauli: X_0, if: ['outcomes[0]']}]}";
    let qodec = one_layer(
        "{lq: 1}",
        &[PREPARE],
        "{qubit: 1}",
        &[R, measure_reset],
        &[PREPARE_GADGET],
    );
    let model = read(&qodec).expect("reads");
    let isa = Arc::clone(&model.bottom);
    let log = RefCell::new(Vec::new());
    let mut shot = compose(ActionTranslator::new(&isa), recorder(&log));
    let c = |m: &str| bottom_call(&isa, m, &[0], &[]);
    let results = shot.answer(vec![c("R"), c("MR"), c("MR")]).expect("runs");
    assert_eq!(results.len(), 2);
    let guards: Vec<Option<Guard>> = log
        .borrow()
        .iter()
        .filter_map(|op| match op {
            ActionOp::Pauli { guard, .. } => Some(guard.clone()),
            _ => None,
        })
        .collect();
    // Each call's `outcomes[0]` is its own outcome: the batch's first, then
    // its second.
    assert_eq!(
        guards,
        [
            Some(Guard {
                outcomes: vec![0],
                invert: false
            }),
            Some(Guard {
                outcomes: vec![1],
                invert: false
            })
        ]
    );
}

#[test]
fn inputs_and_outputs_share_their_flat_indices() {
    let grow = "{mnemonic: grow, description: '', in: [qubit], out: [pair], action: [clifford: {X_0: X_0 X_1, Z_1: Z_0 Z_1}]}";
    let shrink =
        "{mnemonic: shrink, description: '', in: [pair], out: [qubit], action: [observe: Z_1]}";
    let qodec = one_layer(
        "{lq: 1}",
        &[PREPARE],
        "{qubit: 1, pair: 2}",
        &[R, grow, shrink],
        // With two block types below, the circuit says which it gives.
        &[(
            "prepare",
            "  circuit: {source: [{R: [0]}], out: {\"0\": qubit}}\n",
        )],
    );
    let model = read(&qodec).expect("reads");
    let isa = Arc::clone(&model.bottom);
    let log = RefCell::new(Vec::new());
    let mut shot = compose(ActionTranslator::new(&isa), recorder(&log));
    let c = |m: &str| bottom_call(&isa, m, &[5], &[]);
    shot.answer(vec![c("R"), c("grow")]).expect("runs");
    // The pair keeps the qubit's state in its first qubit.
    assert_eq!(shot.a.qubits_of(5), Some(&[0, 1][..]));
    assert_eq!(log.borrow()[2], ActionOp::Allocate(1));
    shot.answer(vec![c("shrink")]).expect("runs");
    assert_eq!(shot.a.qubits_of(5), Some(&[0][..]));
    assert_eq!(log.borrow().last(), Some(&ActionOp::Release(1)));
}

#[test]
fn an_unconditional_stabilize_introduces_the_temporaries_it_names() {
    // Index 7 is a temporary; 1 to 6 are never named, so never allocated.
    let measure = "{mnemonic: MA, description: '', in: [qubit], out: [qubit], action: [stabilize: Z_7, clifford: {X_0: X_0 X_7, Z_7: Z_0 Z_7}, observe: Z_7]}";
    let qodec = one_layer(
        "{lq: 1}",
        &[PREPARE],
        "{qubit: 1}",
        &[R, measure],
        &[PREPARE_GADGET],
    );
    let model = read(&qodec).expect("reads");
    let isa = Arc::clone(&model.bottom);
    let log = RefCell::new(Vec::new());
    let mut shot = compose(ActionTranslator::new(&isa), recorder(&log));
    let c = |m: &str| bottom_call(&isa, m, &[0], &[]);
    shot.answer(vec![c("R")]).expect("runs");
    log.borrow_mut().clear();
    shot.answer(vec![c("MA")]).expect("runs");
    assert_eq!(
        *log.borrow(),
        [
            ActionOp::Allocate(1),
            ActionOp::Stabilize {
                paulis: vec![pauli("Z_1")],
                guard: None
            },
            ActionOp::Clifford {
                images: vec![
                    (Generator::X(0), pauli("X_0 X_1")),
                    (Generator::Z(1), pauli("Z_0 Z_1")),
                ],
                guard: None
            },
            ActionOp::Observe(vec![pauli("Z_1")]),
            // Traced out at the end of the call.
            ActionOp::Release(1),
        ]
    );
    assert_eq!(shot.a.qubits_of(0), Some(&[0][..]));
    assert_eq!(shot.a.qubits_used(), 2);
}
