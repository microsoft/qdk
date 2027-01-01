// Copyright (c) Microsoft Corporation.
// Licensed under the MIT License.

pub mod bytecode;
pub mod cpu_full_state_simulator;
#[cfg(feature = "gpu")]
mod gpu_full_state_simulator;
pub mod mps_simulator;
pub mod noise_config;
pub mod qir;
pub mod seed;
pub mod sparse_state_simulator;
pub mod stabilizer_simulator;

#[cfg(feature = "gpu")]
pub use gpu_full_state_simulator::*;
pub use sparse_state_simulator::SparseStateSim;
pub use sparse_state_simulator::nearly_zero::NearlyZero;

/// A qubit ID.
pub type QubitID = usize;

// A result ID.
pub type ResultID = usize;

/// The result of a mesasurement in the Z-basis.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MeasurementResult {
    Zero,
    One,
    Loss,
}

/// A single value emitted by a `__quantum__rt__*_record_output` call, captured
/// in execution order.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum OutputRecord {
    Result(MeasurementResult),
    Bool(bool),
    Int(i64),
    Double(f64),
}

pub trait Simulator {
    type Noise: Default;
    type StateDumpData;

    /// Creates a new simulator. It creates its random number generators from `seed` with
    /// [`seed::Seed::rng`].
    fn new(num_qubits: usize, num_results: usize, seed: seed::Seed, noise: Self::Noise) -> Self;

    /// Single qubit X gate.
    fn x(&mut self, target: QubitID);

    /// Single qubit Y gate.
    fn y(&mut self, target: QubitID);

    /// Single qubit Z gate.
    fn z(&mut self, target: QubitID);

    /// Single qubit H gate.
    fn h(&mut self, target: QubitID);

    /// Single qubit S gate.
    fn s(&mut self, target: QubitID);

    /// Single qubit S adjoint gate.
    fn s_adj(&mut self, target: QubitID);

    /// Single qubit SX gate.
    fn sx(&mut self, target: QubitID);

    /// Single qubit SX adjoint gate.
    fn sx_adj(&mut self, target: QubitID);

    /// Single qubit T gate.
    fn t(&mut self, target: QubitID);

    /// Single qubit T adjoint gate.
    fn t_adj(&mut self, target: QubitID);

    /// Single qubit RX gate.
    fn rx(&mut self, angle: f64, target: QubitID);

    /// Single qubit RY gate.
    fn ry(&mut self, angle: f64, target: QubitID);

    /// Single qubit RZ gate.
    fn rz(&mut self, angle: f64, target: QubitID);

    /// Controlled-X gate.
    fn cx(&mut self, control: QubitID, target: QubitID);

    /// Controlled-Y gate.
    fn cy(&mut self, control: QubitID, target: QubitID);

    /// Controlled-Z gate.
    fn cz(&mut self, control: QubitID, target: QubitID);

    /// Two qubits RXX gate.
    fn rxx(&mut self, angle: f64, q1: QubitID, q2: QubitID);

    /// Two qubits RYY gate.
    fn ryy(&mut self, angle: f64, q1: QubitID, q2: QubitID);

    /// Two qubits RZZ gate.
    fn rzz(&mut self, angle: f64, q1: QubitID, q2: QubitID);

    /// Two qubits SWAP gate.
    fn swap(&mut self, q1: QubitID, q2: QubitID);

    /// Measures a single qubit in the X basis.
    fn mx(&mut self, target: QubitID, result_id: ResultID);

    /// Measures a single qubit in the Y basis.
    fn my(&mut self, target: QubitID, result_id: ResultID);

    /// Measures a single qubit in the Z basis.
    fn mz(&mut self, target: QubitID, result_id: ResultID);

    /// `MResetZ` operation.
    fn mresetz(&mut self, target: QubitID, result_id: ResultID);

    /// Measures the X⊗X observable on two qubits.
    ///
    /// This operation panics if `q1` and `q2` are the same qubit.
    fn mxx(&mut self, q1: QubitID, q2: QubitID, result_id: ResultID);

    /// Measures the Y⊗Y observable on two qubits.
    ///
    /// This operation panics if `q1` and `q2` are the same qubit.
    fn myy(&mut self, q1: QubitID, q2: QubitID, result_id: ResultID);

    /// Measures the Z⊗Z observable on two qubits.
    ///
    /// This operation panics if `q1` and `q2` are the same qubit.
    fn mzz(&mut self, q1: QubitID, q2: QubitID, result_id: ResultID);

    /// Measures the Z⊗Y observable on qubits |q1⟩⊗|q2⟩.
    ///
    /// This operation panics if `q1` and `q2` are the same qubit.
    fn mzy(&mut self, q1: QubitID, q2: QubitID, result_id: ResultID);

    /// `ResetZ` operation.
    fn resetz(&mut self, target: QubitID);

    /// Move operation. The purpose of this operation is modeling
    /// the noise coming from qubit movement in neutral atom machines.
    fn mov(&mut self, target: QubitID);

    /// Applies a correlated noise intrinsic to `targets`.
    fn correlated_noise_intrinsic(&mut self, intrinsic_id: u32, targets: &[usize]);

    /// Returns a list of the measurements recorded during the simulation.
    fn measurements(&self) -> &[MeasurementResult];

    /// Returns a list of the measurements recorded during the simulation.
    fn take_measurements(&mut self) -> Vec<MeasurementResult>;

    /// Dumps the current state of the simulator in some representation that can be compared
    /// for `PartialEq` up to a global phase. This is meant to be used for testing.
    fn state_dump(&self) -> &Self::StateDumpData;

    /// Measures loss but does not collapse the state. The result is stored in `result_id`.
    fn peek_loss(&mut self, target: QubitID, result_id: ResultID);

    /// Applies loss to `target` with probability `p_loss`.
    fn apply_loss_noise(&mut self, p_loss: f64, target: QubitID);

    /// Applies readout noise to the measurement result with the given `result_id`.
    /// The probabilities of flipping a 0 to a 1 and a 1 to a 0 are given by `p_zero_as_one` and `p_one_as_zero`, respectively.
    fn apply_readout_noise(&mut self, p_zero_as_one: f64, p_one_as_zero: f64, result_id: ResultID);

    /// Writes a boolean value to the result with the given `result_id`.
    fn write_result(&mut self, value: bool, result_id: ResultID);
}

#[cfg(test)]
mod measurement_tests;
#[cfg(test)]
mod tests;
