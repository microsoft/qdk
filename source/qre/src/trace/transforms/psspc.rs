// Copyright (c) Microsoft Corporation.
// Licensed under the MIT License.

use std::f64::consts::FRAC_PI_4;

use crate::property_keys::NUM_TS_PER_ROTATION;
use crate::trace::{Gate, TraceTransform};
use crate::{Error, Property, Trace, instruction_ids};

/// Implements the Parellel Synthesis Sequential Pauli Computation (PSSPC)
/// layout algorithm described in Appendix D in
/// [arXiv:2211.07629](https://arxiv.org/pdf/2211.07629).  This scheme combines
/// sequential Pauli-based computation (SPC) as described in
/// [arXiv:1808.02892](https://arxiv.org/pdf/1808.02892) and
/// [arXiv:2109.02746](https://arxiv.org/pdf/2109.02746) with an approach to
/// synthesize sets of diagonal non-Cliﬀord unitaries in parallel as done in
/// [arXiv:2110.11493](https://arxiv.org/pdf/2110.11493).
///
/// References:
/// - Michael E. Beverland, Prakash Murali, Matthias Troyer, Krysta M. Svore,
///   Torsten Hoefler, Vadym Kliuchnikov, Guang Hao Low, Mathias Soeken, Aarthi
///   Sundaram, Alexander Vaschillo: Assessing requirements to scale to
///   practical quantum advantage,
///   [arXiv:2211.07629](https://arxiv.org/pdf/2211.07629)
/// - Daniel Litinski: A Game of Surface Codes: Large-Scale Quantum Computing
///   with Lattice Surgery, [arXiv:1808.02892](https://arxiv.org/pdf/1808.02892)
/// - Christopher Chamberland, Earl T. Campbell: Universal quantum computing
///   with twist-free and temporally encoded lattice surgery,
///   [arXiv:2109.02746](https://arxiv.org/pdf/2109.02746)
/// - Michael Beverland, Vadym Kliuchnikov, Eddie Schoute: Surface code
///   compilation via edge-disjoint paths,
///   [arXiv:2110.11493](https://arxiv.org/pdf/2110.11493).
#[derive(Clone)]
pub struct PSSPC {
    /// Number of multi-qubit Pauli measurements to inject a synthesized
    /// rotation, defaults to 1, see [arXiv:2211.07629, (D3)]
    num_measurements_per_r: u64,
    /// Number of multi-qubit Pauli measurements to apply a Toffoli gate,
    /// defaults to 3, see [arXiv:2211.07629, (D3)]
    num_measurements_per_ccx: u64,
    /// Number of Pauli measurements to write to memory, defaults to 2, see
    /// [arXiv:2109.02746, Fig. 16a]
    num_measurements_per_wtm: u64,
    /// Number of Pauli measurements to read from memory, defaults to 1, see
    /// [arXiv:2109.02746, Fig. 16b]
    num_measurements_per_rfm: u64,

    /// Number of Ts per rotation synthesis
    num_ts_per_rotation: u64,
    /// Perform Toffoli gates using CCX magic states, if false, T gates are used
    ccx_magic_states: bool,
}

impl PSSPC {
    #[must_use]
    pub fn new(num_ts_per_rotation: u64, ccx_magic_states: bool) -> Self {
        Self {
            num_measurements_per_r: 1,
            num_measurements_per_ccx: 3,
            num_measurements_per_wtm: 2,
            num_measurements_per_rfm: 1,
            num_ts_per_rotation,
            ccx_magic_states,
        }
    }
}

impl PSSPC {
    #[allow(clippy::cast_possible_truncation)]
    fn psspc_counts(trace: &Trace) -> Result<PSSPCCounts, Error> {
        // Bound every category before counting, including the first use of a native trace.
        trace.block.checked_gate_count()?;
        let mut counter = PSSPCCounts::default();
        let width = trace.total_qubits();
        let mut record = |gate: &Gate, mult| {
            let cost = counter.record(gate.id, &gate.params, mult)?;
            // LogicalCounts emits CCX [0, 1, 2] even for narrower estimates.
            // Charge that placeholder without inventing wires.
            if width < 3 && gate.id == instruction_ids::CCX && gate.qubits.as_slice() == [0, 1, 2] {
                return Ok(None);
            }
            // Only gates that synchronize depths need actual qubits, even at zero cost.
            if cost.is_some()
                && let Some(&qubit) = gate.qubits.iter().find(|&&q| q >= width)
            {
                return Err(Error::InvalidTraceQubit { qubit, width });
            }
            Ok(cost)
        };
        if trace.block.repetitions != 1 || trace.block.has_repetitions() {
            counter.rotation_depth = trace.block.mapped_depth(&mut record)?;
            return Ok(counter);
        }

        let width = usize::try_from(width).map_err(|_| Error::TraceOverflow)?;
        let mut max_rotation_depth = Vec::new();
        max_rotation_depth
            .try_reserve_exact(width)
            .map_err(|_| Error::TraceOverflow)?;
        max_rotation_depth.resize(width, 0);
        let mut rotation_depth = 0;

        for (gate, mult) in trace.deep_iter() {
            if mult == 0 {
                continue;
            }
            if let Some(cost) = record(gate, mult)? {
                let depth =
                    Self::advance_operands(&gate.qubits, cost * mult, &mut max_rotation_depth);
                rotation_depth = rotation_depth.max(depth);
            }
        }
        counter.rotation_depth = rotation_depth;
        Ok(counter)
    }

    /// Moves all operands to their latest layer plus `cost` and returns that layer.
    #[allow(clippy::cast_possible_truncation)]
    fn advance_operands(qubits: &[u64], cost: u64, max_rotation_depth: &mut [u64]) -> u64 {
        let depth = qubits
            .iter()
            .map(|&q| max_rotation_depth[q as usize])
            .max()
            .unwrap_or(0)
            + cost;
        for &q in qubits {
            max_rotation_depth[q as usize] = depth;
        }
        depth
    }

    /// Share gate accounting between materialized and streamed traces.
    /// Streaming supplies one explicit gate at a time with its remapped compute
    /// addresses.
    pub(super) fn accumulate_gate(
        id: u64,
        qubits: &[u64],
        params: &[f64],
        counter: &mut PSSPCCounts,
        max_rotation_depth: &mut [u64],
    ) -> Result<(), Error> {
        if let Some(cost) = counter.record(id, params, 1)? {
            let depth = Self::advance_operands(qubits, cost, max_rotation_depth);
            counter.rotation_depth = counter.rotation_depth.max(depth);
        }
        Ok(())
    }
}

impl PSSPCCounts {
    // Return the per-execution depth increment, or None for gates that do
    // not synchronize their operands in the PSSPC model.
    #[allow(clippy::cast_possible_truncation)]
    fn record(&mut self, id: u64, params: &[f64], mult: u64) -> Result<Option<u64>, Error> {
        let counter = self;
        if instruction_ids::is_pauli_measurement(id) {
            counter.measurements += mult;
        } else if instruction_ids::is_t_like(id) {
            counter.t_like += mult;
        } else if instruction_ids::is_ccx_like(id) {
            // Eq. (D3) charges the CCX separately from rotation synthesis.
            // Propagate the latest operand layer without adding one, whether
            // the gate consumes a CCX state or four T states.
            counter.ccx_like += mult;
            return Ok(Some(0));
        } else if instruction_ids::is_rotation_like(id) {
            let mut rotation_count = 1;
            if let Some(&theta) = params.first() {
                let multiple = (theta / FRAC_PI_4).round();
                if (multiple * FRAC_PI_4 - theta).abs() <= f64::EPSILON {
                    if multiple as i64 % 2 != 0 {
                        counter.t_like += mult;
                    }
                    rotation_count = 0;
                }
            }
            counter.rotation_like += rotation_count * mult;
            return Ok(Some(rotation_count));
        } else if id == instruction_ids::READ_FROM_MEMORY {
            counter.read_from_memory += mult;
        } else if id == instruction_ids::WRITE_TO_MEMORY {
            counter.write_to_memory += mult;
        } else if !instruction_ids::is_clifford(id) {
            // Unsupported non-Clifford gate
            return Err(Error::UnsupportedInstruction { id, name: "PSSPC" });
        } else {
            return Ok(Some(0));
        }
        Ok(None)
    }
}

impl PSSPC {
    #[allow(clippy::cast_precision_loss, clippy::cast_possible_wrap)]
    pub(super) fn get_trace(
        &self,
        trace: &Trace,
        counts: &PSSPCCounts,
        logical_qubits: u64,
    ) -> Result<Trace, Error> {
        let mut transformed = trace.clone_empty(Some(logical_qubits));

        let logical_depth = self
            .logical_depth_overhead(counts)
            .ok_or(Error::TraceOverflow)?;
        let (t_states, ccx_states) = self.num_magic_states(counts).ok_or(Error::TraceOverflow)?;
        for (id, count) in [
            (instruction_ids::T, t_states),
            (instruction_ids::CCX, ccx_states),
        ] {
            trace
                .get_resource_state_count(id)
                .checked_add(count)
                .ok_or(Error::TraceOverflow)?;
        }

        transformed.increment_resource_state(instruction_ids::T, t_states);
        transformed.increment_resource_state(instruction_ids::CCX, ccx_states);

        let mut operands = Vec::new();
        operands
            .try_reserve_exact(usize::try_from(logical_qubits).map_err(|_| Error::TraceOverflow)?)
            .map_err(|_| Error::TraceOverflow)?;
        operands.extend(0..logical_qubits);
        let block = transformed.add_block(logical_depth);
        block.add_operation(instruction_ids::MULTI_PAULI_MEAS, operands, vec![]);

        // Add error due to rotation synthesis
        transformed.increment_base_error(counts.rotation_like as f64 * self.synthesis_error());

        // Track some properties
        transformed.set_property(
            NUM_TS_PER_ROTATION,
            Property::Int(self.num_ts_per_rotation as i64),
        );

        Ok(transformed)
    }

    /// Calculates the number of logical qubits required for the PSSPC layout
    /// according to Eq. (D1) in
    /// [arXiv:2211.07629](https://arxiv.org/pdf/2211.07629)
    fn logical_qubit_overhead(algorithm_qubits: u64) -> Result<u64, Error> {
        let n = u128::from(algorithm_qubits);
        let square = 8 * n;
        let root = square.isqrt();
        let padding = root + u128::from(root * root < square) + 1;
        u64::try_from(2 * n + padding).map_err(|_| Error::TraceOverflow)
    }

    /// Returns the layout width if it and the memory qubits can be represented.
    pub(super) fn layout_qubits(trace: &Trace) -> Result<u64, Error> {
        let logical_qubits = Self::logical_qubit_overhead(trace.compute_qubits())?;
        logical_qubits
            .checked_add(trace.memory_qubits.unwrap_or(0))
            .ok_or(Error::TraceOverflow)?;
        Ok(logical_qubits)
    }

    /// Calculates the number of multi-qubit Pauli measurements executed in
    /// sequence according to Eq. (D3) in
    /// [arXiv:2211.07629](https://arxiv.org/pdf/2211.07629)
    fn logical_depth_overhead(&self, counter: &PSSPCCounts) -> Option<u64> {
        let serial = counter
            .measurements
            .checked_add(counter.t_like)?
            .checked_add(counter.rotation_like)?
            .checked_add(
                self.num_ts_per_rotation
                    .checked_mul(counter.rotation_depth)?,
            )?;
        serial
            .checked_mul(self.num_measurements_per_r)?
            .checked_add(
                counter
                    .ccx_like
                    .checked_mul(self.num_measurements_per_ccx)?,
            )?
            .checked_add(
                counter
                    .read_from_memory
                    .checked_mul(self.num_measurements_per_rfm)?,
            )?
            .checked_add(
                counter
                    .write_to_memory
                    .checked_mul(self.num_measurements_per_wtm)?,
            )
    }

    /// Calculates the number of T and CCX magic states that are consumed by
    /// multi-qubit Pauli measurements executed by PSSPC according to Eq. (D4)
    /// in [arXiv:2211.07629](https://arxiv.org/pdf/2211.07629)
    ///
    /// CCX magic states are only counted if the hyper parameter
    /// `ccx_magic_states` is set to true.
    fn num_magic_states(&self, counter: &PSSPCCounts) -> Option<(u64, u64)> {
        let t_states = counter.t_like.checked_add(
            self.num_ts_per_rotation
                .checked_mul(counter.rotation_like)?,
        )?;

        if self.ccx_magic_states {
            Some((t_states, counter.ccx_like))
        } else {
            Some((t_states.checked_add(counter.ccx_like.checked_mul(4)?)?, 0))
        }
    }

    /// Calculates the synthesis error from the formula provided in Table 1 in
    /// [arXiv:2203.10064](https://arxiv.org/pdf/2203.10064) for Clifford+T in
    /// the mixed fallback approximation protocol.
    #[allow(clippy::cast_precision_loss)]
    fn synthesis_error(&self) -> f64 {
        2f64.powf((4.86 - self.num_ts_per_rotation as f64) / 0.53)
    }
}

impl TraceTransform for PSSPC {
    fn transform(&self, trace: &Trace) -> Result<Trace, Error> {
        let logical_qubits = Self::layout_qubits(trace)?;
        // Only the final synthesis cost depends on the policy, not the address schedule.
        if let Some(cache) = &trace.mapped_counts {
            let counts = cache
                .get_or_init(|| Self::psspc_counts(trace))
                .as_ref()
                .map_err(Clone::clone)?;
            return self.get_trace(trace, counts, logical_qubits);
        }
        self.get_trace(trace, &Self::psspc_counts(trace)?, logical_qubits)
    }
}

#[derive(Clone, Default)]
pub(in crate::trace) struct PSSPCCounts {
    measurements: u64,
    t_like: u64,
    ccx_like: u64,
    rotation_like: u64,
    pub(super) write_to_memory: u64,
    pub(super) read_from_memory: u64,
    rotation_depth: u64,
}
