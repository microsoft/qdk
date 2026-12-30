// Copyright (c) Microsoft Corporation.
// Licensed under the MIT License.

#[cfg(test)]
mod tests;

use qsc::{
    Backend, BackendResult, RngRole, Seed,
    interpret::{self, GenericReceiver, Interpreter, Value},
};
use rand::{RngExt, rngs::StdRng};
use rustc_hash::FxHashMap;

use crate::{Block, Trace, instruction_ids, trace::Permutation};

#[derive(Default)]
pub struct TraceBuilder {
    trace: Trace,
    qubit_id_map: FxHashMap<usize, usize>,
    post_select_measurements: FxHashMap<usize, bool>,
    repeat_frames: Vec<RepeatFrame>,
    manual_memory: bool,
    changing_ids: bool,
    free_list: Vec<usize>,
    next_free: usize,
    live_qubits: usize,
    max_live_qubits: usize,
    measurement_rng: Option<StdRng>,
}

struct RepeatFrame {
    repetitions: u64,
    body: Block,
    free: Vec<usize>,
    next: usize,
    unsupported: Option<&'static str>,
}

impl TraceBuilder {
    #[must_use]
    pub fn into_trace(self) -> Trace {
        self.trace
            .finish_build(self.max_live_qubits as u64, self.changing_ids)
    }

    fn on_allocate(&mut self, q: usize) {
        self.live_qubits += 1;
        self.max_live_qubits = self.max_live_qubits.max(self.live_qubits);

        // Keep compute qubit count conservative while building and exact on finalize.
        self.trace.set_compute_qubits(self.max_live_qubits as u64);

        // Ensure qubit indices are stable within the trace for readability.
        if q >= self.next_free {
            self.next_free = q + 1;
        }
    }

    fn map_qubit(&self, q: usize) -> u64 {
        self.qubit_id_map.get(&q).copied().unwrap_or(q) as u64
    }

    /// Collect nested repetitions directly in their enclosing sampled block.
    fn current_block(&mut self) -> &mut Block {
        if let Some(frame) = self.repeat_frames.last_mut() {
            &mut frame.body
        } else {
            self.trace.root_block_mut()
        }
    }

    /// Match stack positions across one pass and advance the allocator past skipped passes.
    fn finish_repeat(&mut self) -> Result<Value, String> {
        let frame = self
            .repeat_frames
            .pop()
            .ok_or("cannot end repeat before beginning repeat")?;
        let mut step = None;
        if frame.repetitions > 1 {
            // Nested allocator cycles can cancel without restoring persistent wire labels.
            if let Some(reason) = frame.unsupported {
                return Err(format!("RepeatEstimates cannot replay {reason}"));
            }
            // Fresh IDs follow the old free stack in allocation order on the first pass.
            let entry = frame
                .free
                .into_iter()
                .rev()
                .chain(frame.next..self.next_free);
            if entry.clone().count() != self.free_list.len() {
                return Err("RepeatEstimates must balance temporary qubit allocations".into());
            }
            let pairs: Vec<_> = entry
                .zip(self.free_list.iter().rev().copied())
                .filter(|(a, b)| a != b)
                .collect();
            if !pairs.is_empty() {
                if self.manual_memory {
                    return Err("Changing temporary IDs require automatic memory placement".into());
                }
                self.changing_ids = true;
                let ids = Permutation::try_from(
                    pairs
                        .iter()
                        .map(|&(a, b)| (a as u64, b as u64))
                        .collect::<Vec<_>>(),
                )
                .map_err(|_| "RepeatEstimates changed the set of live qubits")?;
                // An earlier Relabel may have separated evaluator IDs from trace labels.
                let labels: Vec<_> = pairs
                    .into_iter()
                    .map(|(a, b)| (self.map_qubit(a), self.map_qubit(b)))
                    .collect();
                step = Some(Permutation::try_from(labels)?);
                let remaining = ids.power(frame.repetitions - 1);
                for q in &mut self.free_list {
                    *q = usize::try_from(remaining.apply(*q as u64))
                        .expect("allocator ID fits usize");
                }
            }
        }
        self.current_block()
            .add_repeat(frame.body, frame.repetitions, step);
        Ok(Value::unit())
    }

    /// Record a gate in the innermost sampled body or the root trace.
    fn push_gate(&mut self, id: u64, qubits: Vec<u64>, params: Vec<f64>) {
        self.current_block().add_operation(id, qubits, params);
    }

    fn load(&mut self, q: usize) {
        self.push_gate(
            instruction_ids::READ_FROM_MEMORY,
            vec![self.map_qubit(q), self.map_qubit(q)],
            vec![],
        );
    }

    fn store(&mut self, q: usize) {
        self.push_gate(
            instruction_ids::WRITE_TO_MEMORY,
            vec![self.map_qubit(q), self.map_qubit(q)],
            vec![],
        );
    }

    fn measurement_result(&mut self, q: usize) -> bool {
        self.post_select_measurements.remove(&q).unwrap_or_else(|| {
            self.measurement_rng
                .get_or_insert_with(|| Seed::system().rng(RngRole::Measurement))
                .random_bool(0.5)
        })
    }
}

impl Backend for TraceBuilder {
    fn x(&mut self, q: usize) -> Result<(), String> {
        self.push_gate(instruction_ids::PAULI_X, vec![self.map_qubit(q)], vec![]);
        Ok(())
    }

    fn cx(&mut self, ctl: usize, q: usize) -> Result<(), String> {
        self.push_gate(
            instruction_ids::CX,
            vec![self.map_qubit(ctl), self.map_qubit(q)],
            vec![],
        );
        Ok(())
    }

    fn ccx(&mut self, ctl0: usize, ctl1: usize, q: usize) -> Result<(), String> {
        self.push_gate(
            instruction_ids::CCX,
            vec![
                self.map_qubit(ctl0),
                self.map_qubit(ctl1),
                self.map_qubit(q),
            ],
            vec![],
        );
        Ok(())
    }

    fn m(&mut self, q: usize) -> Result<BackendResult, String> {
        let val = self.measurement_result(q);
        self.push_gate(instruction_ids::MEAS_Z, vec![self.map_qubit(q)], vec![]);
        Ok(val.into())
    }

    fn mresetz(&mut self, q: usize) -> Result<BackendResult, String> {
        let val = self.measurement_result(q);
        self.push_gate(
            instruction_ids::MEAS_RESET_Z,
            vec![self.map_qubit(q)],
            vec![],
        );
        Ok(val.into())
    }

    fn reset(&mut self, _q: usize) -> Result<(), String> {
        Ok(())
    }

    fn qubit_allocate(&mut self) -> Result<usize, String> {
        // map_qubit defaults fresh IDs to their own address. A recycled ID must
        // keep its address from Relabel, so do not insert an identity mapping.
        let q = self.free_list.pop().unwrap_or(self.next_free);
        self.on_allocate(q);
        Ok(q)
    }

    fn qubit_release(&mut self, q: usize) -> Result<bool, String> {
        self.live_qubits = self.live_qubits.saturating_sub(1);
        // Recycle the evaluator ID without undoing its mapping. After Relabel,
        // the original trace address may still belong to a live qubit.
        self.free_list.push(q);
        Ok(true)
    }

    fn h(&mut self, q: usize) -> Result<(), String> {
        self.push_gate(instruction_ids::H, vec![self.map_qubit(q)], vec![]);
        Ok(())
    }

    fn cy(&mut self, ctl: usize, q: usize) -> Result<(), String> {
        self.push_gate(
            instruction_ids::CY,
            vec![self.map_qubit(ctl), self.map_qubit(q)],
            vec![],
        );
        Ok(())
    }

    fn cz(&mut self, ctl: usize, q: usize) -> Result<(), String> {
        self.push_gate(
            instruction_ids::CZ,
            vec![self.map_qubit(ctl), self.map_qubit(q)],
            vec![],
        );
        Ok(())
    }

    fn rx(&mut self, theta: f64, q: usize) -> Result<(), String> {
        self.push_gate(instruction_ids::RX, vec![self.map_qubit(q)], vec![theta]);
        Ok(())
    }

    fn rxx(&mut self, theta: f64, q0: usize, q1: usize) -> Result<(), String> {
        self.push_gate(
            instruction_ids::RXX,
            vec![self.map_qubit(q0), self.map_qubit(q1)],
            vec![theta],
        );
        Ok(())
    }

    fn ry(&mut self, theta: f64, q: usize) -> Result<(), String> {
        self.push_gate(instruction_ids::RY, vec![self.map_qubit(q)], vec![theta]);
        Ok(())
    }

    fn ryy(&mut self, theta: f64, q0: usize, q1: usize) -> Result<(), String> {
        self.push_gate(
            instruction_ids::RYY,
            vec![self.map_qubit(q0), self.map_qubit(q1)],
            vec![theta],
        );
        Ok(())
    }

    fn rz(&mut self, theta: f64, q: usize) -> Result<(), String> {
        self.push_gate(instruction_ids::RZ, vec![self.map_qubit(q)], vec![theta]);
        Ok(())
    }

    fn rzz(&mut self, theta: f64, q0: usize, q1: usize) -> Result<(), String> {
        self.push_gate(
            instruction_ids::RZZ,
            vec![self.map_qubit(q0), self.map_qubit(q1)],
            vec![theta],
        );
        Ok(())
    }

    fn sadj(&mut self, q: usize) -> Result<(), String> {
        self.push_gate(instruction_ids::S_DAG, vec![self.map_qubit(q)], vec![]);
        Ok(())
    }

    fn s(&mut self, q: usize) -> Result<(), String> {
        self.push_gate(instruction_ids::S, vec![self.map_qubit(q)], vec![]);
        Ok(())
    }

    fn sx(&mut self, q: usize) -> Result<(), String> {
        self.push_gate(instruction_ids::SQRT_X, vec![self.map_qubit(q)], vec![]);
        Ok(())
    }

    fn swap(&mut self, q0: usize, q1: usize) -> Result<(), String> {
        self.push_gate(
            instruction_ids::SWAP,
            vec![self.map_qubit(q0), self.map_qubit(q1)],
            vec![],
        );
        Ok(())
    }

    fn tadj(&mut self, q: usize) -> Result<(), String> {
        self.push_gate(instruction_ids::T_DAG, vec![self.map_qubit(q)], vec![]);
        Ok(())
    }

    fn t(&mut self, q: usize) -> Result<(), String> {
        self.push_gate(instruction_ids::T, vec![self.map_qubit(q)], vec![]);
        Ok(())
    }

    fn y(&mut self, q: usize) -> Result<(), String> {
        self.push_gate(instruction_ids::PAULI_Y, vec![self.map_qubit(q)], vec![]);
        Ok(())
    }

    fn z(&mut self, q: usize) -> Result<(), String> {
        self.push_gate(instruction_ids::PAULI_Z, vec![self.map_qubit(q)], vec![]);
        Ok(())
    }

    fn qubit_swap_id(&mut self, q0: usize, q1: usize) -> Result<(), String> {
        for frame in &mut self.repeat_frames {
            frame.unsupported = Some("Relabel");
        }
        let q0_id = self.qubit_id_map.remove(&q0).unwrap_or(q0);
        let q1_id = self.qubit_id_map.remove(&q1).unwrap_or(q1);
        self.qubit_id_map.insert(q0, q1_id);
        self.qubit_id_map.insert(q1, q0_id);

        let q0_post_select = self.post_select_measurements.remove(&q0);
        let q1_post_select = self.post_select_measurements.remove(&q1);
        if let Some(val) = q0_post_select {
            self.post_select_measurements.insert(q1, val);
        }
        if let Some(val) = q1_post_select {
            self.post_select_measurements.insert(q0, val);
        }

        Ok(())
    }

    fn qubit_is_zero(&mut self, _q: usize) -> Result<bool, String> {
        Ok(true)
    }

    fn custom_intrinsic(
        &mut self,
        name: &str,
        arg: Value,
        _globals: &impl qsc::fir::PackageStoreLookup,
    ) -> Option<Result<Value, String>> {
        match name {
            "Load" | "Store" if self.changing_ids => Some(Err(
                "Changing temporary IDs require automatic memory placement".into(),
            )),
            "BeginRepeatEstimatesInternal" => {
                let count = arg.unwrap_int();
                if count < 0 {
                    return Some(Err(format!("count must be non-negative, got {count}.")));
                }
                let repetitions = count.cast_unsigned();
                self.repeat_frames.push(RepeatFrame {
                    repetitions,
                    body: Block::default(),
                    free: self.free_list.clone(),
                    next: self.next_free,
                    unsupported: (!self.post_select_measurements.is_empty())
                        .then_some("postselection"),
                });
                Some(Ok(Value::unit()))
            }
            "EndRepeatEstimatesInternal" => Some(self.finish_repeat()),
            "BeginEstimateCaching" | "IsResourceEstimating" => Some(Ok(Value::Bool(true))),
            "EndEstimateCaching"
            | "GlobalPhase"
            | "ConfigurePauliNoise"
            | "ConfigureQubitLoss"
            | "ApplyIdleNoise"
            | "EnableMemoryComputeArchitecture" => Some(Ok(Value::unit())),
            "Load" | "Store" => {
                self.manual_memory = true;
                let q = arg.unwrap_qubit().deref().0;
                if name == "Load" {
                    self.load(q);
                } else {
                    self.store(q);
                }
                Some(Ok(Value::unit()))
            }
            "AccountForEstimatesInternal" => Some(Err(
                "AccountForEstimatesInternal is not supported in trace builder".to_string(),
            )),
            "PostSelectZ" => {
                for frame in &mut self.repeat_frames {
                    frame.unsupported = Some("postselection");
                }
                let values = arg.unwrap_tuple();
                let [result, qubit] = std::array::from_fn(|i| values[i].clone());
                let Value::Result(BackendResult::Val(val)) = result else {
                    panic!("first argument to PostSelectZ should be a measurement result");
                };
                let qubit = qubit.unwrap_qubit().deref().0;
                self.post_select_measurements.insert(qubit, val);

                Some(Ok(Value::unit()))
            }
            _ => None,
        }
    }

    fn set_seed(&mut self, seed: Seed) {
        self.measurement_rng = Some(seed.rng(RngRole::Measurement));
    }
}

pub fn trace_expr(
    interpreter: &mut Interpreter,
    expr: &str,
) -> Result<Trace, Vec<interpret::Error>> {
    let mut builder = TraceBuilder::default();
    let mut stdout = std::io::sink();
    let mut out = GenericReceiver::new(&mut stdout);

    interpreter
        .run_with_sim(&mut builder, &mut out, Some(expr), None)
        .map_err(|e| e.into_iter().collect::<Vec<_>>())?;

    Ok(builder.into_trace())
}

pub fn trace_call(
    interpreter: &mut Interpreter,
    callable: Value,
    args: Value,
) -> Result<Trace, Vec<interpret::Error>> {
    let mut builder = TraceBuilder::default();
    let mut stdout = std::io::sink();
    let mut out = GenericReceiver::new(&mut stdout);

    interpreter
        .invoke_with_sim(&mut builder, &mut out, callable, args, None)
        .map_err(|e| e.into_iter().collect::<Vec<_>>())?;

    Ok(builder.into_trace())
}
