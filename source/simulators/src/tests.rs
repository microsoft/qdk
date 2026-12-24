// Copyright (c) Microsoft Corporation.
// Licensed under the MIT License.

mod swap;

use crate::{
    MeasurementResult, Simulator,
    cpu_full_state_simulator::FullStateSimulator,
    noise_config::CumulativeNoiseConfig,
    seed::{Seed, share_draws},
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

#[test]
fn noise_and_measurement_streams_share_no_draws() {
    for seed in [0, 1, u64::MAX].map(Seed::new) {
        let noise = Arc::new(CumulativeNoiseConfig::default());
        let mut cpu = FullStateSimulator::new(1, 1, seed, noise.clone());
        assert!(!share_draws(cpu.rngs_mut()), "cpu, {seed:?}");
        let mut stabilizer = StabilizerSimulator::new(1, 1, seed, noise.clone());
        assert!(!share_draws(stabilizer.rngs_mut()), "stabilizer, {seed:?}");
        stabilizer.set_seed(seed);
        assert!(
            !share_draws(stabilizer.rngs_mut()),
            "reseeded stabilizer, {seed:?}"
        );
    }
}

const COINS: usize = 64;

fn coins<S: Simulator<Noise = Arc<CumulativeNoiseConfig>>>(
    seed: Seed,
    noise_draws: usize,
) -> Vec<MeasurementResult> {
    let mut simulator = S::new(1, COINS, seed, Arc::new(CumulativeNoiseConfig::default()));
    for result in 0..COINS {
        for _ in 0..noise_draws {
            simulator.apply_readout_noise(0.0, 0.0, result);
        }
        simulator.h(0);
        simulator.mresetz(0, result);
    }
    simulator.take_measurements()
}

fn faults<S: Simulator<Noise = Arc<CumulativeNoiseConfig>>>(
    seed: Seed,
    measurement_draws: usize,
) -> Vec<MeasurementResult> {
    let mut simulator = S::new(
        2,
        COINS + 1,
        seed,
        Arc::new(CumulativeNoiseConfig::default()),
    );
    for result in 0..COINS {
        for _ in 0..measurement_draws {
            simulator.h(1);
            simulator.mresetz(1, COINS);
        }
        simulator.mz(0, result);
        simulator.apply_readout_noise(0.5, 0.5, result);
    }
    let mut measurements = simulator.take_measurements();
    measurements.truncate(COINS);
    measurements
}

fn assert_random(outcomes: &[MeasurementResult]) {
    assert!(
        outcomes.contains(&MeasurementResult::Zero) && outcomes.contains(&MeasurementResult::One),
        "{outcomes:?}"
    );
}

fn check_draws_of_one_kind_do_not_shift_another<
    S: Simulator<Noise = Arc<CumulativeNoiseConfig>>,
>() {
    for seed in (0..4).map(Seed::new) {
        let measured = coins::<S>(seed, 0);
        assert_random(&measured);
        assert_eq!(
            measured,
            coins::<S>(seed, 3),
            "noise draws changed measurements"
        );

        let faulted = faults::<S>(seed, 0);
        assert_random(&faulted);
        assert_eq!(
            faulted,
            faults::<S>(seed, 3),
            "measurements changed noise draws"
        );
    }
}

#[test]
fn draws_of_one_kind_do_not_shift_another() {
    check_draws_of_one_kind_do_not_shift_another::<StabilizerSimulator>();
    check_draws_of_one_kind_do_not_shift_another::<FullStateSimulator>();
}
