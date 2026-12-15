// Copyright (c) Microsoft Corporation.
// Licensed under the MIT License.

//! [`QodecSink`]: runs a program's instruction calls on one shot of a qodec
//! runtime, and keeps its results.

use crate::{
    ArgKind, Failure, FailureKind, Prepared,
    resolve::consumed_outcome,
    trace::{SharedLog, TraceEvent, lock},
};
use qdk_simulators::{MeasurementResult, QubitID, ResultID, bytecode::runtime::QuantumSink};
use qodec_runtime::{
    BasicReadout, Bit, Call, Executor, Fault, FaultKind, OwnedParam, QodecRuntime,
    QodecRuntimeError, Status,
};
use rustc_hash::{FxHashMap, FxHashSet};
use smallvec::{SmallVec, smallvec};

/// The quantum side of one shot. Each program qubit is a block of the top ISA,
/// labeled by its qubit id.
///
/// Like the program's own preparation, a block's preparation in `|0⟩` waits
/// for its first use, and a call that creates the block replaces it. A call
/// that consumes a block and measures its logical Z records the outcome, and
/// a later use of the qubit restores that value in a fresh block.
pub(crate) struct QodecSink<'s, 'r> {
    prepared: &'s Prepared,
    runtime: QodecRuntime<'r, String>,
    /// The runtime's results for the call being run, reused across calls.
    readouts: Vec<BasicReadout>,
    results: Vec<MeasurementResult>,
    /// Program qubits whose preparation waits for their first use.
    unprepared: FxHashSet<u64>,
    /// Program qubits whose block a call consumed, with the logical Z it
    /// measured.
    measured: FxHashMap<u64, bool>,
    /// Why the shot stopped, if it did.
    pub failure: Option<Failure>,
    /// What a trace notes, if the shot is one (see [`crate::trace`]).
    pub trace: Option<SinkTrace>,
}

/// What the sink notes during a trace.
pub(crate) struct SinkTrace {
    log: SharedLog,
    /// The source of each result a call wrote, by index in `sources`.
    result_sources: FxHashMap<ResultID, usize>,
    pub sources: Vec<(usize, usize)>,
    /// The source of each result the program read, in order.
    pub output_sources: Vec<Option<usize>>,
}

impl<'s, 'r> QodecSink<'s, 'r> {
    pub fn new(
        prepared: &'s Prepared,
        runtime: QodecRuntime<'r, String>,
        qubits: usize,
        results: usize,
    ) -> Self {
        Self {
            prepared,
            runtime,
            readouts: Vec::new(),
            results: vec![MeasurementResult::Zero; results],
            unprepared: (0..qubits as u64).collect(),
            measured: FxHashMap::default(),
            failure: None,
            trace: None,
        }
    }

    /// The sink of a trace, which notes in `log` which call each result
    /// comes from, and fails if a call depends on an earlier outcome.
    pub fn tracing(mut self, log: SharedLog) -> Self {
        self.trace = Some(SinkTrace {
            log,
            result_sources: FxHashMap::default(),
            sources: Vec::new(),
            output_sources: Vec::new(),
        });
        self
    }

    fn fail(&mut self, failure: Failure) {
        if self.failure.is_none() {
            self.failure = Some(failure);
        }
    }

    fn unsupported(&mut self, what: &str) {
        self.fail(Failure::Execution(format!(
            "{what} is not supported with a qodec: a program's quantum operations must be calls of the qodec's top instructions"
        )));
    }

    // Register values are raw words; their kind says how to read them.
    #[allow(clippy::cast_possible_truncation, clippy::cast_possible_wrap)]
    fn call(&mut self, site: usize, args: &[u64]) -> Result<(), Failure> {
        let prepared = self.prepared;
        let site = prepared
            .sites
            .get(site)
            .ok_or_else(|| Failure::Execution(format!("unknown call site {site}")))?;
        let top = &prepared.top;
        let sig = &top.instructions[site.instruction];
        if args.len() != site.arguments.len() {
            return Err(Failure::Execution(format!(
                "a call of `{}` passes {} arguments, but its call site has {}",
                sig.mnemonic,
                args.len(),
                site.arguments.len()
            )));
        }
        let mut operands = Vec::new();
        let mut result_ids = Vec::new();
        let mut values: SmallVec<[OwnedParam; 2]> = SmallVec::new();
        for (kind, &raw) in site.arguments.iter().zip(args) {
            match kind {
                ArgKind::Qubit => operands.push(raw),
                ArgKind::Result => result_ids.push(raw as usize),
                ArgKind::Bool => values.push(OwnedParam::Bool(raw != 0)),
                ArgKind::Int => values.push(OwnedParam::Int(raw as i64)),
                ArgKind::Double => values.push(OwnedParam::Float(f64::from_bits(raw))),
            }
        }
        let (inputs, outputs) = sig
            .bind(&top.types, &operands, &FxHashMap::default())
            .map_err(|e| Failure::Execution(format!("`{}`: {e}", sig.mnemonic)))?;
        let consumed: Vec<(u64, usize)> = inputs
            .iter()
            .filter(|i| !outputs.iter().any(|o| o.label == i.label))
            .map(|i| (i.label, i.offset))
            .collect();
        for &label in &operands {
            if inputs.iter().any(|i| i.label == label) {
                self.prepare_pending(label)?;
                self.restore(label)?;
            } else {
                self.unprepared.remove(&label);
                self.measured.remove(&label);
            }
        }
        let parameters = operands
            .iter()
            .map(|&b| OwnedParam::Block(b))
            .chain(values)
            .collect();
        let Some(readout) = self.execute(site.instruction, parameters, !site.receives_flags)?
        else {
            return Ok(());
        };
        if readout.outcomes.iter().any(Option::is_none) {
            return Err(unresolved("a logical measurement could not be decoded"));
        }
        for (label, offset) in consumed {
            if let Some(index) = consumed_outcome(sig, offset) {
                self.measured
                    .insert(label, readout.outcomes[index].unwrap_or_default());
            }
        }
        let flags: &[Bit] = if site.receives_flags {
            &readout.flags
        } else {
            &[]
        };
        for (&id, &value) in result_ids.iter().zip(readout.outcomes.iter().chain(flags)) {
            let value = value.ok_or_else(|| unresolved("a measurement reply is unresolved"))?;
            self.write(id, value);
        }
        if let Some(trace) = &mut self.trace {
            let latest = lock(&trace.log).latest;
            let call = latest.ok_or_else(|| {
                Failure::Execution(format!(
                    "no gadget invocation of `{}` was traced",
                    sig.mnemonic
                ))
            })?;
            let count = readout.outcomes.len() + flags.len();
            for (index, &id) in result_ids.iter().take(count).enumerate() {
                trace.result_sources.insert(id, trace.sources.len());
                trace.sources.push((call, index));
            }
        }
        Ok(())
    }

    /// Prepares `label` if its preparation is still waiting.
    fn prepare_pending(&mut self, label: u64) -> Result<(), Failure> {
        if self.unprepared.remove(&label) {
            self.prepare(label)?;
        }
        Ok(())
    }

    /// Restores the value a call measured when it consumed `label`'s block.
    fn restore(&mut self, label: u64) -> Result<(), Failure> {
        if let Some(value) = self.measured.remove(&label) {
            if self.trace.is_some() {
                return Err(Failure::Unrecordable(format!(
                    "qubit {label} is used after a measurement consumed it, so the circuit depends on the outcome"
                )));
            }
            self.prepare(label)?;
            if value {
                let flip = self.prepared.implicit.flip.clone().map_err(|e| {
                    Failure::Execution(format!("restoring a measured |1> needs an X: {e}"))
                })?;
                self.execute(flip, smallvec![OwnedParam::Block(label)], true)?;
            }
        }
        Ok(())
    }

    fn prepare(&mut self, label: u64) -> Result<(), Failure> {
        let prepare = self.prepared.implicit.prepare.clone().map_err(|e| {
            Failure::Execution(format!("preparing qubit {label} before its first use: {e}"))
        })?;
        self.execute(prepare, smallvec![OwnedParam::Block(label)], true)?;
        Ok(())
    }

    /// Runs one call, and checks its result: a recoverable condition fails
    /// the shot, and so does a raised flag when `clear_flags`, because no one
    /// receives it.
    fn execute(
        &mut self,
        instruction_id: usize,
        parameters: SmallVec<[OwnedParam; 2]>,
        clear_flags: bool,
    ) -> Result<Option<BasicReadout>, Failure> {
        let call = Call {
            instruction_id,
            parameters,
        };
        let traced = self.trace.as_ref().map(|t| lock(&t.log).events.len());
        self.readouts.clear();
        let executed = self.runtime.execute(vec![call], &mut self.readouts);
        executed.map_err(|e| match e {
            QodecRuntimeError::Fault(Fault {
                kind: FaultKind::Recoverable(status),
                detail,
                ..
            }) => match check_status(status) {
                Err(Failure::Shot(kind, _)) => Failure::Shot(kind, detail),
                _ => Failure::Execution(detail),
            },
            QodecRuntimeError::Bottom(detail) if self.trace.is_some() => {
                Failure::Unrecordable(detail)
            }
            e => Failure::Execution(e.to_string()),
        })?;
        let readout = self.readouts.pop();
        if let (Some(trace), Some(before)) = (&self.trace, traced) {
            let mut log = lock(&trace.log);
            for event in &mut log.events[before..] {
                if let TraceEvent::Call { clears_flags, .. } = event {
                    *clears_flags = clear_flags;
                }
            }
        }
        if let Some(readout) = &readout {
            check_status(readout.status)?;
            if clear_flags {
                if readout.flags.contains(&Some(true)) {
                    let mnemonic = &self.prepared.top.instructions[instruction_id].mnemonic;
                    return Err(Failure::Shot(
                        FailureKind::Rejected,
                        format!("`{mnemonic}` raised a flag that the program does not receive"),
                    ));
                }
                if readout.flags.contains(&None) {
                    return Err(unresolved("a flag could not be decoded"));
                }
            }
        }
        Ok(readout)
    }

    fn write(&mut self, id: ResultID, value: bool) {
        if id >= self.results.len() {
            self.results.resize(id + 1, MeasurementResult::Zero);
        }
        self.results[id] = if value {
            MeasurementResult::One
        } else {
            MeasurementResult::Zero
        };
    }
}

fn unresolved(message: &str) -> Failure {
    Failure::Shot(FailureKind::Unresolved, message.to_string())
}

fn check_status(status: Status) -> Result<(), Failure> {
    let failure = |kind, message: &str| Err(Failure::Shot(kind, message.to_string()));
    if status.inconsistent {
        failure(FailureKind::Inconsistent, "parity evidence is inconsistent")
    } else if status.rejected {
        failure(
            FailureKind::Rejected,
            "a gadget's flags violate its `select` hint",
        )
    } else if status.unresolved {
        failure(FailureKind::Unresolved, "a readout could not be decoded")
    } else {
        Ok(())
    }
}

impl QuantumSink for QodecSink<'_, '_> {
    fn gate(&mut self, op_id: u64, _angle: f64, _q1: QubitID, _q2: QubitID) {
        self.unsupported(&format!("the QIR gate with op id {op_id}"));
    }

    fn correlated_noise(&mut self, _intrinsic_id: u32, _targets: &[QubitID]) {
        self.unsupported("a QIR noise intrinsic");
    }

    fn measure(&mut self, op_id: u64, _qubit: QubitID, _result_id: ResultID) {
        self.unsupported(&format!("the QIR measurement with op id {op_id}"));
    }

    fn measure_joint(&mut self, op_id: u64, _q1: QubitID, _q2: QubitID, _result_id: ResultID) {
        self.unsupported(&format!("the QIR measurement with op id {op_id}"));
    }

    fn reset(&mut self, op_id: u64, _qubit: QubitID) {
        self.unsupported(&format!("the QIR reset with op id {op_id}"));
    }

    fn result(&mut self, result_id: ResultID) -> MeasurementResult {
        if let Some(trace) = &mut self.trace {
            let source = trace.result_sources.get(&result_id).copied();
            trace.output_sources.push(source);
        }
        self.results
            .get(result_id)
            .copied()
            .unwrap_or(MeasurementResult::Zero)
    }

    fn write_result(&mut self, value: bool, result_id: ResultID) {
        if self.trace.is_some() {
            self.fail(Failure::Unrecordable(
                "the program writes a result, so its circuit may depend on an outcome".to_string(),
            ));
        }
        self.write(result_id, value);
    }

    fn peek_loss(&mut self, _qubit: QubitID, _result_id: ResultID) {
        self.unsupported("a QIR loss query");
    }

    fn readout_noise(&mut self, _p_zero_as_one: f64, _p_one_as_zero: f64, _result_id: ResultID) {
        self.unsupported("a QIR readout-noise instruction");
    }

    #[allow(clippy::cast_possible_truncation)]
    fn instruction_call(&mut self, site: u64, args: &[u64]) {
        if self.failure.is_none()
            && let Err(failure) = self.call(site as usize, args)
        {
            self.fail(failure);
        }
    }

    fn halted(&self) -> bool {
        self.failure.is_some()
    }
}
