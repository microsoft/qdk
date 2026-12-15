// Copyright (c) Microsoft Corporation.
// Licensed under the MIT License.

//! Whole qodecs, read and planned, run down to `qdk_simulators`' action
//! simulators through the `ActionTranslator`.

use qdk_simulators::action_simulators::{FullStateActionSimulator, StabilizerActionSimulator};
use qodec_runtime::{
    ActionExecutor, ActionTranslator, BasicReadout, Call, Executor, FrameDecoding, Isa, OwnedParam,
    QodecPlan, QodecRuntimeError, compose, runtime,
};
use smallvec::SmallVec;
use std::path::PathBuf;

type Engine = Box<dyn ActionExecutor>;

/// Both action simulators, seeded with `seed`, for `qubits` qubits at most.
fn engines(qubits: usize, seed: u32) -> [(&'static str, Engine); 2] {
    [
        (
            "stabilizer",
            Box::new(StabilizerActionSimulator::new(seed.into())),
        ),
        (
            "full state",
            Box::new(FullStateActionSimulator::new(qubits, seed)),
        ),
    ]
}

fn fixture(path: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../qdk_package/tests/ec_tests/runtime/fixtures")
        .join(path)
}

/// The runtime fixtures' gadgets are written in stim. Register a minimal parser
/// for the space-separated `GATE target...` lines they use.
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

fn call(isa: &Isa, mnemonic: &str, operands: &[u64]) -> Call {
    let instruction_id = isa
        .instructions
        .iter()
        .position(|i| i.mnemonic == mnemonic)
        .unwrap_or_else(|| panic!("no `{mnemonic}`"));
    let parameters: SmallVec<[OwnedParam; 2]> =
        operands.iter().map(|&b| OwnedParam::Block(b)).collect();
    Call {
        instruction_id,
        parameters,
    }
}

/// Runs `program`, top-ISA calls by mnemonic and operands, on the qodec at
/// `path` with `engine` at the bottom.
fn run(
    path: &str,
    program: &[(&str, &[u64])],
    engine: Engine,
) -> Result<Vec<BasicReadout>, QodecRuntimeError<String>> {
    register_stim_parser();
    let qodec = qodec::Qodec::load(fixture(path)).expect("loads");
    let model = crate::read(&qodec).expect("reads");
    let plan = QodecPlan::new(&model, &FrameDecoding).expect("plans");
    let calls: Vec<Call> = program
        .iter()
        .map(|(m, ops)| call(plan.top(), m, ops))
        .collect();
    let bottom = compose(ActionTranslator::new(plan.bottom()), engine);
    let mut results = Vec::new();
    runtime(&plan, bottom)
        .execute(calls, &mut results)
        .map(|()| results)
}

fn outcomes(results: &[BasicReadout]) -> Vec<Option<bool>> {
    results.iter().flat_map(|r| r.outcomes.clone()).collect()
}

#[test]
fn a_steane_memory_keeps_its_state_on_both_simulators() {
    let program: &[(&str, &[u64])] = &[
        ("prepare_z", &[0]),
        ("idle", &[0]),
        ("idle", &[0]),
        ("measure_z", &[0]),
    ];
    for seed in 0..3 {
        for (name, engine) in engines(14, seed) {
            let results =
                run("steane/qodec.yaml", program, engine).unwrap_or_else(|e| panic!("{name}: {e}"));
            assert_eq!(outcomes(&results), [Some(false)], "{name}, seed {seed}");
            assert!(
                results.iter().all(|r| r.status == Default::default()),
                "{name}: {results:?}"
            );
        }
    }
}

#[test]
fn steane_gates_act_on_the_logical_qubit() {
    let h: &[(&str, &[u64])] = &[("prepare_z", &[0]), ("h", &[0]), ("measure_x", &[0])];
    for (name, engine) in engines(14, 1) {
        let results = run("steane/qodec.yaml", h, engine).unwrap_or_else(|e| panic!("{name}: {e}"));
        assert_eq!(outcomes(&results), [Some(false)], "{name}");
    }
    // Two blocks need more qubits than a state vector should hold here.
    let bell: &[(&str, &[u64])] = &[
        ("prepare_x", &[0]),
        ("prepare_z", &[1]),
        ("cnot", &[0, 1]),
        ("measure_z", &[0]),
        ("measure_z", &[1]),
    ];
    let mut seen = [false; 2];
    for seed in 0..10 {
        let results = run(
            "steane/qodec.yaml",
            bell,
            Box::new(StabilizerActionSimulator::new(seed)),
        )
        .expect("runs");
        let o = outcomes(&results);
        assert_eq!(o[0], o[1]);
        seen[usize::from(o[0] == Some(true))] = true;
    }
    assert_eq!(seen, [true, true]);
}

#[test]
fn every_fixture_memory_keeps_its_state_on_a_stabilizer_simulator() {
    let single: &[(&str, &[u64])] = &[
        ("prepare_z", &[0]),
        ("idle", &[0]),
        ("idle", &[0]),
        ("measure_z", &[0]),
    ];
    let repeat: &[(&str, &[u64])] = &[
        ("prepare_z", &[0]),
        ("idle", &[0]),
        ("__quantum__qis__m__body", &[0]),
    ];
    let concatenated: &[(&str, &[u64])] = &[
        ("prepare_z_all", &[0]),
        ("idle", &[0]),
        ("measure_z_all", &[0]),
    ];
    for (path, program) in [
        ("repetition3.qodec.yaml", repeat),
        ("steane/qodec.yaml", single),
        ("c4c6/qodec.yaml", concatenated),
    ] {
        for seed in 0..3 {
            let results = run(
                path,
                program,
                Box::new(StabilizerActionSimulator::new(seed)),
            )
            .unwrap_or_else(|e| panic!("{path}: {e}"));
            let o = outcomes(&results);
            assert!(
                !o.is_empty() && o.iter().all(|b| *b == Some(false)),
                "{path}, seed {seed}: {o:?}"
            );
            assert!(
                results.iter().all(|r| r.status == Default::default()),
                "{path}: {results:?}"
            );
        }
    }
}
