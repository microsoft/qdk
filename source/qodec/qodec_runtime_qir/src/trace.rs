// Copyright (c) Microsoft Corporation.
// Licensed under the MIT License.

//! [`trace`]: a program's run on a qodec as one fixed physical circuit, for
//! decoders that decode a whole circuit at once.
//!
//! The run is one shot whose decoder decodes nothing: every readout is
//! `false`, and every call's gadget invocation is noted with the circuit
//! measurements it made. The simulator records the gates it would run (see
//! [`CircuitRecorder`]), so the circuit is the one every shot of a real run
//! samples, provided nothing in the run depends on a measurement outcome.

use crate::{CallSite, Failure, RunError, Runner, SimulatorKind, sink::QodecSink};
use qdk_simulators::{
    OutputRecord,
    action_simulators::{CircuitRecorder, RecordedCircuit},
    bytecode::{AdaptiveProgram, runtime::run_shot},
    noise_config::NoiseConfig,
};
use qodec_runtime::{
    ActionTranslator, Adapter, BasicReadout, BlockRef, Blueprint, Call, Correction, Design,
    Executor, Fault, GadgetEncoderPlan, Invocation, LayerBlueprint, LayerModel, Lower, OwnedParam,
    PlanError, QodecModel, Record, Reply, action::action_extent, compose, layer_model::Arg,
    runtime,
};
use smallvec::SmallVec;
use std::{
    collections::BTreeMap,
    sync::{Arc, Mutex, PoisonError},
};

/// A program's run on a qodec with one encoded layer, as a fixed physical
/// circuit.
#[derive(Clone, Debug)]
pub struct Trace {
    /// The physical circuit.
    pub circuit: RecordedCircuit,
    /// The encoded layer's gadget invocations and ended blocks, in order.
    pub events: Vec<TraceEvent>,
    /// For each program result that a call wrote, in order: the
    /// [`TraceEvent::Call`] that wrote it, by its index in [`Self::events`],
    /// and the readout among the call's outcomes, then flags.
    pub sources: Vec<(usize, usize)>,
    /// The program's output records. A result's value is meaningless if it
    /// has a source.
    pub records: Vec<OutputRecord>,
    /// For each output record, the index in [`Self::sources`] of the result
    /// it reports, if a call wrote it.
    pub output_sources: Vec<Option<usize>>,
}

/// An event of a [`Trace`].
#[derive(Clone, Debug)]
pub enum TraceEvent {
    /// A gadget invocation.
    Call {
        /// The mnemonic of the instruction the gadget implements.
        mnemonic: String,
        /// The invocation.
        invocation: Invocation,
        /// Its first measurement in the circuit.
        start: usize,
        /// How many measurements it made, from `start`.
        width: usize,
        /// Whether its call fails the shot on a raised flag, because no one
        /// receives the flags.
        clears_flags: bool,
    },
    /// Blocks that ended, after the call before them.
    Discard(Vec<BlockRef>),
}

/// What the recording decoder and the sink note during a trace.
#[derive(Default)]
pub(crate) struct TraceLog {
    pub events: Vec<TraceEvent>,
    measurements: usize,
    /// The last [`TraceEvent::Call`], by index.
    pub latest: Option<usize>,
}

pub(crate) type SharedLog = Arc<Mutex<TraceLog>>;

pub(crate) fn lock(log: &SharedLog) -> std::sync::MutexGuard<'_, TraceLog> {
    log.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Why a run can't be traced.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TraceError {
    /// The program or the qodec can't run.
    Invalid(RunError),
    /// The run can't be one fixed circuit.
    Unrecordable(String),
}

impl std::fmt::Display for TraceError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            TraceError::Invalid(e) => e.fmt(f),
            TraceError::Unrecordable(message) => f.write_str(message),
        }
    }
}

impl std::error::Error for TraceError {}

/// Records `program`'s run, whose instruction calls are `sites`, on `model`
/// with `noise`, which decides only where the circuit's resets go (see
/// [`CircuitRecorder::new`]).
///
/// The model must have one encoded layer. Fails if the run can't be one
/// fixed circuit: a call or a program result depends on a measurement
/// outcome, or the circuit needs gates [`CircuitRecorder`] can't record.
pub fn trace(
    model: &QodecModel,
    program: &AdaptiveProgram<u64>,
    sites: Vec<CallSite>,
    noise: &NoiseConfig<f64, f64>,
) -> Result<Trace, TraceError> {
    let unrecordable = |message: String| TraceError::Unrecordable(message);
    if model.layers.len() != 1 {
        return Err(unrecordable(
            "a trace requires a qodec with one encoded layer".to_string(),
        ));
    }
    let log = SharedLog::default();
    let design = RecordingDesign {
        log: Arc::clone(&log),
    };
    let runner = Runner::new(
        model,
        &design,
        program,
        sites,
        SimulatorKind::Stabilizer,
        noise.clone(),
    )
    .map_err(TraceError::Invalid)?;
    let prepared = &runner.prepared;
    let noisy_reset = noise.mresetz.probabilities.iter().any(|&p| p > 0.0);
    let mut recorder = CircuitRecorder::new(prepared.capacity, noisy_reset);
    let (records, sink_trace) = {
        let bottom = compose(
            ActionTranslator::new(prepared.plan.bottom()).allocating_on_use(),
            &mut recorder,
        );
        let mut sink = QodecSink::new(
            prepared,
            runtime(&prepared.plan, bottom),
            program.num_qubits as usize,
            program.num_results as usize,
        )
        .tracing(Arc::clone(&log));
        let records = run_shot(program, &mut sink);
        match sink.failure {
            Some(Failure::Execution(message)) => {
                return Err(TraceError::Invalid(RunError::Execution(message)));
            }
            Some(Failure::Unrecordable(message) | Failure::Shot(_, message)) => {
                return Err(unrecordable(message));
            }
            None => {}
        }
        (records, sink.trace.take().expect("the sink traces"))
    };
    let results = records
        .iter()
        .filter(|r| matches!(r, OutputRecord::Result(_)))
        .count();
    let mut output_sources = sink_trace.output_sources.into_iter();
    if output_sources.len() != results {
        return Err(unrecordable(
            "the program reads a measurement result, so its circuit depends on the outcome"
                .to_string(),
        ));
    }
    let output_sources = records
        .iter()
        .map(|r| match r {
            OutputRecord::Result(_) => output_sources.next().flatten(),
            _ => None,
        })
        .collect();
    let circuit = recorder.circuit().clone();
    let log = std::mem::take(&mut *lock(&log));
    if log.measurements != circuit.measurements {
        return Err(unrecordable(format!(
            "the gadget invocations made {} measurements, but the circuit has {}",
            log.measurements, circuit.measurements
        )));
    }
    Ok(Trace {
        circuit,
        events: log.events,
        sources: sink_trace.sources,
        records,
        output_sources,
    })
}

/// One gadget's circuit, recorded alone: its body on fresh qubits.
#[derive(Clone, Debug)]
pub struct GadgetTrace {
    /// The physical circuit.
    pub circuit: RecordedCircuit,
    /// Per input operand: the circuit qubits of its code qubits, in order.
    /// Inputs take the first qubits.
    pub inputs: Vec<Vec<usize>>,
    /// Per output operand: the circuit qubits of its code qubits, in order.
    pub outputs: Vec<Vec<usize>>,
}

/// Records the body of the gadget that implements `mnemonic` in `model`'s
/// one encoded layer, called with `args`, as [`trace`] records a program:
/// the gates [`CircuitRecorder`] would run, with the resets that `noise`
/// makes noisy (see [`CircuitRecorder::new`]).
///
/// Fails if the body can't be one fixed circuit: a call depends on a
/// measurement outcome or needs a gate [`CircuitRecorder`] can't record.
pub fn trace_gadget(
    model: &QodecModel,
    mnemonic: &str,
    args: &BTreeMap<String, OwnedParam>,
    noise: &NoiseConfig<f64, f64>,
) -> Result<GadgetTrace, TraceError> {
    let invalid = |message: String| TraceError::Invalid(RunError::Execution(message));
    let unrecordable = |message: String| TraceError::Unrecordable(message);
    let [layer] = model.layers.as_slice() else {
        return Err(unrecordable(
            "a trace requires a qodec with one encoded layer".to_string(),
        ));
    };
    let gadget = layer
        .upper
        .instructions
        .iter()
        .position(|sig| sig.mnemonic == mnemonic)
        .and_then(|id| layer.gadget_of[id])
        .map(|id| &layer.gadgets[id.0])
        .ok_or_else(|| invalid(format!("no gadget implements `{mnemonic}`")))?;
    let lower = &layer.lower;
    let caps = &lower.types.caps;
    let capacity = gadget.label_types.iter().map(|&t| caps[t]).sum::<usize>()
        + lower
            .instructions
            .iter()
            .map(|sig| action_extent(&sig.action))
            .max()
            .unwrap_or(0);
    let noisy_reset = noise.mresetz.probabilities.iter().any(|&p| p > 0.0);
    let mut recorder = CircuitRecorder::new(capacity, noisy_reset);
    let mut translator = ActionTranslator::new(lower).allocating_on_use();
    let failed = |e: String| unrecordable(format!("`{}`: {e}", gadget.name));
    // A recorded measurement is `false`, and nothing reads it.
    let (mut outcomes, mut readouts) = (Vec::new(), Vec::new());

    let mut inputs = Vec::with_capacity(gadget.inputs.len());
    for encoding in &gadget.inputs {
        let mut qubits = Vec::new();
        for &label in &encoding.labels {
            let (placed, ops) = translator
                .place(label as u64, gadget.label_types[label])
                .map_err(failed)?;
            recorder.execute(ops, &mut outcomes).map_err(failed)?;
            qubits.extend(placed);
        }
        inputs.push(qubits);
    }
    for call in &gadget.body {
        let mut parameters: SmallVec<[OwnedParam; 2]> = call
            .operands
            .iter()
            .map(|&label| OwnedParam::Block(label as u64))
            .collect();
        for arg in &call.args {
            parameters.push(match arg {
                Arg::Value(value) => value.clone(),
                Arg::Forwarded { name, .. } => args
                    .get(name)
                    .cloned()
                    .ok_or_else(|| invalid(format!("`{mnemonic}` needs argument `{name}`")))?,
                Arg::Readout(_) => {
                    return Err(failed(
                        "a call's argument depends on a measurement outcome".to_string(),
                    ));
                }
            });
        }
        let call = Call {
            instruction_id: call.instruction,
            parameters,
        };
        translator
            .adapt(vec![call], &mut readouts, &mut recorder)
            .map_err(failed)?;
    }
    let mut outputs = Vec::with_capacity(gadget.outputs.len());
    for encoding in &gadget.outputs {
        let mut qubits = Vec::new();
        for &label in &encoding.labels {
            let placed = translator
                .qubits_of(label as u64)
                .ok_or_else(|| failed(format!("output `{}` is not live", gadget.labels[label])))?
                .to_vec();
            for q in placed {
                qubits.push(recorder.qubit(q).map_err(failed)?);
            }
        }
        outputs.push(qubits);
    }
    Ok(GadgetTrace {
        circuit: recorder.circuit().clone(),
        inputs,
        outputs,
    })
}

/// The design of a trace: a recording decoder on each layer's encoder.
struct RecordingDesign {
    log: SharedLog,
}

impl Design for RecordingDesign {
    fn layer(
        &self,
        _index: usize,
        layer: &Arc<LayerModel>,
    ) -> Result<Box<dyn LayerBlueprint>, PlanError> {
        Ok(Box::new(compose(
            RecordingPlan {
                model: Arc::clone(layer),
                log: Arc::clone(&self.log),
            },
            GadgetEncoderPlan::<Correction>::plan(layer)?,
        )))
    }
}

struct RecordingPlan {
    model: Arc<LayerModel>,
    log: SharedLog,
}

impl Blueprint for RecordingPlan {
    type Instance = RecordingDecoder;

    fn instantiate(&self) -> RecordingDecoder {
        RecordingDecoder {
            model: Arc::clone(&self.model),
            log: Arc::clone(&self.log),
            records: Vec::new(),
        }
    }
}

/// A decoder that notes each gadget invocation and the blocks it ended, and
/// decodes every readout as `false`.
struct RecordingDecoder {
    model: Arc<LayerModel>,
    log: SharedLog,
    /// The record of the call being run, reused across calls.
    records: Vec<Record>,
}

impl Adapter for RecordingDecoder {
    type Input = Vec<Call>;
    type Output = Vec<Reply>;
    type ReturnTy = Result<(), Fault>;
    type BelowInput = Vec<Lower<Correction>>;
    type BelowOutput = Vec<Record>;
    type BelowReturnTy = Result<(), Fault>;

    fn adapt(
        &mut self,
        calls: Vec<Call>,
        replies: &mut Vec<Reply>,
        below: &mut dyn Executor<
            Input = Vec<Lower<Correction>>,
            Output = Vec<Record>,
            ReturnTy = Result<(), Fault>,
        >,
    ) -> Result<(), Fault> {
        for call in calls {
            let instruction = self
                .model
                .upper
                .instructions
                .get(call.instruction_id)
                .ok_or_else(|| Fault::protocol("a call of an unknown instruction"))?;
            self.records.clear();
            below.execute(vec![Lower::Call(call)], &mut self.records)?;
            let record = match self.records.pop() {
                Some(record) if self.records.is_empty() => record,
                _ => {
                    return Err(Fault::protocol(format!(
                        "{} records for one call",
                        self.records.len() + 1
                    )));
                }
            };
            let mut log = lock(&self.log);
            let implemented = record.invocation.is_some();
            if let Some(invocation) = &record.invocation {
                let gadget = self
                    .model
                    .gadgets
                    .get(invocation.gadget.0)
                    .ok_or_else(|| Fault::protocol("a record of an unknown gadget"))?;
                let mnemonic = self.model.upper.instructions[gadget.instruction]
                    .mnemonic
                    .clone();
                let (start, width) = (log.measurements, record.bits.len());
                log.measurements += width;
                log.latest = Some(log.events.len());
                log.events.push(TraceEvent::Call {
                    mnemonic,
                    invocation: invocation.clone(),
                    start,
                    width,
                    clears_flags: false,
                });
            }
            let ended: Vec<BlockRef> = record.ended().cloned().collect();
            if !ended.is_empty() {
                log.events.push(TraceEvent::Discard(ended));
            }
            if instruction.has_result() {
                if !implemented {
                    return Err(Fault::no_implementation(format!(
                        "no gadget implements `{}`",
                        instruction.mnemonic
                    )));
                }
                replies.push(Reply::Ready(BasicReadout {
                    outcomes: vec![Some(false); instruction.outcomes],
                    flags: vec![Some(false); instruction.flags],
                    status: record.status,
                }));
            }
        }
        Ok(())
    }
}
