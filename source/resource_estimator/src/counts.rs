// Copyright (c) Microsoft Corporation.
// Licensed under the MIT License.

#[cfg(test)]
mod tests;

mod memory_compute;

use num_bigint::BigUint;
use num_complex::Complex;
use qsc::{Backend, BackendResult, RngRole, Seed, interpret::Value};
use rand::{RngExt, SeedableRng, rngs::StdRng};
use rustc_hash::FxHashMap;
use std::{
    array, cell::RefCell, collections::VecDeque, f64::consts::PI, fmt::Debug, iter::Sum, rc::Rc,
};

use crate::{counts::memory_compute::CachingStrategy, system::LogicalResourceCounts};
use memory_compute::{ManualMemoryCompute, MemoryCompute, MemoryComputeInfo};

/// Resource counter implementation
///
/// This counter tracks all resources while executing a QIR program.  It takes
/// care of qubit management, gate counting, and depth calculation.
pub struct LogicalCounter {
    /// Stack of free qubits
    free_list: Vec<usize>,
    /// Next free qubit id, in case `free_list` is empty
    next_free: usize,
    /// Peak live qubits in the current cache scope, including nested hits.
    scope_peak: usize,
    /// Cache hits contribute to the global peak without allocating qubit IDs.
    cached_peak: usize,
    /// Depth counter
    max_layer: Vec<usize>,
    /// Layers
    layers: Vec<LayerInfo>,
    /// T-count (excluded in rotation count)
    t_count: usize,
    /// Number of Z rotation gates (excluding Cliffords and T gates)
    r_count: usize,
    /// CCZ count (does not contribute to T count)
    ccz_count: usize,
    /// Number of single-qubit and multiple-qubit measurements
    m_count: usize,
    /// Global allocation barrier (when calling global barrier this is advanced
    /// to allocate new qubits after the barrier)
    allocation_barrier: usize,
    /// Caching scopes that still need a matching end.
    caching_stack: Vec<CachingScope>,
    /// Caching
    caching_layers: FxHashMap<(String, i64), LayerCache>,
    /// Code fragments whose operations are replayed on a cache hit.
    fragment_ids: FxHashMap<FragmentKey, usize>,
    /// Operations of these code fragments. `None` if they cannot be replayed.
    fragments: Vec<Option<OperationNode>>,
    /// Cached code fragment that ended before releasing qubits it allocated.
    unreleased: Option<UnreleasedFragment>,
    /// Table and qubits of the code fragment that is about to begin caching, and whether
    /// it may be replayed approximately.
    caching_arguments: Option<(Rc<Vec<Value>>, Vec<usize>, bool)>,
    /// Number of replays of a code fragment that measures more than one qubit itself.
    approximate_replays: usize,
    /// Repeating
    repeats: Vec<RepeatEntry>,
    /// Memory/Compute architecture
    memory_compute: MemoryCompute,
    /// Random number generator
    rnd: RefCell<StdRng>,
    /// Random measurement results that were generated ahead of their use.
    upcoming_results: VecDeque<bool>,
    /// Map to track any post-select measurements by their associated qubit.
    /// This value is used in a measurement, if present, before generating a random result.
    post_select_measurements: FxHashMap<usize, bool>,
}

impl Default for LogicalCounter {
    fn default() -> Self {
        Self {
            free_list: vec![],
            next_free: 0,
            scope_peak: 0,
            cached_peak: 0,
            max_layer: vec![],
            layers: vec![],
            t_count: 0,
            r_count: 0,
            ccz_count: 0,
            m_count: 0,
            allocation_barrier: 0,
            caching_stack: vec![],
            caching_layers: FxHashMap::default(),
            fragment_ids: FxHashMap::default(),
            fragments: vec![],
            unreleased: None,
            caching_arguments: None,
            approximate_replays: 0,
            repeats: vec![],
            memory_compute: MemoryCompute::None,
            rnd: RefCell::new(StdRng::seed_from_u64(0)),
            upcoming_results: VecDeque::new(),
            post_select_measurements: FxHashMap::default(),
        }
    }
}

impl LogicalCounter {
    #[must_use]
    pub fn logical_resources(&self) -> LogicalResourceCounts {
        let (num_compute_qubits, read_from_memory_count, write_to_memory_count) =
            match &self.memory_compute {
                MemoryCompute::Auto(memory_compute) => (
                    Some(memory_compute.compute_size() as u64),
                    Some(memory_compute.read_from_memory_count() as u64),
                    Some(memory_compute.write_to_memory_count() as u64),
                ),
                MemoryCompute::Manual(memory_compute) => (
                    Some(memory_compute.max_compute_qubits_count as u64),
                    Some(memory_compute.reads_count as u64),
                    Some(memory_compute.writes_count as u64),
                ),
                MemoryCompute::None => (None, None, None),
            };
        let num_qubits = match &self.memory_compute {
            MemoryCompute::Manual(mc) => mc.max_compute_qubits_count + mc.max_memory_qubits_count,
            _ => self.next_free.max(self.cached_peak),
        };

        LogicalResourceCounts {
            num_qubits: num_qubits as _,
            t_count: self.t_count as _,
            rotation_count: self.r_count as _,
            rotation_depth: self.layers.iter().filter(|layer| layer.r != 0).count() as _,
            ccz_count: self.ccz_count as _,
            ccix_count: 0,
            measurement_count: self.m_count as _,
            num_compute_qubits,
            read_from_memory_count,
            write_to_memory_count,
            approximate_replay_count: (self.approximate_replays > 0)
                .then_some(self.approximate_replays as u64),
        }
    }

    fn schedule_r(&mut self, q: usize) {
        self.record_gate(Operation::Rotation, &[q]);
        let level = self.level_at(q);

        if level == self.layers.len() {
            self.layers.push(LayerInfo::new_with_r());
        } else {
            self.layers[level].r += 1;
        }

        self.max_layer[q] += 1;
    }

    fn schedule_t(&mut self, q: usize) {
        self.record_gate(Operation::T, &[q]);
        let level = self.level_at(q);

        if level == self.layers.len() {
            self.layers.push(LayerInfo::new_with_t());
        } else {
            self.layers[level].t += 1;
        }

        self.max_layer[q] += 1;
    }

    fn schedule_ccz(&mut self, q1: usize, q2: usize, q3: usize) {
        self.record_gate(Operation::Ccz, &[q1, q2, q3]);
        let d1 = self.level_at(q1);
        let d2 = self.level_at(q2);
        let d3 = self.level_at(q3);
        let max_depth = d1.max(d2).max(d3);

        if max_depth == self.layers.len() {
            self.layers.push(LayerInfo::new_with_ccz());
        } else {
            self.layers[max_depth].ccz += 1;
        }

        self.max_layer[q1] = max_depth + 1;
        self.max_layer[q2] = max_depth + 1;
        self.max_layer[q3] = max_depth + 1;
    }

    fn schedule_two_qubit_clifford(&mut self, q1: usize, q2: usize) {
        self.record_gate(Operation::Clifford, &[q1, q2]);
        let d1 = self.level_at(q1);
        let d2 = self.level_at(q2);
        let max_depth = d1.max(d2);
        self.max_layer[q1] = max_depth;
        self.max_layer[q2] = max_depth;
    }

    fn level_at(&mut self, q: usize) -> usize {
        while self.max_layer.len() <= q {
            self.qubit_allocate()
                .expect("qubit allocation should succeed");
        }

        self.max_layer[q]
    }

    fn global_barrier(&mut self) -> usize {
        let depth = self.layers.len();

        self.max_layer.fill(depth);

        self.allocation_barrier = depth;
        depth
    }

    fn live_qubits(&self) -> usize {
        self.next_free - self.free_list.len()
    }

    fn begin_caching(&mut self, name: &str, variant: i64) -> bool {
        let arguments = self.caching_arguments.take();
        // Cached estimates reproduce neither the placement state nor the layers of the
        // qubits after a cache hit, so the operations of the code fragment are replayed
        // instead. Without placement this needs the qubits that the fragment acts on.
        let replay = match self.memory_compute {
            MemoryCompute::Auto(_) => true,
            MemoryCompute::None => arguments.is_some(),
            MemoryCompute::Manual(_) => false,
        };
        if arguments.is_none() && self.recording().is_some() {
            // Without the qubits that it acts on, the code is executed on every call, as
            // part of the enclosing fragment.
            self.caching_stack.push(CachingScope::Inline);
            return true;
        }
        if replay {
            let (table, arguments, approximate) = arguments.unwrap_or_default();
            return self.begin_fragment(name, variant, table, &arguments, approximate);
        }
        if !self.post_select_measurements.is_empty() {
            // Cached totals cannot consume a forced measurement.
            self.caching_stack.push(CachingScope::Inline);
            return true;
        }
        let label = (name.to_owned(), variant);

        if let Some(LayerCache::End {
            start_depth,
            end_depth,
            aux_qubits,
            combined_layer,
            m_count,
            wtm_count,
            rfm_count,
        }) = self.caching_layers.get(&label)
        {
            let peak = self.live_qubits() + aux_qubits;
            self.cached_peak = self.cached_peak.max(peak);
            self.scope_peak = self.scope_peak.max(peak);
            self.layers.extend_from_within(*start_depth..*end_depth);

            self.t_count += combined_layer.t;
            self.r_count += combined_layer.r;
            self.ccz_count += combined_layer.ccz;
            self.m_count += *m_count;
            if let MemoryCompute::Manual(memory_compute) = &mut self.memory_compute {
                memory_compute.writes_count += wtm_count;
                memory_compute.reads_count += rfm_count;
            }

            false
        } else {
            let depth = self.global_barrier();
            let entry_qubits = self.live_qubits();

            self.caching_layers.insert(
                label.clone(),
                LayerCache::Begin {
                    start_depth: depth,
                    entry_qubits,
                    outer_peak: std::mem::replace(&mut self.scope_peak, entry_qubits),
                    m_count: self.m_count,
                    wtm_count: self.wtm_count(),
                    rfm_count: self.rfm_count(),
                },
            );
            self.caching_stack.push(CachingScope::Estimate(label));

            true
        }
    }

    fn end_caching(&mut self) -> Result<(), String> {
        self.settle_unreleased();
        let Some(scope) = self.caching_stack.pop() else {
            return Err("cannot end caching before beginning caching".to_string());
        };
        let label = match scope {
            CachingScope::Estimate(label) => label,
            CachingScope::Fragment(frame) => {
                self.end_fragment(*frame);
                return Ok(());
            }
            CachingScope::Inline => return Ok(()),
        };

        let entry = self
            .caching_layers
            .remove(&label)
            .expect("layer caching should always have matching begin and end");

        let LayerCache::Begin {
            start_depth,
            entry_qubits,
            outer_peak,
            m_count,
            wtm_count,
            rfm_count,
        } = entry
        else {
            panic!("layer caching should always have matching begin and end");
        };

        let end_depth = self.layers.len();

        let range = &self.layers[start_depth..end_depth];
        let sum: LayerInfo = range.iter().sum();
        let aux_qubits = self.scope_peak - entry_qubits;
        self.scope_peak = self.scope_peak.max(outer_peak);

        self.caching_layers.insert(
            label,
            LayerCache::End {
                start_depth,
                end_depth,
                aux_qubits,
                combined_layer: sum,
                m_count: self.m_count - m_count,
                wtm_count: self.wtm_count() - wtm_count,
                rfm_count: self.rfm_count() - rfm_count,
            },
        );

        self.global_barrier();
        Ok(())
    }

    /// Begins a cached code fragment whose operations are replayed on a cache hit. Returns
    /// false if the operations of an earlier execution were replayed instead.
    fn begin_fragment(
        &mut self,
        name: &str,
        variant: i64,
        table: Rc<Vec<Value>>,
        arguments: &[usize],
        approximate: bool,
    ) -> bool {
        self.settle_unreleased();

        // A fragment nested in an approximate one is replayed with it.
        let approximate = approximate
            || self
                .recording()
                .is_some_and(|recording| recording.approximate);
        // The rows of the table are applied when the operations are replayed, so that the
        // operations only depend on its dimensions.
        let row_length = row_length(&table);
        let key = (
            name.to_owned(),
            variant,
            arguments.len(),
            table.len(),
            row_length,
            approximate,
        );
        let id = self.fragment_ids.get(&key).copied();
        let outer_arguments = self
            .recording()
            .and_then(|recording| recording.qubits(arguments));

        if let Some(id) = id
            && self.can_replay(id)
        {
            // The enclosing fragment records a call instead of the replayed operations.
            let enclosing = self.frame().and_then(|frame| frame.recording.take());
            let fragments = std::mem::take(&mut self.fragments);
            self.replay(&fragments, id, arguments, &mut table.iter(), false);
            self.fragments = fragments;
            if let Some(frame) = self.frame() {
                frame.recording = enclosing;
            }
            self.record_call(Some(id), outer_arguments, &table);

            false
        } else {
            let recording =
                if row_length.is_some() && id.is_none_or(|id| self.fragments[id].is_some()) {
                    Recording::new(arguments, table.clone(), approximate)
                } else {
                    None
                };
            self.caching_stack
                .push(CachingScope::Fragment(Box::new(FragmentFrame {
                    key,
                    table,
                    recording,
                    outer_arguments,
                })));

            true
        }
    }

    fn end_fragment(&mut self, frame: FragmentFrame) {
        let (id, recording) = if let Some(&id) = self.fragment_ids.get(&frame.key) {
            // The fragment was executed again because its operations were not yet recorded
            // for the measurement results of this execution.
            let replayable = self.fragments[id].is_some();
            (id, frame.recording.filter(|_| replayable))
        } else {
            self.fragments.push(None);
            let id = self.fragments.len() - 1;
            self.fragment_ids.insert(frame.key, id);
            (id, frame.recording)
        };
        // Rows that the fragment did not write may have selected its operations instead.
        let recording = recording.filter(|recording| recording.written == frame.table.len());

        match recording {
            Some(recording) if recording.live_locals > 0 => {
                self.unreleased = Some(UnreleasedFragment {
                    id,
                    table: frame.table,
                    recording,
                    outer_arguments: frame.outer_arguments,
                });
            }
            recording => {
                self.finish_fragment(
                    id,
                    recording.map(Recording::finish),
                    frame.outer_arguments,
                    &frame.table,
                );
            }
        }
    }

    /// Adds the operations of an execution to a cached fragment, which cannot be replayed if
    /// there are none or if they contradict an earlier execution.
    fn finish_fragment(
        &mut self,
        id: usize,
        operations: Option<Vec<(OperationSegment, Option<bool>)>>,
        outer_arguments: Option<Vec<FragmentQubit>>,
        table: &Rc<Vec<Value>>,
    ) {
        let fragment = &mut self.fragments[id];
        let replayable =
            operations.is_some_and(|operations| OperationNode::insert(fragment, operations));
        if !replayable {
            *fragment = None;
        }
        self.record_call(replayable.then_some(id), outer_arguments, table);
    }

    /// Stops waiting for a cached fragment to release the qubits it allocated. Unless the
    /// enclosing block releases them right after the fragment ends, its operations cannot
    /// be replayed.
    fn settle_unreleased(&mut self) {
        if let Some(fragment) = self.unreleased.take() {
            self.finish_fragment(fragment.id, None, fragment.outer_arguments, &fragment.table);
        }
    }

    /// The innermost caching scope, if it is a code fragment whose operations are replayed.
    fn frame(&mut self) -> Option<&mut FragmentFrame> {
        innermost_frame(&mut self.caching_stack)
    }

    /// Operations being recorded for the innermost cached fragment in execution.
    fn recording(&mut self) -> Option<&mut Recording> {
        self.frame()?.recording.as_mut()
    }

    /// Makes the innermost cached fragment in execution one that is always executed.
    fn stop_recording(&mut self) {
        self.settle_unreleased();
        if let Some(frame) = self.frame() {
            frame.recording = None;
        }
    }

    /// Makes every enclosing fragment one that is always executed. Reusing any of them
    /// would skip a postselection, even if the forced result is consumed before it ends.
    fn bypass_enclosing_caches(&mut self) {
        for scope in &mut self.caching_stack {
            if let CachingScope::Estimate(label) = scope {
                self.caching_layers.remove(label);
                *scope = CachingScope::Inline;
            }
        }
        self.stop_recording();
    }

    /// Records a gate that is scheduled on the qubits last brought into compute.
    fn record_gate(&mut self, gate: Operation, qubits: &[usize]) {
        if self
            .recording()
            .is_some_and(|recording| !recording.gate(gate, qubits))
        {
            self.stop_recording();
        }
    }

    /// Records that the gates just applied wrote a row of the table of the fragment in
    /// execution, which cannot be replayed if they did not.
    fn record_write(&mut self, control: usize, row: &Value, targets: &[usize]) {
        self.settle_unreleased();
        if let Some(frame) = self.frame()
            && let Some(recording) = &mut frame.recording
            && !recording.write(control, row, targets)
        {
            frame.recording = None;
        }
    }

    /// Adds a nested cached fragment to the operations of the enclosing one, which cannot be
    /// replayed if the nested fragment cannot, or if `table` is neither made of the next
    /// rows of its own table nor data of a fragment without a table.
    fn record_call(
        &mut self,
        id: Option<usize>,
        arguments: Option<Vec<FragmentQubit>>,
        table: &Rc<Vec<Value>>,
    ) {
        let Some(frame) = self.frame() else {
            return;
        };
        if let (Some(recording), Some(id), Some(arguments)) = (&mut frame.recording, id, arguments)
            && (recording.rows(table) || recording.table.is_empty())
        {
            let own_rows = recording.table.is_empty() && !table.is_empty();
            recording.call(id, &arguments, own_rows.then(|| table.clone()));
        } else {
            frame.recording = None;
        }
    }

    /// Whether the operations of a cached fragment are recorded for the measurement results
    /// it is about to obtain.
    fn can_replay(&mut self, id: usize) -> bool {
        // A post-selected measurement does not use a random result.
        if !self.post_select_measurements.is_empty() {
            return false;
        }

        let Self {
            fragments,
            upcoming_results,
            rnd,
            ..
        } = self;
        let mut position = 0;
        let mut results = || {
            if position == upcoming_results.len() {
                upcoming_results.push_back(rnd.get_mut().random_bool(0.5));
            }
            position += 1;
            upcoming_results[position - 1]
        };
        operations_recorded(fragments, id, &mut results, false)
    }

    fn random_result(&mut self) -> bool {
        self.upcoming_results
            .pop_front()
            .unwrap_or_else(|| self.rnd.get_mut().random_bool(0.5))
    }

    /// Applies the operations of a cached fragment to `arguments`, as executing the fragment
    /// with the next `rows` as its table would. With `sampled`, the operations recorded for
    /// another measurement result are applied where there are none for the result obtained.
    fn replay(
        &mut self,
        fragments: &[Option<OperationNode>],
        id: usize,
        arguments: &[usize],
        rows: &mut std::slice::Iter<Value>,
        sampled: bool,
    ) {
        let mut locals = Vec::new();
        let mut used = Vec::new();
        let mut node = fragments[id]
            .as_ref()
            .expect("operations should be recorded");
        if node.sampled() {
            self.approximate_replays += 1;
        }
        let sampled = sampled || node.sampled();
        loop {
            let mut qubits = node.segment.qubits.iter();
            let mut calls = node.segment.calls.iter();
            for operation in &node.segment.operations {
                match operation {
                    Operation::Allocate => locals.push(
                        self.qubit_allocate()
                            .expect("qubit allocation should succeed"),
                    ),
                    Operation::Release => {
                        let qubit = qubits.next().expect("qubit should be recorded");
                        self.qubit_release(qubit.resolve(arguments, &locals))
                            .expect("qubit release should succeed");
                    }
                    Operation::Use(count) => {
                        used.clear();
                        used.extend(
                            qubits
                                .by_ref()
                                .take(usize::from(*count))
                                .map(|qubit| qubit.resolve(arguments, &locals)),
                        );
                        self.assert_compute_qubits(used.iter().copied())
                            .expect("automatic placement should succeed");
                    }
                    Operation::T => {
                        self.t_count += 1;
                        self.schedule_t(used[0]);
                    }
                    Operation::Rotation => {
                        self.r_count += 1;
                        self.schedule_r(used[0]);
                    }
                    Operation::Ccz => {
                        self.ccz_count += 1;
                        self.schedule_ccz(used[0], used[1], used[2]);
                    }
                    Operation::Clifford => self.schedule_two_qubit_clifford(used[0], used[1]),
                    Operation::Call => {
                        let call = calls.next().expect("call should be recorded");
                        let arguments: Vec<usize> = qubits
                            .by_ref()
                            .take(call.arguments)
                            .map(|qubit| qubit.resolve(arguments, &locals))
                            .collect();
                        match &call.table {
                            Some(table) => {
                                self.replay(
                                    fragments,
                                    call.id,
                                    &arguments,
                                    &mut table.iter(),
                                    sampled,
                                );
                            }
                            None => self.replay(fragments, call.id, &arguments, rows, sampled),
                        }
                    }
                    Operation::Write => {
                        let Some(Value::Array(row)) = rows.next() else {
                            panic!("row should be recorded");
                        };
                        let mut write = qubits
                            .by_ref()
                            .take(row.len() + 1)
                            .map(|qubit| qubit.resolve(arguments, &locals));
                        let control = write.next().expect("qubit should be recorded");
                        for (target, bit) in write.zip(row.iter()) {
                            if matches!(bit, Value::Bool(true)) {
                                self.assert_compute_qubits([control, target])
                                    .expect("automatic placement should succeed");
                                self.schedule_two_qubit_clifford(control, target);
                            }
                        }
                    }
                }
            }
            let Some(next) = &node.next else {
                return;
            };
            self.m_count += 1;
            let result = usize::from(self.random_result());
            node = next[result]
                .as_ref()
                .or(next[1 - result].as_ref().filter(|_| sampled))
                .expect("operations should be recorded for the measurement result");
        }
    }

    pub fn begin_repeat(&mut self, count: i64) -> Result<(), String> {
        // Transfers of the repetitions are not accounted for by qubit accesses.
        self.stop_recording();

        // A single execution needs a matching stack entry but no scheduling barrier.
        let start_depth = if count == 1 {
            self.layers.len()
        } else {
            self.global_barrier()
        };

        self.repeats.push(RepeatEntry {
            lru: None,
            count: count
                .try_into()
                .map_err(|_| format!("Estimate count {count} is too large to fit in a usize."))?,
            start_depth,
            m_count: self.m_count,
            wtm_count: self.wtm_count(),
            rfm_count: self.rfm_count(),
        });

        Ok(())
    }

    #[allow(clippy::similar_names)]
    pub fn end_repeat(&mut self) {
        self.stop_recording();

        if let Some(RepeatEntry {
            lru,
            count,
            start_depth,
            m_count,
            wtm_count,
            rfm_count,
        }) = self.repeats.pop()
        {
            // The body has already executed once. Only account for
            // additional iterations when count > 1. For count == 0,
            // preserve the existing behavior without undoing the body.
            if count <= 1 {
                return;
            }

            let end_depth = self.global_barrier();

            let range = &self.layers[start_depth..end_depth];
            let sum: LayerInfo = range.iter().sum();

            let r_depth = range.iter().filter(|l| l.r != 0).count();
            let combined_r_depth = r_depth * (count - 1);
            let combined_t_count = sum.t * (count - 1);
            let combined_r_count = sum.r * (count - 1);
            let combined_ccz_count = sum.ccz * (count - 1);
            let combined_m_count = (self.m_count - m_count) * (count - 1);

            if r_depth > 0 {
                let first_layer_r_count = combined_r_count - (combined_r_depth - 1);

                self.layers.push(LayerInfo {
                    ccz: combined_ccz_count,
                    r: first_layer_r_count,
                    t: combined_t_count,
                });
                for _ in 1..combined_r_depth {
                    self.layers.push(LayerInfo::new_with_r());
                }
            } else {
                self.layers.push(LayerInfo {
                    ccz: combined_ccz_count,
                    r: combined_r_count,
                    t: combined_t_count,
                });
            }

            self.t_count += combined_t_count;
            self.r_count += combined_r_count;
            self.ccz_count += combined_ccz_count;
            self.m_count += combined_m_count;

            match &mut self.memory_compute {
                MemoryCompute::Auto(memory_compute) => {
                    memory_compute.repeat_transfers(
                        lru,
                        memory_compute.read_from_memory_count() - rfm_count,
                        memory_compute.write_to_memory_count() - wtm_count,
                        count - 1,
                    );
                }
                MemoryCompute::Manual(memory_compute) => {
                    memory_compute.writes_count +=
                        (memory_compute.writes_count - wtm_count) * (count - 1);
                    memory_compute.reads_count +=
                        (memory_compute.reads_count - rfm_count) * (count - 1);
                }
                MemoryCompute::None => (),
            }

            self.global_barrier();
        }
    }

    fn add_estimate(
        &mut self,
        estimates: &[(i64, i64)],
        layout: i64,
        qubits: &[usize],
    ) -> Result<(), String> {
        self.stop_recording();

        if layout != 1 {
            return Err(
                "Parameter layout in AccountForEstimates must be 1 for PSSPCLayout.".to_string(),
            );
        }

        let mut aux_qubit_count = 0_usize;
        let mut t_count = 0_usize;
        let mut r_count = 0_usize;
        let mut r_depth = 0_usize;
        let mut ccz_count = 0_usize;
        let mut m_count = 0_usize;
        for (kind, count) in estimates {
            if *count < 0 {
                return Err(format!("Negative estimate count: {count}"));
            }
            let count: usize = (*count)
                .try_into()
                .map_err(|_| format!("Estimate count {count} is too large to fit in a usize."))?;
            match *kind {
                0 => aux_qubit_count += count,
                1 => t_count += count,
                2 => r_count += count,
                3 => r_depth += count,
                4 => ccz_count += count,
                5 => m_count += count,
                _ => return Err(format!("Unknown estimate kind: {kind}")),
            }
        }

        // Allocate helper qubits
        let helper_qubits = (0..aux_qubit_count)
            .map(|_| {
                self.qubit_allocate()
                    .expect("qubit allocation should succeed")
            })
            .collect::<Vec<_>>();

        // Set barrier among all qubits
        let all_qubits = qubits.iter().chain(helper_qubits.iter());
        let max_depth = all_qubits
            .clone()
            .map(|q| self.max_layer[*q])
            .max()
            .unwrap_or(0);
        for qubit in all_qubits {
            self.max_layer[*qubit] = max_depth;
        }

        // Add up the estimates, dividing up between layers if appropriate.
        let num_layers = if r_depth == 0 {
            if r_count != 0 {
                return Err("Rotation depth of zero must use rotation count zero.".to_string());
            }

            self.layers.push(LayerInfo {
                t: t_count,
                r: r_count,
                ccz: ccz_count,
            });

            1
        } else {
            if r_depth < (r_count as f64 / qubits.len() as f64).ceil() as usize {
                return Err(format!(
                    "Rotation depth {r_depth} is too small for rotation count {r_count} and {} qubits.",
                    qubits.len()
                ));
            }

            let r_count_per_layer = r_count / r_depth;
            let extra_count = r_count - (r_count_per_layer * r_depth);

            self.layers.push(LayerInfo {
                t: t_count,
                r: r_count_per_layer + extra_count,
                ccz: ccz_count,
            });

            for _ in 1..r_depth {
                self.layers.push(LayerInfo {
                    t: 0,
                    r: r_count_per_layer,
                    ccz: 0,
                });
            }

            r_depth
        };

        self.t_count += t_count;
        self.r_count += r_count;
        self.ccz_count += ccz_count;
        self.m_count += m_count;

        for qubit in qubits {
            self.max_layer[*qubit] += num_layers;
        }

        // Release helper qubits
        for qubit in helper_qubits {
            self.qubit_release(qubit)
                .expect("qubit release should succeed");
        }

        Ok(())
    }

    fn enable_memory_compute(&mut self, compute_capacity: i64, strategy: i64) {
        let compute_capacity: usize = compute_capacity
            .try_into()
            .expect("compute capacity is too large to fit in a usize");
        if matches!(self.memory_compute, MemoryCompute::None) {
            self.memory_compute = match strategy {
                0 => MemoryCompute::Auto(MemoryComputeInfo::new(
                    CachingStrategy::least_recently_used(compute_capacity),
                )),
                1 => MemoryCompute::Auto(MemoryComputeInfo::new(
                    CachingStrategy::least_frequently_used(compute_capacity),
                )),
                2 => MemoryCompute::Manual(ManualMemoryCompute::default()),
                _ => MemoryCompute::None,
            };
        }
    }

    /// Place the operands in compute automatically or check their manual placement.
    fn assert_compute_qubits(
        &mut self,
        qubits: impl IntoIterator<Item = usize> + Clone,
    ) -> Result<(), String> {
        self.settle_unreleased();
        if let Some(frame) = innermost_frame(&mut self.caching_stack)
            && let Some(recording) = &mut frame.recording
        {
            recording.used.clear();
            recording.used.extend(qubits.clone());
            if !recording.access() {
                frame.recording = None;
            }
        }
        match &mut self.memory_compute {
            MemoryCompute::Auto(memory_compute) => {
                memory_compute.assert_compute_qubits(qubits, &mut self.repeats);
                Ok(())
            }
            MemoryCompute::Manual(memory_compute) => memory_compute.assert_compute_qubits(qubits),
            MemoryCompute::None => Ok(()),
        }
    }

    fn wtm_count(&self) -> usize {
        match &self.memory_compute {
            MemoryCompute::Auto(mc) => mc.write_to_memory_count(),
            MemoryCompute::Manual(mc) => mc.writes_count,
            MemoryCompute::None => 0,
        }
    }

    fn rfm_count(&self) -> usize {
        match &self.memory_compute {
            MemoryCompute::Auto(mc) => mc.read_from_memory_count(),
            MemoryCompute::Manual(mc) => mc.reads_count,
            MemoryCompute::None => 0,
        }
    }
}

impl Backend for LogicalCounter {
    fn ccx(&mut self, ctl0: usize, ctl1: usize, q: usize) -> Result<(), String> {
        self.assert_compute_qubits([ctl0, ctl1, q])?;

        self.ccz_count += 1;
        self.schedule_ccz(ctl0, ctl1, q);
        Ok(())
    }

    fn cx(&mut self, ctl: usize, q: usize) -> Result<(), String> {
        self.assert_compute_qubits([ctl, q])?;

        self.schedule_two_qubit_clifford(ctl, q);
        Ok(())
    }

    fn cy(&mut self, ctl: usize, q: usize) -> Result<(), String> {
        self.assert_compute_qubits([ctl, q])?;

        self.schedule_two_qubit_clifford(ctl, q);
        Ok(())
    }

    fn cz(&mut self, ctl: usize, q: usize) -> Result<(), String> {
        self.assert_compute_qubits([ctl, q])?;

        self.schedule_two_qubit_clifford(ctl, q);
        Ok(())
    }

    fn h(&mut self, q: usize) -> Result<(), String> {
        self.assert_compute_qubits([q])?;
        Ok(())
    }

    fn m(&mut self, q: usize) -> Result<BackendResult, String> {
        self.assert_compute_qubits([q])?;

        self.m_count += 1;

        if let Some(val) = self.post_select_measurements.remove(&q) {
            self.stop_recording();
            Ok(val.into())
        } else {
            let val = self.random_result();
            // Unless it may be replayed approximately, a fragment that measures a second
            // qubit itself is executed every time: one run cannot stand in for the other
            // results.
            if self
                .recording()
                .is_some_and(|recording| !recording.approximate && !recording.path.is_empty())
            {
                self.stop_recording();
            } else if let Some(recording) = self.recording() {
                recording.measure(val);
            }
            Ok(val.into())
        }
    }

    fn mresetz(&mut self, q: usize) -> Result<BackendResult, String> {
        let result = self.m(q);
        if let MemoryCompute::Manual(mc) = &mut self.memory_compute {
            mc.reset(q)?;
        }
        result
    }

    fn reset(&mut self, q: usize) -> Result<(), String> {
        if let MemoryCompute::Manual(mc) = &mut self.memory_compute {
            mc.reset(q)?;
        }
        Ok(())
    }

    fn rx(&mut self, theta: f64, q: usize) -> Result<(), String> {
        self.rz(theta, q)
    }

    fn rxx(&mut self, theta: f64, q0: usize, q1: usize) -> Result<(), String> {
        self.rzz(theta, q0, q1)
    }

    fn ry(&mut self, theta: f64, q: usize) -> Result<(), String> {
        self.rz(theta, q)
    }

    fn ryy(&mut self, theta: f64, q0: usize, q1: usize) -> Result<(), String> {
        self.rzz(theta, q0, q1)
    }

    fn rz(&mut self, theta: f64, q: usize) -> Result<(), String> {
        self.assert_compute_qubits([q])?;

        let multiple = (theta / (PI / 4.0)).round();
        if ((multiple * (PI / 4.0)) - theta).abs() <= f64::EPSILON {
            let multiple = (multiple as i64).rem_euclid(8) as u64;
            if multiple & 1 == 1 {
                self.t(q)?;
            }
        } else {
            self.r_count += 1;
            self.schedule_r(q);
        }
        Ok(())
    }

    fn rzz(&mut self, theta: f64, q0: usize, q1: usize) -> Result<(), String> {
        self.cx(q1, q0)?;
        self.rz(theta, q0)?;
        self.cx(q1, q0)
    }

    fn sadj(&mut self, q: usize) -> Result<(), String> {
        self.assert_compute_qubits([q])?;
        Ok(())
    }

    fn s(&mut self, q: usize) -> Result<(), String> {
        self.assert_compute_qubits([q])?;
        Ok(())
    }

    fn sx(&mut self, q: usize) -> Result<(), String> {
        self.assert_compute_qubits([q])?;
        Ok(())
    }

    fn swap(&mut self, q0: usize, q1: usize) -> Result<(), String> {
        self.assert_compute_qubits([q0, q1])?;
        self.schedule_two_qubit_clifford(q0, q1);
        Ok(())
    }

    fn tadj(&mut self, q: usize) -> Result<(), String> {
        self.assert_compute_qubits([q])?;

        self.t_count += 1;
        self.schedule_t(q);
        Ok(())
    }

    fn t(&mut self, q: usize) -> Result<(), String> {
        self.assert_compute_qubits([q])?;

        self.t_count += 1;
        self.schedule_t(q);
        Ok(())
    }

    fn x(&mut self, q: usize) -> Result<(), String> {
        self.assert_compute_qubits([q])?;
        Ok(())
    }

    fn y(&mut self, q: usize) -> Result<(), String> {
        self.assert_compute_qubits([q])?;
        Ok(())
    }

    fn z(&mut self, q: usize) -> Result<(), String> {
        self.assert_compute_qubits([q])?;
        Ok(())
    }

    fn qubit_allocate(&mut self) -> Result<usize, String> {
        self.settle_unreleased();
        let index = if let Some(index) = self.free_list.pop() {
            index
        } else {
            let index = self.next_free;
            self.next_free += 1;
            self.max_layer.push(self.allocation_barrier);
            index
        };

        // A fragment inside a cached estimate allocates on its behalf.
        if self
            .caching_stack
            .iter()
            .any(|scope| matches!(scope, CachingScope::Estimate(_)))
        {
            self.scope_peak = self.scope_peak.max(self.live_qubits());
        }
        if let MemoryCompute::Manual(mc) = &mut self.memory_compute {
            mc.allocate(index);
        }
        if let Some(recording) = self.recording() {
            recording.allocate(index);
        }

        Ok(index)
    }

    fn qubit_release(&mut self, q: usize) -> Result<bool, String> {
        if let Some(fragment) = self
            .unreleased
            .take_if(|fragment| fragment.recording.release(q))
        {
            // The qubit was allocated by the cached fragment that just ended.
            if fragment.recording.live_locals > 0 {
                self.unreleased = Some(fragment);
            } else {
                self.finish_fragment(
                    fragment.id,
                    Some(fragment.recording.finish()),
                    fragment.outer_arguments,
                    &fragment.table,
                );
            }
        } else {
            self.settle_unreleased();
            if self
                .recording()
                .is_some_and(|recording| !recording.release(q))
            {
                self.stop_recording();
            }
        }
        self.free_list.push(q);
        if let MemoryCompute::Manual(mc) = &mut self.memory_compute {
            mc.release(q)?;
        }
        Ok(true)
    }

    fn qubit_swap_id(&mut self, q0: usize, q1: usize) -> Result<(), String> {
        self.stop_recording();

        // First swap the layer map for the qubits.
        self.max_layer.swap(q0, q1);

        // Then swap the post-select measurement map for the qubits, if present.
        let q0_post_select = self.post_select_measurements.remove(&q0);
        let q1_post_select = self.post_select_measurements.remove(&q1);
        if let Some(val) = q0_post_select {
            self.post_select_measurements.insert(q1, val);
        }
        if let Some(val) = q1_post_select {
            self.post_select_measurements.insert(q0, val);
        }

        if let MemoryCompute::Manual(mc) = &mut self.memory_compute {
            mc.assert_compute_qubits([q0, q1])?;
        }

        Ok(())
    }

    fn capture_quantum_state(&mut self) -> Result<(Vec<(BigUint, Complex<f64>)>, usize), String> {
        Ok((Vec::new(), 0))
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
            "BeginEstimateCaching" => {
                let values = arg.unwrap_tuple();
                let [cache_name, cache_variant] = array::from_fn(|i| values[i].clone());
                Some(Ok(Value::Bool(self.begin_caching(
                    &cache_name.unwrap_string(),
                    cache_variant.unwrap_int(),
                ))))
            }
            "EstimateCachingArgumentsInternal" => {
                let values = arg.unwrap_tuple();
                let [table, arguments, approximate] = array::from_fn(|i| values[i].clone());
                self.caching_arguments = Some((
                    table.unwrap_array(),
                    qubit_ids(arguments),
                    approximate.unwrap_bool(),
                ));
                Some(Ok(Value::unit()))
            }
            "EstimateCachingWriteInternal" => {
                let values = arg.unwrap_tuple();
                let [control, row, target] = array::from_fn(|i| values[i].clone());
                self.record_write(control.unwrap_qubit().deref().0, &row, &qubit_ids(target));
                Some(Ok(Value::unit()))
            }
            "EndEstimateCaching" => Some(self.end_caching().map(|()| Value::unit())),
            "BeginRepeatEstimatesInternal" => {
                let count = arg.unwrap_int();
                Some(self.begin_repeat(count).map(|()| Value::unit()))
            }
            "EndRepeatEstimatesInternal" => {
                self.end_repeat();
                Some(Ok(Value::unit()))
            }
            "AccountForEstimatesInternal" => {
                let values: std::rc::Rc<[Value]> = arg.unwrap_tuple();
                let [estimates, layout, qubits] = array::from_fn(|i| values[i].clone());
                let estimates = estimates
                    .unwrap_array()
                    .iter()
                    .map(|v| {
                        let entry = v.clone().unwrap_tuple();
                        let [variant, count] = array::from_fn(|i| entry[i].clone());
                        let variant = variant.unwrap_int();
                        let count = count.unwrap_int();
                        (variant, count)
                    })
                    .collect::<Vec<_>>();
                let layout = layout.unwrap_int();
                let qubits = qubit_ids(qubits);
                Some(
                    self.add_estimate(&estimates, layout, &qubits)
                        .map(|()| Value::unit()),
                )
            }
            "EnableMemoryComputeArchitecture" => {
                let values = arg.unwrap_tuple();
                let [compute_capacity, strategy] = array::from_fn(|i| values[i].clone());
                let compute_capacity = compute_capacity.unwrap_int();
                let strategy = strategy.unwrap_int();
                self.enable_memory_compute(compute_capacity, strategy);
                Some(Ok(Value::unit()))
            }
            "Load" => {
                if let MemoryCompute::Manual(mc) = &mut self.memory_compute {
                    Some(
                        mc.load(arg.unwrap_qubit().deref().0)
                            .map(|()| Value::unit()),
                    )
                } else {
                    Some(Ok(Value::unit()))
                }
            }
            "Store" => {
                if let MemoryCompute::Manual(mc) = &mut self.memory_compute {
                    Some(
                        mc.store(arg.unwrap_qubit().deref().0)
                            .map(|()| Value::unit()),
                    )
                } else {
                    Some(Ok(Value::unit()))
                }
            }
            "GlobalPhase" | "ConfigurePauliNoise" | "ConfigureQubitLoss" | "ApplyIdleNoise" => {
                Some(Ok(Value::unit()))
            }
            "PostSelectZ" => {
                let values = arg.unwrap_tuple();
                let [result, qubit] = array::from_fn(|i| values[i].clone());
                let Value::Result(BackendResult::Val(val)) = result else {
                    panic!("first argument to PostSelectZ should be a measurement result");
                };
                let qubit = qubit.unwrap_qubit().deref().0;
                self.bypass_enclosing_caches();
                self.post_select_measurements.insert(qubit, val);

                Some(Ok(Value::unit()))
            }
            "IsResourceEstimating" => Some(Ok(Value::Bool(true))),
            _ => None,
        }
    }

    fn set_seed(&mut self, seed: Seed) {
        self.rnd = RefCell::new(seed.rng(RngRole::Measurement));
        self.upcoming_results.clear();
    }
}

#[derive(Default, Debug, Clone, PartialEq, Eq)]
pub struct LayerInfo {
    t: usize,
    r: usize,
    ccz: usize,
}

impl LayerInfo {
    #[must_use]
    pub fn new_with_t() -> Self {
        Self { t: 1, r: 0, ccz: 0 }
    }

    #[must_use]
    pub fn new_with_r() -> Self {
        Self { t: 0, r: 1, ccz: 0 }
    }

    #[must_use]
    pub fn new_with_ccz() -> Self {
        Self { t: 0, r: 0, ccz: 1 }
    }
}

impl<'a> Sum<&'a LayerInfo> for LayerInfo {
    fn sum<I: Iterator<Item = &'a LayerInfo>>(iter: I) -> Self {
        let mut layer = LayerInfo::default();

        for current in iter {
            layer.t += current.t;
            layer.r += current.r;
            layer.ccz += current.ccz;
        }

        layer
    }
}

enum LayerCache {
    Begin {
        start_depth: usize,
        entry_qubits: usize,
        outer_peak: usize,
        m_count: usize,
        wtm_count: usize,
        rfm_count: usize,
    },
    End {
        start_depth: usize,
        end_depth: usize,
        aux_qubits: usize,
        combined_layer: LayerInfo,
        m_count: usize,
        wtm_count: usize,
        rfm_count: usize,
    },
}

/// A scope between `BeginEstimateCaching` and `EndEstimateCaching` in execution.
enum CachingScope {
    /// Estimates are collected under this label.
    Estimate((String, i64)),
    /// A code fragment whose operations are recorded for replay.
    Fragment(Box<FragmentFrame>),
    /// Code that is executed on every call, as part of the enclosing fragment if any.
    Inline,
}

fn innermost_frame(scopes: &mut [CachingScope]) -> Option<&mut FragmentFrame> {
    let scope = scopes
        .iter_mut()
        .rev()
        .find(|scope| !matches!(scope, CachingScope::Inline))?;
    match scope {
        CachingScope::Fragment(frame) => Some(frame),
        _ => None,
    }
}

/// Name, variant and number of arguments of a cached code fragment, number and length of
/// the rows of its table, and whether it may be replayed approximately.
type FragmentKey = (String, i64, usize, usize, Option<usize>, bool);

struct FragmentFrame {
    key: FragmentKey,
    table: Rc<Vec<Value>>,
    /// Operations so far, as long as they can be replayed.
    recording: Option<Recording>,
    /// Arguments in terms of the enclosing fragment, if its operations are being recorded.
    outer_arguments: Option<Vec<FragmentQubit>>,
}

/// A cached code fragment that ended before releasing qubits it allocated. Its operations
/// are complete once the enclosing block has released them.
struct UnreleasedFragment {
    id: usize,
    table: Rc<Vec<Value>>,
    recording: Recording,
    outer_arguments: Option<Vec<FragmentQubit>>,
}

/// Qubit of a cached code fragment, independent of the qubits of any one execution.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum FragmentQubit {
    /// Position in the arguments of the fragment.
    Argument(u32),
    /// Qubit allocated by the fragment, in order of allocation.
    Local(u32),
}

impl FragmentQubit {
    fn resolve(self, arguments: &[usize], locals: &[usize]) -> usize {
        match self {
            FragmentQubit::Argument(index) => arguments[index as usize],
            FragmentQubit::Local(index) => locals[index as usize],
        }
    }
}

/// What a cached code fragment does to the counter.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Operation {
    /// Allocates the next local qubit.
    Allocate,
    /// Releases the next qubit of the segment.
    Release,
    /// A gate or measurement brings this many of the next qubits of the segment into compute.
    Use(u8),
    /// Schedules a T gate on the qubit last brought into compute.
    T,
    /// Schedules a rotation on the qubit last brought into compute.
    Rotation,
    /// Schedules a CCZ gate on the qubits last brought into compute.
    Ccz,
    /// Schedules a two-qubit Clifford gate on the qubits last brought into compute.
    Clifford,
    /// Executes the next nested cached fragment of the segment.
    Call,
    /// Applies X to those of the next qubits of the segment that the next row of the table
    /// selects, controlled on the qubit before them.
    Write,
}

/// Operations of a code fragment up to its end or its next measurement result.
#[derive(Debug, Default, PartialEq)]
struct OperationSegment {
    operations: Vec<Operation>,
    /// Qubits of `operations`, in order.
    qubits: Vec<FragmentQubit>,
    /// Nested cached fragment of each `Operation::Call`, in order.
    calls: Vec<Call>,
}

/// A nested cached fragment in the operations of a fragment.
#[derive(Debug, PartialEq)]
struct Call {
    id: usize,
    /// Number of arguments.
    arguments: usize,
    /// Table of the nested fragment, unless that is made of the next rows of the table of
    /// the enclosing fragment.
    table: Option<Rc<Vec<Value>>>,
}

/// Operations of a code fragment, by measurement results.
struct OperationNode {
    segment: OperationSegment,
    /// Operations that follow each result of the measurement after `segment`, where
    /// recorded. `None` if the fragment ends after `segment`.
    next: Option<Box<[Option<OperationNode>; 2]>>,
}

impl OperationNode {
    /// Whether the fragment obtains more than one measurement result of its own, which is
    /// only recorded for a fragment that may be replayed approximately. Its operations are
    /// then recorded for the results of one execution only, instead of once for each
    /// combination of results.
    fn sampled(&self) -> bool {
        let follows =
            |node: &Option<OperationNode>| node.as_ref().is_some_and(|node| node.next.is_some());
        self.next
            .as_ref()
            .is_some_and(|next| next.iter().any(follows))
    }

    /// Adds the operations of one execution. Returns false if they contradict an earlier
    /// execution with the same measurement results.
    fn insert(
        root: &mut Option<OperationNode>,
        path: Vec<(OperationSegment, Option<bool>)>,
    ) -> bool {
        let mut slot = root;
        for (segment, result) in path {
            if slot.as_ref().is_some_and(|node| node.segment != segment) {
                return false;
            }
            let node = slot.get_or_insert_with(|| OperationNode {
                segment,
                next: result.map(|_| Box::new([None, None])),
            });
            match (&mut node.next, result) {
                (Some(next), Some(result)) => slot = &mut next[usize::from(result)],
                (None, None) => return true,
                _ => return false,
            }
        }
        true
    }
}

/// Operations of a code fragment in execution.
struct Recording {
    /// Arguments of the fragment and qubits it has allocated and not released.
    qubits: FxHashMap<usize, FragmentQubit>,
    local_count: u32,
    live_locals: usize,
    /// Qubits last brought into compute.
    used: Vec<usize>,
    table: Rc<Vec<Value>>,
    /// Number of rows of `table` that were written, by the fragment or nested ones.
    written: usize,
    /// Finished segments with the measurement results that ended them.
    path: Vec<(OperationSegment, Option<bool>)>,
    segment: OperationSegment,
    /// Whether to record more than one measurement result.
    approximate: bool,
}

impl Recording {
    /// Returns `None` if `arguments` are not distinct qubits.
    fn new(arguments: &[usize], table: Rc<Vec<Value>>, approximate: bool) -> Option<Self> {
        let mut qubits = FxHashMap::default();
        for (index, q) in arguments.iter().enumerate() {
            let argument = FragmentQubit::Argument(u32::try_from(index).ok()?);
            if qubits.insert(*q, argument).is_some() {
                return None;
            }
        }
        Some(Self {
            qubits,
            local_count: 0,
            live_locals: 0,
            used: vec![],
            table,
            written: 0,
            path: vec![],
            segment: OperationSegment::default(),
            approximate,
        })
    }

    /// Returns `None` if one of `qubits` is neither an argument of the fragment nor
    /// allocated by it.
    fn qubits(&self, qubits: &[usize]) -> Option<Vec<FragmentQubit>> {
        qubits.iter().map(|q| self.qubits.get(q).copied()).collect()
    }

    fn allocate(&mut self, q: usize) {
        self.qubits
            .insert(q, FragmentQubit::Local(self.local_count));
        self.local_count += 1;
        self.live_locals += 1;
        self.segment.operations.push(Operation::Allocate);
    }

    /// Returns false if the qubit was not allocated by the fragment.
    fn release(&mut self, q: usize) -> bool {
        let Some(qubit @ FragmentQubit::Local(_)) = self.qubits.get(&q).copied() else {
            return false;
        };
        self.qubits.remove(&q);
        self.live_locals -= 1;
        self.segment.qubits.push(qubit);
        self.segment.operations.push(Operation::Release);
        true
    }

    /// Records that `used` was brought into compute. Returns false if one of these qubits
    /// is neither an argument of the fragment nor allocated by it.
    fn access(&mut self) -> bool {
        let (Some(qubits), Ok(count)) = (self.qubits(&self.used), u8::try_from(self.used.len()))
        else {
            return false;
        };
        self.segment.qubits.extend(qubits);
        self.segment.operations.push(Operation::Use(count));
        true
    }

    /// Returns false if the gate does not act on the qubits last brought into compute.
    fn gate(&mut self, gate: Operation, qubits: &[usize]) -> bool {
        if self.used != qubits {
            return false;
        }
        self.segment.operations.push(gate);
        true
    }

    /// Returns false if `rows` are not the next rows of the table to be written.
    fn rows(&mut self, rows: &[Value]) -> bool {
        let next = self.table.iter().skip(self.written);
        if next.len() < rows.len() || !next.zip(rows).all(|(next, row)| same_row(next, row)) {
            return false;
        }
        self.written += rows.len();
        true
    }

    /// Replaces the gates that the fragment just applied by a write of the next row of the
    /// table. Returns false if `row` is not that row, or if these gates are not X on the
    /// `targets` that it selects, controlled on `control`.
    fn write(&mut self, control: usize, row: &Value, targets: &[usize]) -> bool {
        let Value::Array(bits) = row else {
            return false;
        };
        let (Some(control), Some(targets)) = (self.qubits.get(&control), self.qubits(targets))
        else {
            return false;
        };
        let control = *control;
        if bits.len() != targets.len() || !self.rows(std::slice::from_ref(row)) {
            return false;
        }
        let selected = bits
            .iter()
            .zip(&targets)
            .filter(|(bit, _)| matches!(bit, Value::Bool(true)));
        let gates: Vec<FragmentQubit> = selected
            .flat_map(|(_, target)| [control, *target])
            .collect();
        let OperationSegment {
            operations, qubits, ..
        } = &mut self.segment;
        let applied = operations.len().checked_sub(gates.len());
        if !applied.is_some_and(|applied| {
            operations[applied..]
                .chunks(2)
                .all(|gate| gate == [Operation::Use(2), Operation::Clifford])
        }) || !qubits.ends_with(&gates)
        {
            return false;
        }
        operations.truncate(operations.len() - gates.len());
        qubits.truncate(qubits.len() - gates.len());
        operations.push(Operation::Write);
        qubits.push(control);
        qubits.extend(targets);
        true
    }

    fn call(&mut self, id: usize, arguments: &[FragmentQubit], table: Option<Rc<Vec<Value>>>) {
        self.segment.qubits.extend(arguments);
        self.segment.calls.push(Call {
            id,
            arguments: arguments.len(),
            table,
        });
        self.segment.operations.push(Operation::Call);
    }

    fn measure(&mut self, result: bool) {
        self.path
            .push((std::mem::take(&mut self.segment), Some(result)));
    }

    fn finish(mut self) -> Vec<(OperationSegment, Option<bool>)> {
        self.path.push((self.segment, None));
        self.path
    }
}

fn qubit_ids(qubits: Value) -> Vec<usize> {
    qubits
        .unwrap_array()
        .iter()
        .map(|v| v.clone().unwrap_qubit().deref().0)
        .collect()
}

/// Whether the operations of a cached fragment are recorded for the measurement results
/// that `results` yields, or for other results if the fragment is `sampled`.
fn operations_recorded(
    fragments: &[Option<OperationNode>],
    id: usize,
    results: &mut dyn FnMut() -> bool,
    sampled: bool,
) -> bool {
    let Some(mut node) = fragments[id].as_ref() else {
        return false;
    };
    let sampled = sampled || node.sampled();
    loop {
        for call in &node.segment.calls {
            if !operations_recorded(fragments, call.id, results, sampled) {
                return false;
            }
        }
        let Some(next) = &node.next else {
            return true;
        };
        let result = usize::from(results());
        let Some(next) = next[result]
            .as_ref()
            .or(next[1 - result].as_ref().filter(|_| sampled))
        else {
            return false;
        };
        node = next;
    }
}

/// Length of the rows of a table. `None` if they are not arrays of the same length.
fn row_length(table: &[Value]) -> Option<usize> {
    let mut lengths = table.iter().map(|row| match row {
        Value::Array(row) => Some(row.len()),
        _ => None,
    });
    let length = lengths.next().unwrap_or(Some(0))?;
    lengths.all(|other| other == Some(length)).then_some(length)
}

fn same_row(a: &Value, b: &Value) -> bool {
    match (a, b) {
        (Value::Array(a), Value::Array(b)) => Rc::ptr_eq(a, b) || a == b,
        _ => false,
    }
}

struct RepeatEntry {
    /// Capture the LRU state lazily so empty and single-pass blocks need no snapshot.
    lru: Option<memory_compute::LruRepeat>,
    count: usize,
    start_depth: usize,
    m_count: usize,
    wtm_count: usize,
    rfm_count: usize,
}
