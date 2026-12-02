// Copyright (c) Microsoft Corporation.
// Licensed under the MIT License.

//! Spike (not for review): a GPU resumer of the QIR machine
//! (`gpu_resumer.rs`), checked and measured. One mode per run, given as one
//! comma-separated word:
//!
//! - `adapters`: every adapter wgpu sees, and the one both simulators use
//!   (`QDK_GPU_BACKEND` restricts it to one backend);
//! - `conformance`: the `qir::conformance` kit on the resumer;
//! - `corpus[,shots]`: the noiseless cases of the `run_shot` compatibility
//!   corpus, against what their Python tests expect and against the CPU
//!   simulator resumer's distribution;
//! - `tests,<programs.json>`: the adaptive GPU tests' programs, against
//!   what the tests expect and the CPU's distribution;
//! - `bench,<programs.json>,<qubits>:<shots>:<strategy>,...`: the bench
//!   program, a warm-up then the best of 3, with the time's breakdown;
//! - `compare,<programs.json>,<qubits|name>:<shots>[:<p>[:gates]],...`: the
//!   current GPU simulator and the resumer on the same program and noise,
//!   timed alike in this process, interleaved;
//! - `profile,<qubits>:<shots>,...`: the GPU time of each kind of pass;
//! - `state,<qubits>:<shots>:<gates>,...`: the state after a random batch
//!   of every gate kind, for each strategy, against an f64 reference.
//!
//! GL processes hang at exit here: every mode ends with libc's `_exit`.

// Spike code: the crate's pedantic lints are relaxed for the harness.
#![allow(
    clippy::bool_to_int_with_if,
    clippy::cast_possible_truncation,
    clippy::items_after_statements,
    clippy::many_single_char_names,
    clippy::similar_names,
    clippy::too_many_lines
)]

#[path = "../../tests/run_shot_compatibility/bytecode_json.rs"]
mod bytecode_json;
mod gpu_resumer;
#[path = "../qir_resumers/simulator_resumer.rs"]
mod simulator_resumer;

use std::collections::BTreeMap;
use std::io::Write;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::rc::Rc;
use std::sync::Arc;
use std::time::Instant;

use num_complex::Complex64;
use qdk_simulators::bytecode::{
    AdaptiveProgram, Block, Function, Instruction, Op as BytecodeOp, PhiNodeEntry, SwitchCase,
};
use qdk_simulators::cpu_full_state_simulator::FullStateSimulator;
use qdk_simulators::gpu_context::GpuContext;
use qdk_simulators::gpu_resources::{self, GpuResources};
use qdk_simulators::noise_config::{CumulativeNoiseConfig, LossPolicy, NoiseConfig, NoiseTable};
use qdk_simulators::qir::{
    OperatorMatrix, QirCall, QirGate, QirMachine, QirOutcome, QirProgram, QirResumer, QirShotId,
    QirStop, conformance, expect_ready,
};
use qdk_simulators::{MeasurementResult, OutputRecord, Simulator};
use serde::Deserialize;

use bytecode_json::Bytecode;
use gpu_resumer::{Gpu, QirGpuResumer, Strategy};
use simulator_resumer::QirSimulatorResumer;

fn main() {
    let arg = std::env::args().nth(1).unwrap_or_default();
    let words: Vec<&str> = arg.split(',').collect();
    if words[0] == "groups" {
        // CPU only: no GPU.
        let ok = groups_mode(&words[1..]);
        println!("{}", if ok { "PASS" } else { "FAIL" });
        std::io::stdout().flush().expect("stdout flushes");
        std::process::exit(i32::from(!ok));
    }
    if words[0] == "adapters" {
        // Lists adapters; runs nothing on them.
        let ok = adapters_mode();
        println!("{}", if ok { "PASS" } else { "FAIL" });
        std::io::stdout().flush().expect("stdout flushes");
        unsafe extern "C" {
            fn _exit(code: i32) -> !;
        }
        // SAFETY: output is flushed; nothing else needs to run.
        unsafe { _exit(i32::from(!ok)) }
    }
    if words[0] != "conformance" {
        // A panic would hang at exit (as below): end the process at once.
        std::panic::set_hook(Box::new(|info| {
            println!("PANIC: {info}");
            std::io::stdout().flush().expect("stdout flushes");
            unsafe extern "C" {
                fn _exit(code: i32) -> !;
            }
            // SAFETY: output is flushed; nothing else needs to run.
            unsafe { _exit(101) }
        }));
    }
    let started = Instant::now();
    let gpu = Gpu::new();
    println!(
        "adapter {}: pipelines created in {:.3} s, compiled in {:.3} s (gpu ready after {:.3} s)",
        gpu.adapter_name,
        gpu.create_seconds,
        gpu.compile_seconds,
        started.elapsed().as_secs_f64()
    );
    let ok = match words[0] {
        "conformance" => conformance_mode(&gpu),
        "corpus" => corpus_mode(
            &gpu,
            words.get(1).map_or(2000, |w| w.parse().expect("shots")),
            strategy_word(words.get(2)),
        ),
        "tests" => tests_mode(&gpu, words[1], strategy_word(words.get(2))),
        "noisy" => noisy_mode(&gpu, &words[1..]),
        "bench" => bench_mode(&gpu, &words[1..]),
        "compare" => compare_mode(&gpu, &words[1..]),
        "profile" => profile_mode(&gpu, &words[1..]),
        "state" => state_mode(&gpu, &words[1..]),
        other => {
            println!("no mode {other}");
            false
        }
    };
    println!("{}", if ok { "PASS" } else { "FAIL" });
    std::io::stdout().flush().expect("stdout flushes");
    // Even `process::exit` hangs here, in an exit handler of the GL
    // driver: end without running them.
    unsafe extern "C" {
        fn _exit(code: i32) -> !;
    }
    // SAFETY: output is flushed; nothing else needs to run.
    unsafe { _exit(if ok { 0 } else { 1 }) }
}

fn panic_text(payload: &(dyn std::any::Any + Send)) -> String {
    payload
        .downcast_ref::<String>()
        .cloned()
        .or_else(|| payload.downcast_ref::<&str>().map(|s| (*s).to_string()))
        .unwrap_or_default()
}

/// The strategy an optional mode word names (`cond`), `Strategy::ALL` by
/// default.
fn strategy_word(word: Option<&&str>) -> Strategy {
    word.map_or(Strategy::ALL, |w| Strategy::named(w).expect("a strategy"))
}

fn conformance_mode(gpu: &Rc<Gpu>) -> bool {
    let mut ok = true;
    let t = Instant::now();
    let checked = catch_unwind(AssertUnwindSafe(|| {
        conformance::check(|| QirGpuResumer::new(gpu.clone(), Strategy::ALL));
    }));
    println!(
        "conformance::check: {} ({:.2} s)",
        checked
            .as_ref()
            .map_or_else(|e| panic_text(e.as_ref()), |()| "passed".into()),
        t.elapsed().as_secs_f64()
    );
    ok &= checked.is_ok();
    let t = Instant::now();
    let checked = catch_unwind(AssertUnwindSafe(|| {
        conformance::check_with_failing_shots(|failing| {
            QirGpuResumer::new(gpu.clone(), Strategy::ALL).failing(failing)
        });
    }));
    println!(
        "conformance::check_with_failing_shots: {} ({:.2} s)",
        checked
            .as_ref()
            .map_or_else(|e| panic_text(e.as_ref()), |()| "passed".into()),
        t.elapsed().as_secs_f64()
    );
    ok &= checked.is_ok();
    for (name, strategy) in [
        ("perpass", Strategy::PER_GATE),
        ("single", Strategy::named("single").expect("a strategy")),
        ("cond", Strategy::named("cond").expect("a strategy")),
    ] {
        let checked = catch_unwind(AssertUnwindSafe(|| {
            conformance::check(|| QirGpuResumer::new(gpu.clone(), strategy));
        }));
        println!(
            "conformance::check ({name}): {}",
            checked
                .as_ref()
                .map_or_else(|e| panic_text(e.as_ref()), |()| "passed".into()),
        );
        ok &= checked.is_ok();
    }
    ok
}

/// The results of `records` as the Python tests write them.
fn results(records: &[OutputRecord]) -> String {
    records
        .iter()
        .filter_map(|record| match record {
            OutputRecord::Result(MeasurementResult::Zero) => Some('0'),
            OutputRecord::Result(MeasurementResult::One) => Some('1'),
            OutputRecord::Result(MeasurementResult::Loss) => Some('L'),
            _ => None,
        })
        .collect()
}

/// Shots of `machine`'s program on the CPU simulator resumer (f64), each
/// seeded from its id (seeds unlike the GPU's).
fn cpu_shots(machine: &QirMachine<'_>, shots: u32) -> Vec<Vec<OutputRecord>> {
    cpu_noisy_shots(machine, shots, &Arc::default())
}

/// `cpu_shots` under `noise`, in chunks of shots that fit in 2 GiB.
fn cpu_noisy_shots(
    machine: &QirMachine<'_>,
    shots: u32,
    noise: &Arc<CumulativeNoiseConfig>,
) -> Vec<Vec<OutputRecord>> {
    let full_state = |program: &QirProgram, shot: QirShotId| {
        FullStateSimulator::new(
            program.qubits() as usize,
            program.results() as usize,
            shot.0.wrapping_mul(2_654_435_761).wrapping_add(17),
            noise.clone(),
        )
    };
    let per_shot = 16u64 << machine.program().qubits();
    let chunk =
        u32::try_from(((2u64 << 30) / per_shot).clamp(1, u64::from(shots.max(1)))).expect("fits");
    let mut records = Vec::new();
    for first in (0..shots).step_by(chunk as usize) {
        let ids: Vec<QirShotId> = (first..(first + chunk).min(shots)).map(QirShotId).collect();
        records.extend(
            expect_ready(QirSimulatorResumer::new(full_state).run(machine, &ids))
                .expect("the CPU runs the program"),
        );
    }
    records
}

/// A corpus case's noise (`{"tables": {gate: {qubits, on_loss, entries}}}`).
fn case_noise(value: &serde_json::Value) -> NoiseConfig<f64, f64> {
    let mut config = NoiseConfig::<f64, f64>::NOISELESS;
    let tables = value["tables"].as_object().expect("noise tables");
    for (gate, table) in tables {
        let entries = table["entries"].as_array().expect("entries");
        let on_loss = match table["on_loss"].as_str().expect("a policy") {
            "Skip" => LossPolicy::Skip,
            "Propagate" => LossPolicy::Propagate,
            "Degrade" => LossPolicy::Degrade,
            "ResidualSDagger" => LossPolicy::ResidualSDagger,
            other => panic!("no loss policy {other}"),
        };
        let table = NoiseTable {
            qubits: u32::try_from(table["qubits"].as_u64().expect("qubits")).expect("fits"),
            pauli_strings: entries
                .iter()
                .map(|e| e["encoded"].as_u64().expect("encoded"))
                .collect(),
            probabilities: entries
                .iter()
                .map(|e| e["probability"].as_f64().expect("probability"))
                .collect(),
            on_loss,
        };
        match gate.as_str() {
            "s" => config.s = table,
            "z" => config.z = table,
            "t" => config.t = table,
            "mov" => config.mov = table,
            other => panic!("no noise of {other} here"),
        }
    }
    config
}

/// Each outcome's count, keyed by the records' values (a result's 0, 1 or L,
/// an int's value), so a simulator that reports values without their kind
/// (the current GPU simulator) compares with one that reports both.
fn counts(shots: &[Vec<OutputRecord>]) -> BTreeMap<String, usize> {
    let mut counts = BTreeMap::new();
    for records in shots {
        let key: Vec<String> = records
            .iter()
            .map(|record| match record {
                OutputRecord::Result(MeasurementResult::Zero) | OutputRecord::Bool(false) => {
                    "0".to_string()
                }
                OutputRecord::Result(MeasurementResult::One) | OutputRecord::Bool(true) => {
                    "1".to_string()
                }
                OutputRecord::Result(MeasurementResult::Loss) => "L".to_string(),
                OutputRecord::Int(v) => v.to_string(),
                other => format!("{other:?}"),
            })
            .collect();
        *counts.entry(key.join(",")).or_default() += 1;
    }
    counts
}

/// The total-variation distance of two samples' distributions, and the
/// largest z score of one outcome's frequency difference.
fn compare(a: &[Vec<OutputRecord>], b: &[Vec<OutputRecord>]) -> (f64, f64) {
    let (ca, cb) = (counts(a), counts(b));
    #[allow(clippy::cast_precision_loss)]
    let (na, nb) = (a.len() as f64, b.len() as f64);
    let mut tvd = 0.0;
    let mut z_max: f64 = 0.0;
    let keys: std::collections::BTreeSet<&String> = ca.keys().chain(cb.keys()).collect();
    for key in keys {
        #[allow(clippy::cast_precision_loss)]
        let (x, y) = (
            ca.get(key).copied().unwrap_or(0) as f64,
            cb.get(key).copied().unwrap_or(0) as f64,
        );
        let (pa, pb) = (x / na, y / nb);
        tvd += 0.5 * (pa - pb).abs();
        let pooled = (x + y) / (na + nb);
        let var = pooled * (1.0 - pooled) * (1.0 / na + 1.0 / nb);
        if var > 0.0 {
            z_max = z_max.max((pa - pb).abs() / var.sqrt());
        }
    }
    (tvd, z_max)
}

#[derive(Deserialize)]
struct Corpus {
    cases: Vec<Case>,
}

#[derive(Deserialize)]
struct Case {
    name: String,
    shots: u32,
    noise: Option<serde_json::Value>,
    expect: Expect,
    bytecode: Bytecode,
}

#[derive(Deserialize)]
struct Expect {
    every_shot: Option<String>,
    every_shot_records: Option<serde_json::Value>,
    distribution: Option<Distribution>,
    differential_only: Option<String>,
}

#[derive(Deserialize)]
struct Distribution {
    support: Vec<String>,
    greater_than: BTreeMap<String, usize>,
}

/// The corpus's records, as `OutputRecord`'s Debug text, for comparison.
fn corpus_records(value: &serde_json::Value) -> Vec<OutputRecord> {
    value
        .as_array()
        .expect("a list of records")
        .iter()
        .map(|record| {
            let (kind, v) = record
                .as_object()
                .and_then(|o| o.iter().next())
                .expect("a record is an object of one key");
            match kind.as_str() {
                "Result" => OutputRecord::Result(match v.as_str() {
                    Some("Zero") => MeasurementResult::Zero,
                    Some("One") => MeasurementResult::One,
                    _ => MeasurementResult::Loss,
                }),
                "Bool" => OutputRecord::Bool(v.as_bool().expect("a bool")),
                "Int" => OutputRecord::Int(v.as_i64().expect("an int")),
                _ => OutputRecord::Double(v.as_f64().expect("a double")),
            }
        })
        .collect()
}

impl Case {
    /// How the GPU's `shots` miss the case's expectation, with its
    /// distribution's counts scaled to the shots run.
    fn misses(&self, shots: &[Vec<OutputRecord>]) -> Vec<String> {
        let mut misses = Vec::new();
        let expect = &self.expect;
        if let Some(expected) = &expect.every_shot {
            for (shot, records) in shots.iter().enumerate() {
                if results(records) != *expected {
                    misses.push(format!("shot {shot}: {records:?}, not {expected}"));
                }
            }
        } else if let Some(expected) = &expect.every_shot_records {
            let expected = format!("{:?}", corpus_records(expected));
            for (shot, records) in shots.iter().enumerate() {
                if format!("{records:?}") != expected {
                    misses.push(format!("shot {shot}: {records:?}, not {expected}"));
                }
            }
        } else if let Some(distribution) = &expect.distribution {
            let mut counts = BTreeMap::<String, usize>::new();
            for (shot, records) in shots.iter().enumerate() {
                let results = results(records);
                if distribution.support.contains(&results) {
                    *counts.entry(results).or_default() += 1;
                } else {
                    misses.push(format!("shot {shot}: {records:?}, out of the support"));
                }
            }
            for (results, least) in &distribution.greater_than {
                let least = least * shots.len() / self.shots as usize;
                let count = counts.get(results).copied().unwrap_or_default();
                if count <= least {
                    misses.push(format!("{results} in {count} shots, not > {least}"));
                }
            }
        } else {
            assert!(expect.differential_only.is_some(), "an expectation");
            for (shot, records) in shots.iter().enumerate() {
                let results = results(records);
                if results.len() < 4 || results.contains('L') {
                    misses.push(format!("shot {shot}: {records:?}"));
                }
            }
        }
        misses
    }
}

fn corpus_mode(gpu: &Rc<Gpu>, at_least: u32, strategy: Strategy) -> bool {
    let corpus: Corpus = serde_json::from_str(include_str!(
        "../../tests/run_shot_compatibility/run_shot_cases.json"
    ))
    .expect("the corpus parses");
    let mut noiseless = QirGpuResumer::new(gpu.clone(), strategy);
    let (mut run, mut passed, mut skipped, mut failed) = (0, 0, Vec::new(), Vec::new());
    let mut tvd_max: (f64, String) = (0.0, String::new());
    let mut z_max: (f64, String) = (0.0, String::new());
    let t = Instant::now();
    for case in &corpus.cases {
        let program = QirProgram::new(case.bytecode.program()).expect("the case builds");
        let machine = QirMachine::new(&program);
        let shots = at_least.max(case.shots);
        run += 1;
        let config = case.noise.as_ref().map(case_noise);
        let mut noisy;
        let resumer = match &config {
            None => &mut noiseless,
            Some(config) => {
                noisy = QirGpuResumer::new(gpu.clone(), strategy).with_noise(config);
                &mut noisy
            }
        };
        let gpu_shots = match expect_ready(resumer.run(&machine, &QirShotId::first(shots))) {
            Ok(records) => records,
            Err(error) => {
                if error.to_string().contains("no qubit loss") {
                    // Unsupported, refused: not a silent wrong answer.
                    println!("{}: refused: {error}", case.name);
                    skipped.push(format!("{}: refused: {error}", case.name));
                } else {
                    failed.push(format!("{}: the GPU run fails: {error}", case.name));
                }
                continue;
            }
        };
        let misses = case.misses(&gpu_shots);
        let noise: Arc<CumulativeNoiseConfig> =
            Arc::new(config.clone().unwrap_or(NoiseConfig::NOISELESS).into());
        let cpu = cpu_noisy_shots(&machine, shots, &noise);
        let (tvd, z) = compare(&gpu_shots, &cpu);
        if tvd > tvd_max.0 {
            tvd_max = (tvd, case.name.clone());
        }
        if z > z_max.0 {
            z_max = (z, case.name.clone());
        }
        println!(
            "{}: {} qubits, {shots} shots, misses {}, tvd {tvd:.4}, z {z:.2}",
            case.name,
            program.qubits(),
            misses.len()
        );
        if !misses.is_empty() || z > 5.0 {
            failed.push(format!(
                "{}: misses {:?}, tvd {tvd:.4}, z {z:.2}",
                case.name,
                misses.iter().take(3).collect::<Vec<_>>()
            ));
        } else {
            passed += 1;
        }
    }
    println!(
        "corpus: {run} cases run, {passed} passed, {} failed, {} skipped ({:.1} s)",
        failed.len(),
        skipped.len(),
        t.elapsed().as_secs_f64()
    );
    println!(
        "largest tvd {:.4} ({}); largest z {:.2} ({})",
        tvd_max.0, tvd_max.1, z_max.0, z_max.1
    );
    for s in &skipped {
        println!("skipped: {s}");
    }
    for f in &failed {
        println!("FAILED: {f}");
    }
    println!("stats: {}", noiseless.stats);
    failed.is_empty()
}

#[derive(Deserialize)]
struct Programs {
    programs: Vec<Named>,
}

#[derive(Deserialize)]
struct Named {
    name: String,
    bytecode: Bytecode,
    /// The same program in the current GPU simulator's 32-bit encoding
    /// (`Bytecode.Bit32`: f32 angles), for the timed workloads only.
    #[serde(default)]
    bytecode32: Option<Bytecode>,
}

fn load_programs(paths: &str) -> Vec<(String, QirProgram)> {
    paths
        .split('+')
        .flat_map(|path| {
            let text = std::fs::read_to_string(path).expect("the programs file reads");
            let programs: Programs = serde_json::from_str(&text).expect("the programs parse");
            programs.programs
        })
        .map(|p| {
            let program = QirProgram::new(p.bytecode.program()).expect("the program builds");
            (p.name, program)
        })
        .collect()
}

fn count_results(shots: &[Vec<OutputRecord>]) -> BTreeMap<String, usize> {
    let mut counts = BTreeMap::new();
    for records in shots {
        *counts.entry(results(records)).or_default() += 1;
    }
    counts
}

#[allow(clippy::too_many_lines)]
fn tests_mode(gpu: &Rc<Gpu>, path: &str, strategy: Strategy) -> bool {
    let programs = load_programs(path);
    let mut ok = true;
    for (name, program) in &programs {
        let machine = QirMachine::new(program);
        let shots: u32 = match name.as_str() {
            "TeleportedTEcho" => 8,
            "TeleportedTDistribution" => 256,
            "TeleportedTNoiseReporting" => 64,
            "CONDITIONAL_LOOP_QIR" => 5000,
            n if n.starts_with("bench_") => {
                if program.qubits() <= 12 {
                    2000
                } else {
                    continue;
                }
            }
            _ => 10_000,
        };
        let mut resumer = QirGpuResumer::new(gpu.clone(), strategy);
        let t = Instant::now();
        let gpu_shots = match expect_ready(resumer.run(&machine, &QirShotId::first(shots))) {
            Ok(records) => records,
            Err(error) => {
                println!("{name}: FAILED: the GPU run fails: {error}");
                ok = false;
                continue;
            }
        };
        let gpu_seconds = t.elapsed().as_secs_f64();
        let counts = count_results(&gpu_shots);
        let get = |k: &str| counts.get(k).copied().unwrap_or(0);
        let all = |want: &dyn Fn(&str) -> bool| counts.keys().all(|k| want(k));
        let check: Result<(), String> = match name.as_str() {
            "TeleportedTEcho" => {
                if get(&"0".repeat(20)) == 8 {
                    Ok(())
                } else {
                    Err(format!("{counts:?}"))
                }
            }
            "TeleportedTDistribution" => {
                let target = [2, 6, 17];
                let expected = (std::f64::consts::PI / 8.0).sin().powi(2);
                let shape = all(&|k: &str| {
                    k.len() == 20
                        && k.chars()
                            .enumerate()
                            .all(|(i, b)| b == '0' || target.contains(&i))
                });
                let probabilities: Vec<f64> = target
                    .iter()
                    .map(|&bit| {
                        let ones: usize = counts
                            .iter()
                            .filter(|(k, _)| k.as_bytes()[bit] == b'1')
                            .map(|(_, c)| c)
                            .sum();
                        #[allow(clippy::cast_precision_loss)]
                        let p = ones as f64 / f64::from(shots);
                        p
                    })
                    .collect();
                if shape && probabilities.iter().all(|p| (p - expected).abs() < 0.07) {
                    Ok(())
                } else {
                    Err(format!(
                        "shape {shape}, P(1) {probabilities:?} vs {expected:.4}"
                    ))
                }
            }
            "TeleportedTNoiseReporting" => {
                // Noiseless: no loss, and the 20 data bits all 0 (the first
                // three are the teleports' random input results).
                if all(&|k: &str| k.len() == 23 && !k.contains('L') && k[3..] == "0".repeat(20)) {
                    Ok(())
                } else {
                    Err(format!("{counts:?}"))
                }
            }
            "MEASURE_AND_CORRECT_QIR" => {
                if get("0") > 4000 && get("1") > 4000 && get("0") + get("1") == 10_000 {
                    Ok(())
                } else {
                    Err(format!("{counts:?}"))
                }
            }
            "CONDITIONAL_LOOP_QIR" => {
                if get("1") == 5000 {
                    Ok(())
                } else {
                    Err(format!("{counts:?}"))
                }
            }
            "LOOP_WITH_PHI_QIR" => {
                if get("00000") > 4000
                    && get("11111") > 4000
                    && get("00000") + get("11111") == 10_000
                {
                    Ok(())
                } else {
                    Err(format!("{counts:?}"))
                }
            }
            "BOOLEAN_COMPUTATION_QIR" => {
                let (c0, c1) = (get("0"), get("1"));
                if 1500 < c1 && c1 < 3500 && 6500 < c0 && c0 < 8500 && c0 + c1 == 10_000 {
                    Ok(())
                } else {
                    Err(format!("{counts:?}"))
                }
            }
            "TELEPORT_CHAIN_QIR" => {
                if get("00") > 4000 && get("11") > 4000 && get("00") + get("11") == 10_000 {
                    Ok(())
                } else {
                    Err(format!("{counts:?}"))
                }
            }
            "DYNAMIC_ROTATION_ANGLE_QIR" => {
                let (c0, c1) = (get("0"), get("1"));
                if c1 > 1400 && c0 > 8400 && c0 + c1 == 10_000 {
                    Ok(())
                } else {
                    Err(format!("{counts:?}"))
                }
            }
            _ => Ok(()),
        };
        let cpu = cpu_shots(&machine, shots);
        let (tvd, z) = compare(&gpu_shots, &cpu);
        let distinct = counts.len();
        let line = format!(
            "{name}: {} qubits, {shots} shots in {gpu_seconds:.3} s, {distinct} distinct results, \
             tvd vs CPU {tvd:.4}, z {z:.2}",
            program.qubits()
        );
        match check {
            Ok(()) if z <= 5.0 => println!("{line}: ok"),
            Ok(()) => {
                println!("{line}: FAILED: z > 5 against the CPU");
                ok = false;
            }
            Err(why) => {
                println!("{line}: FAILED: {why}");
                ok = false;
            }
        }
        println!("  stats: {}", resumer.stats);
    }
    ok
}

/// `words`: the programs file, then configurations `qubits:shots:strategy`.
fn bench_mode(gpu: &Rc<Gpu>, words: &[&str]) -> bool {
    let programs = load_programs(words[0]);
    for config in &words[1..] {
        let parts: Vec<&str> = config.split(':').collect();
        // `<qubits>` names `bench_<qubits>`; another word names a program.
        let (n, name) = match parts[0].parse::<u32>() {
            Ok(n) => (n, format!("bench_{n}")),
            Err(_) => (0, parts[0].to_string()),
        };
        let shots: u32 = parts[1].parse().expect("shots");
        let strategy_name = parts.get(2).copied().unwrap_or("blocked");
        let p: f64 = parts.get(3).map_or(0.0, |p| p.parse().expect("a rate"));
        if strategy_name == "cpu" {
            // The CPU simulator resumer (f64, one thread) on the same
            // machine: one warm-up, then the best of 3.
            let program = &programs
                .iter()
                .find(|(p, _)| *p == name)
                .expect("the bench program")
                .1;
            let machine = QirMachine::new(program);
            let times: Vec<f64> = (0..4)
                .map(|_| {
                    let t = Instant::now();
                    let records = cpu_shots(&machine, shots);
                    assert_eq!(records.len(), shots as usize);
                    t.elapsed().as_secs_f64()
                })
                .collect();
            let best = times[1..].iter().copied().fold(f64::INFINITY, f64::min);
            println!(
                "BENCH n={n} shots={shots} strategy=cpu: first {:.4} s, best {best:.4} s, \
                 times {times:.4?}",
                times[0]
            );
            continue;
        }
        bench_one(gpu, &programs, &name, shots, strategy_name, p);
    }
    true
}

fn bench_one(
    gpu: &Rc<Gpu>,
    programs: &[(String, QirProgram)],
    name: &str,
    shots: u32,
    strategy_name: &str,
    p: f64,
) {
    let strategy = Strategy::named(strategy_name).expect("a strategy");
    let (_, program) = programs
        .iter()
        .find(|(p, _)| p == name)
        .expect("the bench program");
    let n = program.qubits();
    let machine = QirMachine::new(program);
    let ids = QirShotId::first(shots);
    let mut resumer = QirGpuResumer::new(gpu.clone(), strategy).with_noise(&depolarizing(p));
    let mut best = f64::INFINITY;
    let mut best_stats = None;
    let mut first = 0.0;
    let mut all = Vec::new();
    for run in 0..4 {
        let before = resumer.stats.clone();
        let t = Instant::now();
        let records = expect_ready(resumer.run(&machine, &ids)).expect("the bench runs");
        let seconds = t.elapsed().as_secs_f64();
        assert_eq!(records.len(), shots as usize);
        let stats = resumer.stats.since(&before);
        println!("run {run}: {seconds:.4} s; {stats}");
        all.push(seconds);
        if run == 0 {
            first = seconds;
        } else if seconds < best {
            best = seconds;
            best_stats = Some(stats);
        }
    }
    let stats = best_stats.expect("three runs");
    #[allow(clippy::cast_precision_loss)]
    let per_round = stats.total().as_secs_f64() / stats.rounds as f64;
    #[allow(clippy::cast_precision_loss)]
    let per_pass = stats.total().as_secs_f64() / stats.passes as f64;
    println!(
        "BENCH n={n} shots={shots} strategy={strategy_name} p={p:e}: first {first:.4} s, best {best:.4} s, \
         {:.3} ms per round, {:.3} ms per pass; best: {stats}",
        per_round * 1e3,
        per_pass * 1e3,
    );
}

/// The timed runs of each simulator in `compare` mode, after its warm-up.
/// The adapter both simulators select (`GpuResources::try_get_adapter`):
/// its name, backend and device type, or why there is none.
fn selected_adapter() -> Result<String, String> {
    let adapter = futures::executor::block_on(GpuResources::try_get_adapter())?;
    let info = adapter.get_info();
    Ok(format!(
        "{} ({:?}, {:?})",
        info.name, info.backend, info.device_type
    ))
}

/// `adapters`: every adapter wgpu sees on every backend, with its backend,
/// device type and driver, then the one both simulators select under the
/// current `QDK_GPU_BACKEND` and `QDK_GPU_ALLOW_GL`. Fails when none is
/// selected.
fn adapters_mode() -> bool {
    let instance = wgpu::Instance::new(wgpu::InstanceDescriptor::new_without_display_handle());
    let adapters = futures::executor::block_on(instance.enumerate_adapters(wgpu::Backends::all()));
    for adapter in &adapters {
        let info = adapter.get_info();
        let note = if gpu_resources::is_unsupported_adapter(&info) {
            "  [refused: Adreno X1 on DX12]"
        } else {
            ""
        };
        println!(
            "ADAPTER {} | backend {:?} | device {:?} | driver {} {}{note}",
            info.name, info.backend, info.device_type, info.driver, info.driver_info
        );
    }
    if adapters.is_empty() {
        println!("ADAPTER none: wgpu sees no adapter");
    }
    match selected_adapter() {
        Ok(selected) => {
            println!("SELECTED (current simulator and resumer): {selected}");
            true
        }
        Err(why) => {
            println!("SELECTED none: {why}");
            false
        }
    }
}

const COMPARE_RUNS: usize = 5;

/// A timed run: its seconds and every shot's records, or why it failed.
type TimedRun<'a> = Box<dyn FnMut() -> Result<(f64, Vec<Vec<OutputRecord>>), String> + 'a>;

/// `compare,<programs>,<qubits|name>:<shots>[:<p>[:gates]],...`: for each
/// configuration, the current GPU simulator (`GpuContext`'s adaptive path,
/// on the program's 32-bit bytecode) and the resumer with strategies `all`
/// (which drops the final `ResetAll`) and `notail` (which runs it), all
/// under `depolarizing(p)`, or with `gates` under `depolarizing_gates(p)`
/// (no noise on measurements).
///
/// Every timer spans the same work: one call that runs every shot of the
/// loaded program and returns each shot's results, in this process (no
/// compilation, no Python). Each simulator runs once to warm up (the current
/// simulator's first run compiles its shader; the resumer compiles its
/// pipelines before any run), then `COMPARE_RUNS` times, interleaved, the
/// order rotating each round. Prints each one's best, median and worst, the
/// ratios of best to best and median to median, and how far the current
/// simulator's outcomes are from each resumer's (z above 5 fails). When a
/// shot of the current simulator fails, prints why and times the resumer
/// alone. Opens with each simulator's adapter and backend (`ADAPTER`).
#[allow(clippy::too_many_lines)]
fn compare_mode(gpu: &Rc<Gpu>, words: &[&str]) -> bool {
    match selected_adapter() {
        Ok(current) => println!("ADAPTER current: {current}"),
        Err(why) => println!("ADAPTER current: none ({why})"),
    }
    println!("ADAPTER resumer: {}", gpu.adapter_name);
    let programs = load_programs(words[0]);
    let programs32 = load_programs32(words[0]);
    let mut ok = true;
    for config in &words[1..] {
        let parts: Vec<&str> = config.split(':').collect();
        let name = match parts[0].parse::<u32>() {
            Ok(n) => format!("bench_{n}"),
            Err(_) => parts[0].to_string(),
        };
        let shots: u32 = parts[1].parse().expect("shots");
        let p: f64 = parts.get(2).map_or(0.0, |p| p.parse().expect("a rate"));
        let (noise, model) = match parts.get(3) {
            None => (depolarizing(p), "every gate, move and measurement"),
            Some(&"gates") => (depolarizing_gates(p), "every gate and move"),
            Some(other) => panic!("unknown noise model {other}"),
        };
        let label = format!("{name} shots={shots} p={p:e} on {model}");
        let (_, program) = programs
            .iter()
            .find(|(n, _)| *n == name)
            .expect("the program");
        let (_, bytecode32) = programs32
            .iter()
            .find(|(n, _)| *n == name)
            .expect("the program's 32-bit bytecode");
        let machine = QirMachine::new(program);
        let ids = QirShotId::first(shots);
        let shot_count = i32::try_from(shots).expect("the shots fit in an i32");

        // As `qdk_simulators::run_adaptive_shots_sync` sets it up: noise,
        // then the program.
        let mut current = GpuContext::adaptive();
        current.set_noise_config(noise_f32(&noise));
        current
            .set_adaptive_program(narrow(&bytecode32.program()))
            .expect("the current simulator takes the program");
        let run_current = move || {
            let t = Instant::now();
            let results = current.run_adaptive_shots_sync(shot_count, 7, 0)?;
            let seconds = t.elapsed().as_secs_f64();
            let failed: BTreeMap<u32, usize> = results
                .shot_result_codes
                .iter()
                .filter(|&&code| code != 0)
                .fold(BTreeMap::new(), |mut counts, &code| {
                    *counts.entry(code).or_default() += 1;
                    counts
                });
            // SPIKE: QDK_COMPARE_TOLERATE times a run whose shots fail
            // (the current simulator's normalisation check on dense states).
            if !failed.is_empty() {
                if std::env::var("QDK_COMPARE_TOLERATE").is_err() {
                    return Err(format!("failed shots by error code: {failed:?}"));
                }
                println!("TOLERATED current: failed shots by error code: {failed:?}");
            }
            let records = results
                .shot_output_records
                .iter()
                .map(|values| {
                    values
                        .iter()
                        // SPIKE: the current simulator's records carry no
                        // kind, only a value; `counts` keys both sides by
                        // value, so an int record (Oscar's `total`) compares.
                        .map(|&v| OutputRecord::Int(i64::from(v)))
                        .collect()
                })
                .collect();
            Ok((seconds, records))
        };
        // Prints its rounds per chunk (and groups and passes per round) on
        // its warm-up run.
        let resumer = |who: &'static str, strategy: &str| -> TimedRun<'_> {
            let mut resumer =
                QirGpuResumer::new(gpu.clone(), Strategy::named(strategy).expect("a strategy"))
                    .with_noise(&noise)
                    .with_seed(7);
            let (machine, ids, label) = (&machine, &ids, &label);
            let mut warm = false;
            Box::new(move || {
                let before = resumer.stats.clone();
                let t = Instant::now();
                let records = expect_ready(resumer.run(machine, ids)).expect("the resumer runs");
                let seconds = t.elapsed().as_secs_f64();
                let stats = resumer.stats.since(&before);
                if warm {
                    // SPIKE: where each timed run's time went (the machine's
                    // share against the GPU's).
                    println!("STATS {label}: {who}: {seconds:.4} s; {stats}");
                } else {
                    warm = true;
                    #[allow(clippy::cast_precision_loss)]
                    let per = |count: u64, by: u64| count as f64 / by.max(1) as f64;
                    println!(
                        "ROUNDS {label}: {who}: {:.1} rounds per chunk ({} chunks), \
                         {:.2} groups and {:.1} passes per round",
                        per(stats.rounds, stats.chunks),
                        stats.chunks,
                        per(stats.groups, stats.rounds),
                        per(stats.passes, stats.rounds),
                    );
                }
                Ok((seconds, records))
            })
        };
        let mut runs: Vec<(&str, TimedRun<'_>)> = vec![("current", Box::new(run_current))];
        // SPIKE: QDK_COMPARE_STRATEGIES (comma-separated strategy names)
        // picks the resumer's strategies; by default, the last spike's.
        let named: Vec<(&'static str, &'static str)> = match std::env::var("QDK_COMPARE_STRATEGIES")
        {
            Ok(list) => list
                .split(',')
                .map(|s| {
                    let s: &'static str = Box::leak(s.to_string().into_boxed_str());
                    (s, s)
                })
                .collect(),
            Err(_) => vec![
                ("resumer", "all"),
                ("resumer+reset", "notail"),
                ("resumer+cond", "cond"),
            ],
        };
        let default_set = std::env::var("QDK_COMPARE_STRATEGIES").is_err();
        for (who, strategy) in named {
            runs.push((who, resumer(who, strategy)));
        }

        let mut first = Vec::new();
        let mut outcomes = Vec::new();
        let mut kept = Vec::new();
        for (who, run) in runs.drain(..) {
            let mut run = run;
            match run() {
                Ok((seconds, records)) => {
                    assert_eq!(records.len(), shots as usize, "one result per shot");
                    first.push(seconds);
                    outcomes.push(records);
                    kept.push((who, run));
                }
                Err(why) => println!("FAILS {label}: {who}: {why}"),
            }
        }
        let mut runs = kept;
        let mut times = vec![Vec::new(); runs.len()];
        for round in 0..COMPARE_RUNS {
            for j in 0..runs.len() {
                let i = (j + round) % runs.len();
                let (seconds, records) = (runs[i].1)().expect("a run that warmed up runs again");
                assert_eq!(records.len(), shots as usize, "one result per shot");
                times[i].push(seconds);
            }
        }
        let summary: Vec<(f64, f64, f64)> = times
            .iter_mut()
            .map(|t| {
                t.sort_by(f64::total_cmp);
                (t[0], t[t.len() / 2], t[t.len() - 1])
            })
            .collect();
        println!(
            "COMPARE {label}: {}",
            runs.iter()
                .zip(&summary)
                .zip(&first)
                .map(|(((who, _), (best, median, worst)), first)| format!(
                    "{who} best {best:.4} s, median {median:.4} s, worst {worst:.4} s \
                     (warm-up {first:.3} s)"
                ))
                .collect::<Vec<_>>()
                .join("; ")
        );
        if runs.len() == 4 && default_set {
            println!(
                "RATIO {label}: reset kept {:.2}x best, {:.2}x median; \
                 reset dropped {:.2}x best, {:.2}x median; \
                 conditioned {:.2}x best, {:.2}x median",
                summary[0].0 / summary[2].0,
                summary[0].1 / summary[2].1,
                summary[0].0 / summary[1].0,
                summary[0].1 / summary[1].1,
                summary[0].0 / summary[3].0,
                summary[0].1 / summary[3].1,
            );
            println!(
                "RATIO {label}: conditioned vs resumer {:.2}x best, {:.2}x median",
                summary[1].0 / summary[3].0,
                summary[1].1 / summary[3].1,
            );
            for i in 1..4 {
                let (tvd, z) = compare(&outcomes[0], &outcomes[i]);
                let agree = z <= 5.0;
                ok &= agree;
                println!(
                    "OUTCOMES {label}: current vs {}: tvd {tvd:.4}, z {z:.2}: {}",
                    runs[i].0,
                    if agree { "ok" } else { "DIFFER" }
                );
            }
        }
        if !default_set && runs.len() > 1 && runs[0].0 == "current" {
            for i in 1..runs.len() {
                let (tvd, z) = compare(&outcomes[0], &outcomes[i]);
                let agree = z <= 5.0;
                ok &= agree;
                println!(
                    "RATIO {label}: {} vs current {:.2}x best, {:.2}x median; \
                     outcomes tvd {tvd:.4}, z {z:.2}: {}",
                    runs[i].0,
                    summary[0].0 / summary[i].0,
                    summary[0].1 / summary[i].1,
                    if agree { "ok" } else { "DIFFER" }
                );
            }
        }
        drop(runs);
    }
    ok
}

/// The programs' 32-bit bytecode, by name, for those that have it.
fn load_programs32(paths: &str) -> Vec<(String, Bytecode)> {
    paths
        .split('+')
        .flat_map(|path| {
            let text = std::fs::read_to_string(path).expect("the programs file reads");
            let programs: Programs = serde_json::from_str(&text).expect("the programs parse");
            programs.programs
        })
        .filter_map(|p| Some((p.name, p.bytecode32?)))
        .collect()
}

/// A 32-bit bytecode program (read through the 64-bit JSON reader) in the
/// word type the current GPU simulator takes.
fn narrow(p: &AdaptiveProgram<u64>) -> AdaptiveProgram<u32> {
    let w = |v: u64| u32::try_from(v).expect("a word of 32-bit bytecode fits in 32 bits");
    AdaptiveProgram {
        num_qubits: p.num_qubits,
        num_results: p.num_results,
        num_registers: p.num_registers,
        entry_block: w(p.entry_block),
        instructions: p
            .instructions
            .iter()
            .map(|i| Instruction {
                opcode: w(i.opcode),
                dst: w(i.dst),
                src0: w(i.src0),
                src1: w(i.src1),
                aux0: w(i.aux0),
                aux1: w(i.aux1),
                aux2: w(i.aux2),
                aux3: w(i.aux3),
            })
            .collect(),
        block_table: p
            .block_table
            .iter()
            .map(|b| Block {
                instr_offset: w(b.instr_offset),
                instr_count: w(b.instr_count),
            })
            .collect(),
        function_table: p
            .function_table
            .iter()
            .map(|f| Function {
                entry_block_id: w(f.entry_block_id),
                param_count: w(f.param_count),
                param_base_reg: w(f.param_base_reg),
                reserved: w(f.reserved),
            })
            .collect(),
        phi_entries: p
            .phi_entries
            .iter()
            .map(|e| PhiNodeEntry {
                block_id: w(e.block_id),
                val_reg: w(e.val_reg),
            })
            .collect(),
        switch_cases: p
            .switch_cases
            .iter()
            .map(|c| SwitchCase {
                case_val: w(c.case_val),
                target_block: w(c.target_block),
            })
            .collect(),
        call_args: p.call_args.iter().map(|&v| w(v)).collect(),
        constant_data: p.constant_data.iter().map(|&v| w(v)).collect(),
        quantum_ops: p
            .quantum_ops
            .iter()
            .map(|op| BytecodeOp {
                op_id: w(op.op_id),
                q1: w(op.q1),
                q2: w(op.q2),
                q3: w(op.q3),
                angle: w(op.angle),
            })
            .collect(),
    }
}

/// `config` with f32 probabilities, as the Python `NoiseConfig` hands it to
/// the current GPU simulator.
fn noise_f32(config: &NoiseConfig<f64, f64>) -> NoiseConfig<f32, f64> {
    #[allow(clippy::cast_possible_truncation)]
    let t = |table: &NoiseTable<f64>| NoiseTable {
        qubits: table.qubits,
        pauli_strings: table.pauli_strings.clone(),
        probabilities: table.probabilities.iter().map(|&p| p as f32).collect(),
        on_loss: table.on_loss,
    };
    NoiseConfig {
        i: t(&config.i),
        x: t(&config.x),
        y: t(&config.y),
        z: t(&config.z),
        h: t(&config.h),
        s: t(&config.s),
        s_adj: t(&config.s_adj),
        t: t(&config.t),
        t_adj: t(&config.t_adj),
        sx: t(&config.sx),
        sx_adj: t(&config.sx_adj),
        rx: t(&config.rx),
        ry: t(&config.ry),
        rz: t(&config.rz),
        cx: t(&config.cx),
        cy: t(&config.cy),
        cz: t(&config.cz),
        rxx: t(&config.rxx),
        ryy: t(&config.ryy),
        rzz: t(&config.rzz),
        swap: t(&config.swap),
        ccx: t(&config.ccx),
        mov: t(&config.mov),
        mz: t(&config.mz),
        mresetz: t(&config.mresetz),
        idle: config.idle,
        intrinsics: config.intrinsics.clone(),
    }
}

/// `profile,n:shots,...`: milliseconds per pass of each kind.
fn profile_mode(gpu: &Rc<Gpu>, words: &[&str]) -> bool {
    let mut resumer = QirGpuResumer::new(gpu.clone(), Strategy::ALL);
    for word in words {
        let (n, shots) = word.split_once(':').expect("n:shots");
        let (n, shots): (u32, u32) = (n.parse().expect("n"), shots.parse().expect("shots"));
        for (name, ms) in resumer.profile(n, shots, 20) {
            #[allow(clippy::cast_precision_loss)]
            let gib_s = (f64::from(shots) * (1u64 << n) as f64 * 8.0 * 2.0)
                / (ms * 1e-3)
                / f64::from(1u32 << 30);
            println!(
                "PROFILE n={n} shots={shots} {name}: {ms:.3} ms per pass \
                 ({gib_s:.1} GiB/s if it reads and writes the state once)"
            );
        }
    }
    true
}

/// `state,n:slots:gates,...`: the state after a random batch of every gate
/// kind, on random qubits (low, high, and across), for each strategy, against
/// an f64 CPU reference; passes when every fidelity is above 1 - 1e-5.
fn state_mode(gpu: &Rc<Gpu>, words: &[&str]) -> bool {
    let gates = [
        QirGate::X,
        QirGate::Y,
        QirGate::Z,
        QirGate::H,
        QirGate::S,
        QirGate::SAdj,
        QirGate::T,
        QirGate::TAdj,
        QirGate::Sx,
        QirGate::SxAdj,
        QirGate::Rx,
        QirGate::Ry,
        QirGate::Rz,
        QirGate::Cx,
        QirGate::Cy,
        QirGate::Cz,
        QirGate::Rxx,
        QirGate::Ryy,
        QirGate::Rzz,
        QirGate::Swap,
    ];
    let mut ok = true;
    let mut seed = 0x1234_5678_9abc_def0u64;
    let mut next = move || {
        seed ^= seed << 13;
        seed ^= seed >> 7;
        seed ^= seed << 17;
        seed
    };
    for word in words {
        let mut it = word.split(':').map(|w| w.parse::<u32>().expect("number"));
        let (n, slots, count) = (
            it.next().expect("n"),
            it.next().expect("slots"),
            it.next().expect("gates"),
        );
        // H on every qubit first, so that every gate acts on a superposition.
        let mut batch: Vec<QirCall> = (0..n)
            .map(|q| QirCall::Gate {
                gate: QirGate::H,
                qubits: (q, None),
                angle: None,
            })
            .collect();
        let qubit = |r: u64| u32::try_from(r % u64::from(n)).expect("small");
        for _ in 0..count {
            let gate = gates[usize::try_from(next() % gates.len() as u64).expect("small")];
            #[allow(clippy::cast_precision_loss)]
            let angle = matches!(
                gate,
                QirGate::Rx
                    | QirGate::Ry
                    | QirGate::Rz
                    | QirGate::Rxx
                    | QirGate::Ryy
                    | QirGate::Rzz
            )
            .then(|| (next() % 10_000) as f64 / 10_000.0 * 6.0 - 3.0);
            let a = qubit(next());
            let two = matches!(gate.matrix_at(angle), OperatorMatrix::Two(_));
            let second = two.then(|| {
                let mut b = qubit(next());
                while b == a {
                    b = qubit(next());
                }
                b
            });
            batch.push(QirCall::Gate {
                gate,
                qubits: (a, second),
                angle,
            });
        }
        // The f64 reference; a two-qubit matrix's row is (bit a, bit b).
        let mut psi = vec![Complex64::new(0.0, 0.0); 1 << n];
        psi[0] = Complex64::new(1.0, 0.0);
        for call in &batch {
            let QirCall::Gate {
                gate,
                qubits: (a, b),
                angle,
            } = call
            else {
                unreachable!()
            };
            match (gate.matrix_at(*angle), b) {
                (OperatorMatrix::One(m), None) => {
                    let bit = 1usize << a;
                    for k in 0..psi.len() {
                        if k & bit == 0 {
                            let (x, y) = (psi[k], psi[k | bit]);
                            psi[k] = m[0] * x + m[1] * y;
                            psi[k | bit] = m[2] * x + m[3] * y;
                        }
                    }
                }
                (OperatorMatrix::Two(m), Some(b)) => {
                    let (ba, bb) = (1usize << a, 1usize << b);
                    for k in 0..psi.len() {
                        if k & (ba | bb) == 0 {
                            let idx = [k, k | bb, k | ba, k | ba | bb];
                            let v = idx.map(|i| psi[i]);
                            for r in 0..4 {
                                psi[idx[r]] = (0..4).map(|c| m[4 * r + c] * v[c]).sum();
                            }
                        }
                    }
                }
                _ => unreachable!(),
            }
        }
        for name in [
            "blocked", "nogather", "noshare", "nokron", "fused", "perpass",
        ] {
            let mut resumer =
                QirGpuResumer::new(gpu.clone(), Strategy::named(name).expect("a strategy"));
            let state = match resumer.state_after(n, slots, &batch) {
                Ok(state) => state,
                Err(error) => {
                    println!("STATE n={n} {name}: FAILED: {error}");
                    ok = false;
                    continue;
                }
            };
            let got: Vec<Complex64> = state
                .iter()
                .map(|&[re, im]| Complex64::new(f64::from(re), f64::from(im)))
                .collect();
            let overlap: Complex64 = psi.iter().zip(&got).map(|(r, g)| r.conj() * g).sum();
            let norm: f64 = got.iter().map(Complex64::norm_sqr).sum();
            let fidelity = overlap.norm_sqr() / norm;
            let phase = overlap / overlap.norm();
            let max_diff = psi
                .iter()
                .zip(&got)
                .map(|(r, g)| (r * phase - g).norm())
                .fold(0.0f64, f64::max);
            let pass = 1.0 - fidelity < 1e-5;
            ok &= pass;
            println!(
                "STATE n={n} slots={slots} gates={} strategy={name}: 1-fidelity {:.2e}, \
                 norm {norm:.6}, max |diff| {max_diff:.2e}: {}",
                batch.len(),
                1.0 - fidelity,
                if pass { "ok" } else { "FAIL" }
            );
        }
    }
    ok
}

/// `depolarizing(p)` without noise on measurements (`mz`, `mresetz`).
fn depolarizing_gates(p: f64) -> NoiseConfig<f64, f64> {
    let mut config = depolarizing(p);
    config.mz = NoiseTable::noiseless(1);
    config.mresetz = NoiseTable::noiseless(1);
    config
}

/// Depolarizing noise of rate `p` after every gate, measurement and move
/// (`set_depolarizing(p)` on each table, as the Python `NoiseConfig` sets
/// it: each non-identity Pauli string of the table's qubits with
/// probability p / (4^q - 1)), keeping each table's loss policy.
fn depolarizing(p: f64) -> NoiseConfig<f64, f64> {
    let mut config = NoiseConfig::<f64, f64>::NOISELESS;
    if p == 0.0 {
        return config;
    }
    let set = |table: &mut NoiseTable<f64>| {
        let q = table.qubits;
        let strings: Vec<u64> = (1..(1u64 << (2 * q)))
            .map(|code| {
                // Each qubit's 2 bits as I, X, Z, Y (0..3), first qubit high.
                (0..q).fold(0u64, |acc, i| {
                    (acc << 3) | ((code >> (2 * (q - 1 - i))) & 3)
                })
            })
            .collect();
        #[allow(clippy::cast_precision_loss)]
        let each = p / strings.len() as f64;
        table.probabilities = vec![each; strings.len()];
        table.pauli_strings = strings;
    };
    for table in [
        &mut config.x,
        &mut config.y,
        &mut config.z,
        &mut config.h,
        &mut config.s,
        &mut config.s_adj,
        &mut config.t,
        &mut config.t_adj,
        &mut config.sx,
        &mut config.sx_adj,
        &mut config.rx,
        &mut config.ry,
        &mut config.rz,
        &mut config.cx,
        &mut config.cy,
        &mut config.cz,
        &mut config.rxx,
        &mut config.ryy,
        &mut config.rzz,
        &mut config.swap,
        &mut config.mov,
        &mut config.mz,
        &mut config.mresetz,
    ] {
        set(table);
    }
    config
}

/// A noise config by name: `p<rate>` depolarizing, `tz` (a Z fault after
/// every T), `tx`, `tloss<rate>` (loss after every T).
fn named_noise(name: &str) -> NoiseConfig<f64, f64> {
    if let Some(p) = name.strip_prefix("tloss") {
        let mut config = NoiseConfig::<f64, f64>::NOISELESS;
        config.t.pauli_strings = vec![4];
        config.t.probabilities = vec![p.parse().expect("a rate")];
        return config;
    }
    if let Some(p) = name.strip_prefix('p') {
        return depolarizing(p.parse().expect("a rate"));
    }
    if name == "corr" {
        // Table 0 (3 qubits): XXX with 0.2, ZIY with 0.15 (first qubit high).
        let mut config = NoiseConfig::<f64, f64>::NOISELESS;
        let mut table = NoiseTable::<f64>::noiseless(3);
        table.pauli_strings = vec![(1 << 6) | (1 << 3) | 1, (2 << 6) | 3];
        table.probabilities = vec![0.2, 0.15];
        config.intrinsics.insert(0, table);
        return config;
    }
    if let Some(p) = name.strip_prefix("idle") {
        let mut config = NoiseConfig::<f64, f64>::NOISELESS;
        config.idle.s_probability = p.parse().expect("a rate");
        return config;
    }
    let mut config = NoiseConfig::<f64, f64>::NOISELESS;
    let (string, table) = match name {
        "tz" => (2, &mut config.t),
        "tx" => (1, &mut config.t),
        "hy" => (3, &mut config.h),
        "mzx" => (1, &mut config.mz),
        "cxzz" => ((2 << 3) | 2, &mut config.cx),
        "cxxy" => ((1 << 3) | 3, &mut config.cx),
        other => panic!("no noise named {other}"),
    };
    table.pauli_strings = vec![string];
    table.probabilities = vec![1.0];
    config
}

/// `noisy,<programs>,<noise>,<name>:<shots>[:<strategy>],...`: the GPU
/// resumer under `named_noise(<noise>)` against the CPU simulator resumer
/// under the same noise (z <= 5), or refused with an error.
fn noisy_mode(gpu: &Rc<Gpu>, words: &[&str]) -> bool {
    let programs = load_programs(words[0]);
    let config = named_noise(words[1]);
    let noise: Arc<CumulativeNoiseConfig> = Arc::new(config.clone().into());
    let mut ok = true;
    for word in &words[2..] {
        let parts: Vec<&str> = word.split(':').collect();
        let name = parts[0];
        let shots: u32 = parts[1].parse().expect("shots");
        let strategy_name = parts.get(2).copied().unwrap_or("all");
        let (_, program) = programs
            .iter()
            .find(|(p, _)| p == name)
            .expect("the program");
        let machine = QirMachine::new(program);
        let mut resumer = QirGpuResumer::new(
            gpu.clone(),
            Strategy::named(strategy_name).expect("a strategy"),
        )
        .with_noise(&config);
        let t = Instant::now();
        let gpu_shots = match expect_ready(resumer.run(&machine, &QirShotId::first(shots))) {
            Ok(records) => records,
            Err(error) => {
                println!(
                    "NOISY {name} {} {strategy_name}: refused: {error}",
                    words[1]
                );
                continue;
            }
        };
        let gpu_seconds = t.elapsed().as_secs_f64();
        let t = Instant::now();
        let cpu = cpu_noisy_shots(&machine, shots, &noise);
        let cpu_seconds = t.elapsed().as_secs_f64();
        let (tvd, z) = compare(&gpu_shots, &cpu);
        let (gc, cc) = (count_results(&gpu_shots), count_results(&cpu));
        let top = |c: &BTreeMap<String, usize>| {
            let mut v: Vec<_> = c.iter().map(|(k, n)| (*n, k.clone())).collect();
            v.sort_unstable_by(|a, b| b.cmp(a));
            v.truncate(4);
            v
        };
        let pass = z <= 5.0;
        ok &= pass;
        println!(
            "NOISY {name} {} {strategy_name}: {shots} shots, gpu {gpu_seconds:.2} s, cpu              {cpu_seconds:.2} s, distinct gpu {} cpu {}, tvd {tvd:.4}, z {z:.2}: {};              top gpu {:?}; top cpu {:?}; stats {}",
            words[1],
            gc.len(),
            cc.len(),
            if pass { "ok" } else { "FAILED" },
            top(&gc),
            top(&cc),
            resumer.stats
        );
    }
    ok
}

/// `groups,<programs>,<name>:<shots>,...`: Q1 of the noise spike, on the CPU.
/// Runs each program's shots in lockstep, as the GPU resumer does, each on
/// its own f64 simulator with depolarizing noise of each rate, and counts the
/// distinct batches (groups) of each round, and the calls a resumer would
/// dispatch for them (the common prefix and suffix once, each group's
/// middle once).
fn groups_mode(words: &[&str]) -> bool {
    let programs = load_programs(words[0]);
    for config in &words[1..] {
        let (name, shots) = config.split_once(':').expect("name:shots");
        let shots: usize = shots.parse().expect("shots");
        let (_, program) = programs
            .iter()
            .find(|(p, _)| p == name)
            .expect("the program");
        let machine = QirMachine::new(program);
        let mut base_calls = 0usize;
        for p in [0.0, 1e-4, 1e-3, 1e-2] {
            let t = Instant::now();
            let noise: Arc<CumulativeNoiseConfig> = Arc::new(depolarizing(p).into());
            // Full-state simulators of every shot at once do not fit in memory
            // past ~18 qubits, so shots run in chunks; a round's distinct
            // batches are the union of each chunk's.
            let per_shot = 16usize << program.qubits();
            let chunk = ((2usize << 30) / per_shot).clamp(1, shots);
            let mut rounds: Vec<Vec<Vec<QirCall>>> = Vec::new();
            let mut faults = 0usize;
            for first in (0..shots).step_by(chunk) {
                let ids: Vec<usize> = (first..(first + chunk).min(shots)).collect();
                let mut sims: Vec<FullStateSimulator> = ids
                    .iter()
                    .map(|&s| {
                        FullStateSimulator::new(
                            program.qubits() as usize,
                            program.results() as usize,
                            (s as u32).wrapping_mul(2_654_435_761).wrapping_add(17),
                            noise.clone(),
                        )
                    })
                    .collect();
                let n = ids.len();
                let mut contexts: Vec<_> = (0..n).map(|_| machine.start_shot()).collect();
                let mut outcomes: Vec<Vec<QirOutcome>> = vec![Vec::new(); n];
                let mut done = vec![false; n];
                let mut round = 0usize;
                loop {
                    let mut batches: Vec<Vec<QirCall>> = Vec::new();
                    let mut assign: Vec<Option<usize>> = vec![None; n];
                    for s in 0..n {
                        if done[s] {
                            continue;
                        }
                        match machine.resume(&mut contexts[s], &outcomes[s]) {
                            Ok(QirStop::Ended(_)) => done[s] = true,
                            Ok(QirStop::Batch(batch)) => {
                                let g = batches
                                    .iter()
                                    .position(|b| b[..] == *batch)
                                    .unwrap_or_else(|| {
                                        batches.push(batch.to_vec());
                                        batches.len() - 1
                                    });
                                assign[s] = Some(g);
                            }
                            Err(trap) => {
                                println!("GROUPS {name} p={p}: shot {} traps: {trap:?}", ids[s]);
                                done[s] = true;
                                faults += 1;
                            }
                        }
                    }
                    if batches.is_empty() {
                        break;
                    }
                    for s in 0..n {
                        if let Some(g) = assign[s] {
                            outcomes[s].clear();
                            simulator_resumer::run_batch(
                                &mut sims[s],
                                &batches[g],
                                &mut outcomes[s],
                            );
                        }
                    }
                    if rounds.len() <= round {
                        rounds.push(Vec::new());
                    }
                    for b in batches {
                        if !rounds[round].contains(&b) {
                            rounds[round].push(b);
                        }
                    }
                    round += 1;
                }
            }
            let mut per_round: Vec<usize> = Vec::new();
            let (mut calls, mut all_calls) = (0usize, 0usize);
            for batches in &rounds {
                let (pre, suf) = if batches.len() == 1 {
                    (batches[0].len(), 0)
                } else {
                    gpu_resumer::common_ends(batches)
                };
                calls += pre + suf + batches.iter().map(|b| b.len() - pre - suf).sum::<usize>();
                all_calls += batches.iter().map(Vec::len).sum::<usize>();
                per_round.push(batches.len());
            }
            if p == 0.0 {
                base_calls = calls;
            }
            let total: usize = per_round.iter().sum();
            #[allow(clippy::cast_precision_loss)]
            let mean = total as f64 / per_round.len() as f64;
            #[allow(clippy::cast_precision_loss)]
            let growth = calls as f64 / base_calls.max(1) as f64;
            println!(
                "GROUPS {name} qubits={} shots={shots} p={p:e}: rounds {}, groups {total} \
                 (max {} per round, mean {mean:.2}), calls dispatched {calls} \
                 ({growth:.2}x noiseless; unshared {all_calls}), traps {faults}, \
                 per round {per_round:?} ({:.1} s)",
                program.qubits(),
                per_round.len(),
                per_round.iter().max().copied().unwrap_or(0),
                t.elapsed().as_secs_f64()
            );
            std::io::stdout().flush().expect("stdout flushes");
        }
    }
    true
}
