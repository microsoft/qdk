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
use std::{array, cell::RefCell, f64::consts::PI, fmt::Debug, iter::Sum};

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
    /// None marks a bypassed scope that still needs a matching end.
    caching_stack: Vec<Option<(String, i64)>>,
    /// Caching
    caching_layers: FxHashMap<(String, i64), LayerCache>,
    /// Repeating
    repeats: Vec<RepeatEntry>,
    /// Memory/Compute architecture
    memory_compute: MemoryCompute,
    /// Random number generator
    rnd: RefCell<StdRng>,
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
            repeats: vec![],
            memory_compute: MemoryCompute::None,
            rnd: RefCell::new(StdRng::seed_from_u64(0)),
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
        }
    }

    fn schedule_r(&mut self, q: usize) {
        let level = self.level_at(q);

        if level == self.layers.len() {
            self.layers.push(LayerInfo::new_with_r());
        } else {
            self.layers[level].r += 1;
        }

        self.max_layer[q] += 1;
    }

    fn schedule_t(&mut self, q: usize) {
        let level = self.level_at(q);

        if level == self.layers.len() {
            self.layers.push(LayerInfo::new_with_t());
        } else {
            self.layers[level].t += 1;
        }

        self.max_layer[q] += 1;
    }

    fn schedule_ccz(&mut self, q1: usize, q2: usize, q3: usize) {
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
        // Cached totals cannot update automatic placement or consume a forced measurement.
        if matches!(self.memory_compute, MemoryCompute::Auto(_))
            || !self.post_select_measurements.is_empty()
        {
            self.caching_stack.push(None);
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
            self.caching_stack.push(Some(label));

            true
        }
    }

    fn end_caching(&mut self) -> Result<(), String> {
        let Some(label) = self.caching_stack.pop() else {
            return Err("cannot end caching before beginning caching".to_string());
        };
        let Some(label) = label else {
            return Ok(());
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

    pub fn begin_repeat(&mut self, count: i64) -> Result<(), String> {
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
        qubits: impl IntoIterator<Item = usize> + Copy,
    ) -> Result<(), String> {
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
            Ok(val.into())
        } else {
            Ok(self.rnd.borrow_mut().random_bool(0.5).into())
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
        let index = if let Some(index) = self.free_list.pop() {
            index
        } else {
            let index = self.next_free;
            self.next_free += 1;
            self.max_layer.push(self.allocation_barrier);
            index
        };

        if matches!(self.caching_stack.last(), Some(Some(_))) {
            self.scope_peak = self.scope_peak.max(self.live_qubits());
        }
        if let MemoryCompute::Manual(mc) = &mut self.memory_compute {
            mc.allocate(index);
        }

        Ok(index)
    }

    fn qubit_release(&mut self, q: usize) -> Result<bool, String> {
        self.free_list.push(q);
        if let MemoryCompute::Manual(mc) = &mut self.memory_compute {
            mc.release(q)?;
        }
        Ok(true)
    }

    fn qubit_swap_id(&mut self, q0: usize, q1: usize) -> Result<(), String> {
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
                let qubits = qubits
                    .unwrap_array()
                    .iter()
                    .map(|v| v.clone().unwrap_qubit().deref().0)
                    .collect::<Vec<_>>();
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
                // Reusing any enclosing scope would skip this postselection, even if
                // the forced result is consumed before the scope ends.
                for label in self.caching_stack.iter_mut().filter_map(Option::take) {
                    self.caching_layers.remove(&label);
                }
                self.post_select_measurements.insert(qubit, val);

                Some(Ok(Value::unit()))
            }
            "IsResourceEstimating" => Some(Ok(Value::Bool(true))),
            _ => None,
        }
    }

    fn set_seed(&mut self, seed: Seed) {
        self.rnd = RefCell::new(seed.rng(RngRole::Measurement));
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

struct RepeatEntry {
    /// Capture the LRU state lazily so empty and single-pass blocks need no snapshot.
    lru: Option<memory_compute::LruRepeat>,
    count: usize,
    start_depth: usize,
    m_count: usize,
    wtm_count: usize,
    rfm_count: usize,
}
