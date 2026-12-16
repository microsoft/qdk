// Copyright (c) Microsoft Corporation.
// Licensed under the MIT License.

use crate::{
    MeasurementResult, Simulator,
    cpu_full_state_simulator::FullStateSimulator,
    noise_config::{CumulativeNoiseConfig, LossPolicy, NoiseConfig, NoiseTable, encode_pauli},
    seed::Seed,
    stabilizer_simulator::StabilizerSimulator,
};
use std::sync::Arc;

fn check_forced_loss<S: Simulator<Noise = Arc<CumulativeNoiseConfig>>>() {
    let mut simulator = S::new(
        2,
        4,
        Seed::new(0),
        Arc::new(CumulativeNoiseConfig::default()),
    );
    simulator.x(0);
    simulator.x(1);
    simulator.apply_loss_noise(1.0, 1);
    simulator.apply_loss_noise(1.0, 1);
    simulator.x(1);
    simulator.peek_loss(1, 0);
    simulator.mz(1, 1);
    simulator.mz(1, 2);
    simulator.mz(0, 3);

    assert_eq!(
        simulator.measurements(),
        &[
            MeasurementResult::One,
            MeasurementResult::Loss,
            MeasurementResult::Zero,
            MeasurementResult::One,
        ]
    );
}

#[test]
fn forced_loss_resets_only_the_target_and_is_idempotent() {
    check_forced_loss::<StabilizerSimulator>();
    check_forced_loss::<FullStateSimulator>();
}

fn check_forced_loss_on_joint_measurements<S: Simulator<Noise = Arc<CumulativeNoiseConfig>>>() {
    let mut simulator = S::new(
        2,
        3,
        Seed::new(0),
        Arc::new(CumulativeNoiseConfig::default()),
    );
    simulator.x(0);
    simulator.x(1);
    simulator.apply_loss_noise(1.0, 1);
    // A loss on either qubit makes the joint measurement report loss.
    simulator.mzz(0, 1, 0);
    // The lost qubit is reloaded in |0⟩, and the other qubit is left untouched.
    simulator.mz(1, 1);
    simulator.mz(0, 2);

    assert_eq!(
        simulator.measurements(),
        &[
            MeasurementResult::Loss,
            MeasurementResult::Zero,
            MeasurementResult::One,
        ]
    );
}

#[test]
fn test_joint_measurement_reports_loss() {
    check_forced_loss_on_joint_measurements::<StabilizerSimulator>();
    check_forced_loss_on_joint_measurements::<FullStateSimulator>();
}

fn x_fault_table(probability: f64) -> NoiseTable<f64> {
    NoiseTable {
        qubits: 1,
        pauli_strings: vec![encode_pauli("X")],
        probabilities: vec![probability],
        on_loss: LossPolicy::Skip,
    }
}

/// Measures a qubit in `|+⟩` twice, with an X fault after each measurement. The fault after the
/// first measurement must flip the second one with its own probability, whatever the first
/// outcome was.
fn check_measurement_noise_is_independent_of_outcomes<
    S: Simulator<Noise = Arc<CumulativeNoiseConfig>>,
>() {
    const SHOTS: u64 = 2000;
    const P_FAULT: f64 = 0.3;
    let mut config = NoiseConfig::NOISELESS;
    // A tiny chance of noise on H makes both generators draw for it.
    config.h = x_fault_table(1e-9);
    config.mz = x_fault_table(P_FAULT);
    let noise = Arc::new(CumulativeNoiseConfig::from(config));

    // [first outcome][whether the second outcome differs]
    let mut counts = [[0_u32; 2]; 2];
    for seed in 0..SHOTS {
        let mut simulator = S::new(1, 2, Seed::new(seed), noise.clone());
        simulator.h(0);
        simulator.mz(0, 0);
        simulator.mz(0, 1);
        let [first, second] = simulator.measurements() else {
            panic!("expected two measurements");
        };
        counts[usize::from(*first == MeasurementResult::One)][usize::from(first != second)] += 1;
    }

    for (first, [same, flipped]) in counts.into_iter().enumerate() {
        let n = f64::from(same + flipped);
        let rate = f64::from(flipped) / n;
        let tolerance = 5.0 * (P_FAULT * (1.0 - P_FAULT) / n).sqrt();
        assert!(
            (rate - P_FAULT).abs() <= tolerance,
            "after a first outcome of {first}, the fault rate is {rate}, expected {P_FAULT}"
        );
    }
}

#[test]
fn measurement_noise_is_independent_of_outcomes() {
    check_measurement_noise_is_independent_of_outcomes::<StabilizerSimulator>();
    check_measurement_noise_is_independent_of_outcomes::<FullStateSimulator>();
}
