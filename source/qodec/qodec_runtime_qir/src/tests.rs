// Copyright (c) Microsoft Corporation.
// Licensed under the MIT License.

use crate::{
    ArgKind, CallSite, FailureKind, FrameDecoding, RunError, Runner, ShotPolicy, SimulatorKind,
    TraceError, TraceEvent, trace, trace_gadget,
};
use qdk_simulators::{
    MeasurementResult::{One, Zero},
    OutputRecord,
    action_simulators::RecordedOp,
    bytecode::{
        AdaptiveProgram, Block, Function, Instruction, Op, PhiNodeEntry, SwitchCase,
        runtime::OPID_INSTRUCTION_CALL,
    },
    noise_config::{self, NoiseConfig},
};
use qodec_runtime::QodecModel;

/// The Python runtime tests' repetition-code fixture, whose top instructions
/// are named after QIR gates.
const REPETITION3: &str =
    include_str!("../../../qdk_package/tests/ec_tests/runtime/fixtures/repetition3.qodec.yaml");

/// The Python runtime tests' C4 fixture: blocks that encode two logical
/// qubits, a flagged preparation, and an ancilla its gadgets never reset.
const C4: &str = include_str!("../../../qdk_package/tests/ec_tests/runtime/fixtures/c4.qodec.yaml");

const X: &str = "__quantum__qis__x__body";
const M: &str = "__quantum__qis__m__body";
const MRESETZ: &str = "__quantum__qis__mresetz__body";

fn model(bundle: &str) -> QodecModel {
    register_stim_parser();
    let qodec = qodec::Qodec::from_bundle_str(bundle).expect("the bundle loads");
    qodec_runtime_reader::read(&qodec).expect("the qodec reads")
}

/// The fixture's gadgets are written in stim, whose parser the Python `qodec`
/// package provides. This one reads the little the fixture uses: lines of a
/// gadget name and its targets, one call per instruction's operand count.
fn register_stim_parser() {
    static REGISTERED: std::sync::Once = std::sync::Once::new();
    REGISTERED.call_once(|| {
        qodec::register(
            |source: &str, isa: &qodec::InstructionSet| {
                let mut calls = Vec::new();
                for line in source
                    .lines()
                    .map(str::trim)
                    .filter(|l| !l.is_empty() && !l.starts_with('#'))
                {
                    let mut words = line.split_whitespace();
                    let mnemonic = words.next().unwrap_or_default();
                    let arity = isa
                        .instructions
                        .iter()
                        .find(|i| i.mnemonic == mnemonic)
                        .map(|i| i.inputs.len().max(i.outputs.len()))
                        .ok_or_else(|| format!("no `{mnemonic}`"))?;
                    let targets: Vec<usize> = words
                        .map(|w| w.parse().map_err(|_| format!("bad target `{w}`")))
                        .collect::<Result<_, String>>()?;
                    for chunk in targets.chunks(arity) {
                        calls.push(qodec::InstructionCall {
                            mnemonic: mnemonic.to_string(),
                            operands: chunk.iter().map(|&t| qodec::Operand::Index(t)).collect(),
                            arguments: std::collections::BTreeMap::new(),
                            select: Vec::new(),
                        });
                    }
                }
                Ok(calls)
            },
            "stim",
        )
        .expect("registers");
    });
}

/// One instruction call of a straight-line program: the mnemonic, its qubit
/// operands, and the results that receive its outcomes.
type Step<'a> = (&'a str, &'a [u64], &'a [u64]);

/// Assembles a program that makes `steps` in order, then records `outputs`.
#[allow(clippy::cast_possible_truncation)]
fn assemble(qubits: u32, steps: &[Step], outputs: &[u64]) -> (AdaptiveProgram<u64>, Vec<CallSite>) {
    const OP_RET: u64 = 0x02;
    const OP_QUANTUM_GATE: u64 = 0x10;
    const OP_RECORD_OUTPUT: u64 = 0x14;
    const OP_MOV: u64 = 0x52;
    const FLAG_SRC0_IMM: u64 = 1 << 16;
    const FLAG_AUX1_IMM: u64 = 1 << 20;
    const FLAG_AUX2_IMM: u64 = 1 << 21;
    const FLAG_DST_IMM: u64 = 1 << 18;

    let ins = |opcode, dst, src0, aux0, aux1, aux2| Instruction {
        opcode,
        dst,
        src0,
        src1: 0,
        aux0,
        aux1,
        aux2,
        aux3: 0,
    };
    let mut instructions = Vec::new();
    let mut call_args = Vec::new();
    let mut quantum_ops = Vec::new();
    let mut sites = Vec::new();
    let mut registers = 0;
    for (site, (mnemonic, operands, results)) in steps.iter().enumerate() {
        let offset = call_args.len() as u64;
        for &value in operands.iter().chain(*results) {
            instructions.push(ins(OP_MOV | FLAG_SRC0_IMM, registers, value, 0, 0, 0));
            call_args.push(registers);
            registers += 1;
        }
        let count = (operands.len() + results.len()) as u64;
        quantum_ops.push(Op {
            op_id: OPID_INSTRUCTION_CALL,
            q1: site as u64,
            q2: 0,
            q3: 0,
            angle: 0,
        });
        instructions.push(ins(
            OP_QUANTUM_GATE | FLAG_AUX1_IMM | FLAG_AUX2_IMM,
            0,
            0,
            site as u64,
            count,
            offset,
        ));
        sites.push(CallSite {
            mnemonic: (*mnemonic).to_string(),
            arguments: std::iter::repeat_n(ArgKind::Qubit, operands.len())
                .chain(std::iter::repeat_n(ArgKind::Result, results.len()))
                .collect(),
            receives_flags: false,
        });
    }
    for &result in outputs {
        instructions.push(ins(OP_RECORD_OUTPUT | FLAG_SRC0_IMM, 0, result, 0, 0, 0));
    }
    instructions.push(ins(OP_RET | FLAG_DST_IMM, 0, 0, 0, 0, 0));
    let program = AdaptiveProgram {
        num_qubits: qubits,
        num_results: outputs.len() as u32,
        num_registers: registers.max(1) as u32,
        entry_block: 0,
        block_table: vec![Block {
            instr_offset: 0,
            instr_count: instructions.len() as u64,
        }],
        instructions,
        function_table: vec![Function::default()],
        phi_entries: vec![PhiNodeEntry::default()],
        switch_cases: vec![SwitchCase::default()],
        call_args: if call_args.is_empty() {
            vec![0]
        } else {
            call_args
        },
        constant_data: vec![0],
        quantum_ops,
    };
    (program, sites)
}

fn run(
    simulator: SimulatorKind,
    qubits: u32,
    steps: &[Step],
    outputs: &[u64],
) -> Result<Vec<Vec<OutputRecord>>, RunError> {
    let model = model(REPETITION3);
    let (program, sites) = assemble(qubits, steps, outputs);
    Runner::new(
        &model,
        &FrameDecoding,
        &program,
        sites,
        simulator,
        NoiseConfig::NOISELESS,
    )?
    .run(3, Some(7), ShotPolicy::Raise)
}

fn results(values: &[qdk_simulators::MeasurementResult]) -> Vec<OutputRecord> {
    values.iter().copied().map(OutputRecord::Result).collect()
}

#[test]
fn calls_run_top_instructions_on_both_simulators() {
    for simulator in [SimulatorKind::Stabilizer, SimulatorKind::FullState] {
        let shots = run(
            simulator,
            2,
            &[(X, &[0], &[]), (M, &[0], &[0]), (M, &[1], &[1])],
            &[0, 1],
        )
        .expect("runs");
        assert_eq!(shots, vec![results(&[One, Zero]); 3], "{simulator:?}");
    }
}

#[test]
fn a_consumed_qubit_is_restored_to_its_measured_value_before_its_next_use() {
    let shots = run(
        SimulatorKind::Stabilizer,
        1,
        &[
            (X, &[0], &[]),
            (M, &[0], &[0]),
            (X, &[0], &[]),
            (M, &[0], &[1]),
        ],
        &[0, 1],
    )
    .expect("runs");
    assert_eq!(shots, vec![results(&[One, Zero]); 3]);
}

#[test]
fn a_qubit_that_is_measured_and_kept_needs_no_restoration() {
    let shots = run(
        SimulatorKind::Stabilizer,
        1,
        &[(X, &[0], &[]), (MRESETZ, &[0], &[0]), (M, &[0], &[1])],
        &[0, 1],
    )
    .expect("runs");
    assert_eq!(shots, vec![results(&[One, Zero]); 3]);
}

#[test]
fn single_qubits_run_on_blocks_that_encode_two_logical_qubits() {
    // Each program qubit's block is prepared by the flagged `prepare_zz`,
    // whose ancilla no gadget resets.
    let model = model(C4);
    let (program, sites) = assemble(2, &[(MRESETZ, &[0], &[0]), (MRESETZ, &[1], &[1])], &[0, 1]);
    let shots = Runner::new(
        &model,
        &FrameDecoding,
        &program,
        sites,
        SimulatorKind::Stabilizer,
        NoiseConfig::NOISELESS,
    )
    .expect("prepares")
    .run(3, Some(7), ShotPolicy::Raise)
    .expect("runs");
    assert_eq!(shots, vec![results(&[Zero, Zero]); 3]);
}

#[test]
fn shot_failures_follow_the_shot_policy() {
    // C4's X only declares a frame, which its reset can't stabilize under, so
    // the frame decoder leaves every shot unresolved.
    let model = model(C4);
    let (program, sites) = assemble(1, &[(X, &[0], &[]), (MRESETZ, &[0], &[0])], &[0]);
    let runner = Runner::new(
        &model,
        &FrameDecoding,
        &program,
        sites,
        SimulatorKind::Stabilizer,
        NoiseConfig::NOISELESS,
    )
    .expect("prepares");
    assert_eq!(runner.run(3, Some(7), ShotPolicy::Discard), Ok(Vec::new()));
    for (policy, attempts) in [(ShotPolicy::Raise, 1), (ShotPolicy::Retry(2), 3)] {
        assert_eq!(
            runner.run(3, Some(7), policy),
            Err(RunError::Shot {
                shot: 0,
                attempts,
                kind: FailureKind::Unresolved,
                message: "a readout could not be decoded".to_string(),
            }),
            "{policy:?}"
        );
    }
}

#[test]
fn a_call_of_an_undeclared_instruction_is_an_error() {
    let error = run(SimulatorKind::Stabilizer, 1, &[("missing", &[0], &[])], &[])
        .expect_err("the instruction is undeclared");
    assert_eq!(
        error,
        RunError::Execution(
            "QIR call `missing` requires an instruction of that name in the qodec's top instruction set"
                .to_string()
        )
    );
}

#[test]
fn a_call_with_the_wrong_operands_stops_the_run_whatever_the_policy() {
    let model = model(REPETITION3);
    let (program, sites) = assemble(2, &[(X, &[0, 1], &[])], &[]);
    let runner = Runner::new(
        &model,
        &FrameDecoding,
        &program,
        sites,
        SimulatorKind::Stabilizer,
        NoiseConfig::NOISELESS,
    )
    .expect("prepares");
    for policy in [ShotPolicy::Discard, ShotPolicy::Retry(2)] {
        assert!(matches!(
            runner.run(2, Some(1), policy),
            Err(RunError::Execution(message)) if message.contains("expects 1 operands")
        ));
    }
}

#[test]
fn without_an_x_a_measured_one_is_restored_by_a_frame_update() {
    // The top ISA's X becomes a Z, so only `y` flips the qubit, and no
    // instruction of its own is an X.
    let bundle = REPETITION3.replacen("action: [pauli: X_0]", "action: [pauli: Z_0]", 1);
    let model = model(&bundle);
    let (program, sites) = assemble(
        1,
        &[
            ("__quantum__qis__y__body", &[0], &[]),
            (M, &[0], &[0]),
            (M, &[0], &[1]),
        ],
        &[0, 1],
    );
    let shots = Runner::new(
        &model,
        &FrameDecoding,
        &program,
        sites,
        SimulatorKind::Stabilizer,
        NoiseConfig::NOISELESS,
    )
    .expect("prepares")
    .run(2, Some(1), ShotPolicy::Raise)
    .expect("runs");
    assert_eq!(shots, vec![results(&[One, One]); 2]);
}

#[test]
fn a_trace_records_the_circuit_and_the_call_behind_each_result() {
    let model = model(REPETITION3);
    let (program, sites) = assemble(1, &[(X, &[0], &[]), (M, &[0], &[0])], &[0]);
    let trace = trace(&model, &program, sites, &NoiseConfig::NOISELESS).expect("traces");
    let calls: Vec<(&str, usize, usize, bool)> = trace
        .events
        .iter()
        .filter_map(|event| match event {
            TraceEvent::Call {
                mnemonic,
                start,
                width,
                clears_flags,
                ..
            } => Some((mnemonic.as_str(), *start, *width, *clears_flags)),
            TraceEvent::Discard(_) => None,
        })
        .collect();
    assert_eq!(
        calls,
        [("prepare_z", 0, 0, true), (X, 0, 0, true), (M, 0, 3, true)]
    );
    let measure = trace
        .events
        .iter()
        .position(|e| matches!(e, TraceEvent::Call { mnemonic, .. } if mnemonic == M))
        .expect("the measurement is traced");
    assert!(matches!(trace.events.last(), Some(TraceEvent::Discard(blocks)) if blocks.len() == 1));
    assert_eq!(trace.sources, [(measure, 0)]);
    assert_eq!(trace.output_sources, [Some(0)]);
    assert_eq!(trace.circuit.measurements, 3);
    let ops = &trace.circuit.ops;
    let kinds: Vec<&str> = ops
        .iter()
        .map(|op| match op {
            RecordedOp::Gate { name, .. } => name,
            RecordedOp::Measure { .. } => "M",
            RecordedOp::Reset(_) => "R",
        })
        .collect();
    // Each destructive `M` releases its qubit.
    assert_eq!(
        kinds,
        ["R", "R", "R", "x", "x", "x", "M", "R", "M", "R", "M", "R"]
    );
    assert_eq!(trace.circuit.noiseless, Vec::<usize>::new());
}

#[test]
fn a_trace_defers_the_reset_of_a_released_qubit_under_reset_noise() {
    let model = model(REPETITION3);
    let (program, sites) = assemble(1, &[(M, &[0], &[0])], &[0]);
    let mut noise = NoiseConfig::NOISELESS;
    noise
        .mresetz
        .pauli_strings
        .push(noise_config::encode_pauli("X"));
    noise.mresetz.probabilities.push(0.01);
    let trace = trace(&model, &program, sites, &noise).expect("traces");
    assert!(
        !trace
            .circuit
            .ops
            .iter()
            .skip_while(|op| !matches!(op, RecordedOp::Measure { .. }))
            .any(|op| matches!(op, RecordedOp::Reset(_))),
        "{:?}",
        trace.circuit.ops
    );
}

#[test]
fn a_trace_fails_when_the_circuit_depends_on_an_outcome() {
    let model = model(REPETITION3);
    let reused = assemble(1, &[(M, &[0], &[0]), (X, &[0], &[])], &[0]);
    let rotated = {
        let (program, mut sites) = assemble(1, &[(M, &[0], &[0])], &[0]);
        sites[0].mnemonic = "__quantum__qis__rz__body".to_string();
        sites[0].arguments = vec![ArgKind::Qubit, ArgKind::Double];
        (program, sites)
    };
    for (program, sites) in [reused, rotated] {
        let error = trace(&model, &program, sites, &NoiseConfig::NOISELESS)
            .expect_err("can't be one circuit");
        assert!(matches!(error, TraceError::Unrecordable(_)), "{error:?}");
    }
}

#[test]
fn a_gadget_trace_places_inputs_first_and_reports_its_ports() {
    let model = model(REPETITION3);
    let traced = trace_gadget(
        &model,
        "idle",
        &std::collections::BTreeMap::new(),
        &NoiseConfig::NOISELESS,
    )
    .expect("traces");
    assert_eq!(traced.inputs, [vec![0, 1, 2]]);
    assert_eq!(traced.outputs, [vec![0, 1, 2]]);
    assert_eq!(traced.circuit.measurements, 2);
    let gates = traced
        .circuit
        .ops
        .iter()
        .filter(|op| matches!(op, RecordedOp::Gate { name: "cx", .. }))
        .count();
    assert_eq!(gates, 4);
}

#[test]
fn a_trace_reports_execution_errors_as_invalid() {
    let model = model(REPETITION3);
    let (program, sites) = assemble(2, &[(X, &[0, 1], &[])], &[]);
    let error = trace(&model, &program, sites, &NoiseConfig::NOISELESS)
        .expect_err("wrong operand count is invalid, not unrecordable");
    assert!(
        matches!(error, TraceError::Invalid(RunError::Execution(ref m)) if m.contains("expects 1 operands")),
        "{error:?}"
    );
}

#[test]
fn halted_sinks_stop_loops_after_unsupported_operations() {
    const OP_JUMP: u64 = 0x04;
    const OP_PEEK_LOSS: u64 = 0x16;
    const OP_READOUT_NOISE: u64 = 0x17;
    const OP_WRITE_RESULT: u64 = 0x18;
    const FLAG_DST_IMM: u64 = 1 << 18;
    const FLAG_SRC0_IMM: u64 = 1 << 16;
    const FLAG_SRC1_IMM: u64 = 1 << 17;
    const FLAG_AUX0_IMM: u64 = 1 << 19;
    const FLAG_AUX1_IMM: u64 = 1 << 20;
    const FLAG_AUX2_IMM: u64 = 1 << 21;

    let loop_on = |op: Instruction<u64>| AdaptiveProgram {
        num_qubits: 1,
        num_results: 1,
        num_registers: 1,
        entry_block: 0,
        block_table: vec![Block {
            instr_offset: 0,
            instr_count: 2,
        }],
        instructions: vec![
            op,
            Instruction {
                opcode: OP_JUMP | FLAG_DST_IMM,
                dst: 0,
                src0: 0,
                src1: 0,
                aux0: 0,
                aux1: 0,
                aux2: 0,
                aux3: 0,
            },
        ],
        function_table: vec![Function::default()],
        phi_entries: vec![PhiNodeEntry::default()],
        switch_cases: vec![SwitchCase::default()],
        call_args: vec![0],
        constant_data: vec![0],
        quantum_ops: Vec::new(),
    };
    let model = model(REPETITION3);
    for (opcode, expected) in [
        (OP_PEEK_LOSS | FLAG_AUX0_IMM | FLAG_AUX1_IMM, "loss query"),
        (
            OP_READOUT_NOISE | FLAG_AUX0_IMM | FLAG_AUX1_IMM | FLAG_AUX2_IMM,
            "readout-noise",
        ),
    ] {
        let prog = loop_on(Instruction {
            opcode,
            dst: 0,
            src0: 0,
            src1: 0,
            aux0: 0,
            aux1: 0,
            aux2: 0,
            aux3: 0,
        });
        let err = Runner::new(
            &model,
            &FrameDecoding,
            &prog,
            Vec::new(),
            SimulatorKind::Stabilizer,
            NoiseConfig::NOISELESS,
        )
        .expect("prepares")
        .run(1, Some(1), ShotPolicy::Raise)
        .expect_err("unsupported op halts the loop");
        assert!(matches!(err, RunError::Execution(m) if m.contains(expected)));
    }

    let write = loop_on(Instruction {
        opcode: OP_WRITE_RESULT | FLAG_SRC0_IMM | FLAG_SRC1_IMM,
        dst: 0,
        src0: 0,
        src1: 0,
        aux0: 0,
        aux1: 0,
        aux2: 0,
        aux3: 0,
    });
    let err = trace(&model, &write, Vec::new(), &NoiseConfig::NOISELESS)
        .expect_err("write_result halts the trace loop");
    assert!(matches!(err, TraceError::Unrecordable(m) if m.contains("writes a result")));
}
