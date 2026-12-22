// Copyright (c) Microsoft Corporation.
// Licensed under the MIT License.

use std::f64::consts::FRAC_PI_4;

use crate::property_keys::NUM_TS_PER_ROTATION;
use crate::trace::{Block, Gate, Operation, TraceTransform};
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
    fn visit_gates(
        block: &Block,
        multiplier: Option<u64>,
        visit: &mut impl FnMut(&Gate, u64) -> Result<(), Error>,
    ) -> Result<(), Error> {
        // Even a zero-cost gate can synchronize rotation depths if processed.
        if block.repetitions == 0 {
            return Ok(());
        }
        // An overflowing repetition product matters only if a gate executes.
        let mult = multiplier.and_then(|m| m.checked_mul(block.repetitions));
        for op in &block.operations {
            match op {
                Operation::GateOperation(g) => visit(g, mult.ok_or(Error::TraceOverflow)?)?,
                Operation::BlockOperation(b) => Self::visit_gates(b, mult, visit)?,
            }
        }
        Ok(())
    }

    /// Collects gate costs and rotation depth before applying a synthesis or factory policy.
    #[allow(clippy::cast_possible_truncation)]
    fn psspc_counts(trace: &Trace) -> Result<PSSPCCounts, Error> {
        let mut counter = PSSPCCounts::default();

        // Each wire records the last arbitrary rotation layer it depends on.
        // Rotations on independent wires can share a synthesis layer.
        let mut max_rotation_depth = vec![0; trace.total_qubits() as usize];

        // Each category count and the rotation depth are bounded by the total.
        let mut total = 0_u64;
        Self::visit_gates(
            &trace.block,
            Some(1),
            &mut |Gate { id, qubits, params }, mult| {
                total = total.checked_add(mult).ok_or(Error::TraceOverflow)?;
                if instruction_ids::is_pauli_measurement(*id) {
                    counter.measurements += mult;
                } else if instruction_ids::is_t_like(*id) {
                    counter.t_like += mult;
                } else if instruction_ids::is_rotation_like(*id) {
                    let mut rotation_count = mult;
                    if let Some(&theta) = params.first() {
                        let multiple = (theta / FRAC_PI_4).round();
                        if (multiple * FRAC_PI_4 - theta).abs() <= f64::EPSILON {
                            if multiple as i64 % 2 != 0 {
                                counter.t_like += mult;
                            }
                            rotation_count = 0;
                        }
                    }
                    counter.rotation_like += rotation_count;

                    // Track rotation depth
                    let mut current_depth = 0;
                    for q in qubits {
                        if max_rotation_depth[*q as usize] > current_depth {
                            current_depth = max_rotation_depth[*q as usize];
                        }
                    }
                    let new_depth = current_depth + rotation_count;
                    for q in qubits {
                        max_rotation_depth[*q as usize] = new_depth;
                    }
                    if new_depth > counter.rotation_depth {
                        counter.rotation_depth = new_depth;
                    }
                } else if *id == instruction_ids::READ_FROM_MEMORY {
                    counter.read_from_memory += mult;
                } else if *id == instruction_ids::WRITE_TO_MEMORY {
                    counter.write_to_memory += mult;
                } else {
                    if instruction_ids::is_ccx_like(*id) {
                        // Beverland et al. (https://arxiv.org/abs/2211.07629, Appendix D)
                        // charge the CCX separately from rotation synthesis in Eq. (D3).
                        // Choosing a CCX factory instead of the four T states in
                        // Eq. (D4) changes state demand, not rotation dependencies.
                        counter.ccx_like += mult;
                        // LogicalCounts emits CCX [0, 1, 2] even for narrower
                        // estimates. Charge that placeholder without inventing wires.
                        let width = trace.total_qubits();
                        if width < 3
                            && *id == instruction_ids::CCX
                            && qubits.as_slice() == [0, 1, 2]
                        {
                            return Ok(());
                        }
                        if let Some(&qubit) = qubits.iter().find(|&&q| q >= width) {
                            return Err(Error::InvalidTraceQubit { qubit, width });
                        }
                    } else if !instruction_ids::is_clifford(*id) {
                        // Unsupported non-Clifford gate
                        return Err(Error::UnsupportedInstruction {
                            id: *id,
                            name: "PSSPC",
                        });
                    }

                    // For Clifford gates, synchronize depths across qubits.
                    // CCX-like gates need the same synchronization: an Rz on the
                    // target before a CCX can constrain an Rx on either control
                    // afterward. Propagate the latest layer without adding one.
                    if !qubits.is_empty() {
                        let mut max_depth = 0;
                        for q in qubits {
                            if max_rotation_depth[*q as usize] > max_depth {
                                max_depth = max_rotation_depth[*q as usize];
                            }
                        }
                        for q in qubits {
                            max_rotation_depth[*q as usize] = max_depth;
                        }
                    }
                }
                Ok(())
            },
        )?;
        Ok(counter)
    }

    #[allow(clippy::cast_precision_loss, clippy::cast_possible_wrap)]
    fn get_trace(&self, trace: &Trace, counts: &PSSPCCounts) -> Result<Trace, Error> {
        let num_qubits = trace.compute_qubits();
        let logical_qubits = Self::logical_qubit_overhead(num_qubits);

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

        let block = transformed.add_block(logical_depth);
        block.add_operation(
            instruction_ids::MULTI_PAULI_MEAS,
            (0..logical_qubits).collect(),
            vec![],
        );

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
    #[allow(
        clippy::cast_precision_loss,
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss
    )]
    fn logical_qubit_overhead(algorithm_qubits: u64) -> u64 {
        let qubit_padding = ((8 * algorithm_qubits) as f64).sqrt().ceil() as u64 + 1;
        2 * algorithm_qubits + qubit_padding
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
        let counts = Self::psspc_counts(trace)?;

        self.get_trace(trace, &counts)
    }
}

#[derive(Default)]
struct PSSPCCounts {
    measurements: u64,
    t_like: u64,
    ccx_like: u64,
    rotation_like: u64,
    write_to_memory: u64,
    read_from_memory: u64,
    rotation_depth: u64,
}
