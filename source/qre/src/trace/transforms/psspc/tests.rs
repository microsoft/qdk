// Copyright (c) Microsoft Corporation.
// Licensed under the MIT License.

use std::f64::consts::{FRAC_PI_2, FRAC_PI_4, PI};

use crate::instruction_ids::{CX, H, RXX, RYY, RZ, T, T_DAG};
use crate::trace::{
    Trace,
    transforms::{PSSPC, TraceTransform},
};

const NUM_TS_PER_ROTATION: u64 = 20;

/// Applies PSSPC to a two-qubit trace and returns the number of T states, the
/// logical depth, and the base error.
fn psspc_counts(gates: &[(u64, &[u64], &[f64])]) -> (u64, u64, f64) {
    let mut trace = Trace::new(2);
    for &(id, qubits, params) in gates {
        trace.add_operation(id, qubits.to_vec(), params.to_vec());
    }
    let transformed = PSSPC::new(NUM_TS_PER_ROTATION, false)
        .transform(&trace)
        .expect("transform should succeed");
    (
        transformed.get_resource_state_count(T),
        transformed.depth(),
        transformed.base_error(),
    )
}

#[test]
fn pi_over_4_multiples_are_clifford_or_t() {
    for (id, qubits, theta, t_states) in [
        (RZ, &[0][..], FRAC_PI_4, 1),
        (RZ, &[0], -FRAC_PI_4, 1),
        (RXX, &[0, 1], 3.0 * FRAC_PI_4, 1),
        (RZ, &[0], 0.0, 0),
        (RZ, &[0], FRAC_PI_2, 0),
        (RZ, &[0], PI, 0),
        (RYY, &[0, 1], -FRAC_PI_2, 0),
    ] {
        assert_eq!(
            psspc_counts(&[(id, qubits, &[theta])]),
            (t_states, t_states, 0.0),
            "gate {id:#x}, theta {theta}"
        );
    }
}

#[test]
fn other_angles_are_synthesized_rotations() {
    let unknown_angle = psspc_counts(&[(RZ, &[0], &[])]);
    assert_eq!(unknown_angle.0, NUM_TS_PER_ROTATION);
    assert_eq!(unknown_angle.1, 1 + NUM_TS_PER_ROTATION);
    assert!(unknown_angle.2 > 0.0);

    for theta in [0.3, FRAC_PI_4 + 1e-9] {
        assert_eq!(
            psspc_counts(&[(RZ, &[0], &[theta])]),
            unknown_angle,
            "theta {theta}"
        );
    }
}

#[test]
fn pi_over_4_rotations_cost_the_same_as_clifford_t() {
    let rotations = psspc_counts(&[
        (RZ, &[0], &[0.3]),
        (RZ, &[0], &[FRAC_PI_4]),
        (RXX, &[0, 1], &[-FRAC_PI_4]),
        (RZ, &[1], &[0.3]),
    ]);
    let clifford_t = psspc_counts(&[
        (RZ, &[0], &[0.3]),
        (T, &[0], &[]),
        (H, &[0], &[]),
        (H, &[1], &[]),
        (CX, &[1, 0], &[]),
        (T_DAG, &[0], &[]),
        (CX, &[1, 0], &[]),
        (H, &[0], &[]),
        (H, &[1], &[]),
        (RZ, &[1], &[0.3]),
    ]);

    assert_eq!(rotations, clifford_t);
    // 2 T gates, 2 rotations, and 2 rotation layers.
    assert_eq!(rotations.0, 2 + 2 * NUM_TS_PER_ROTATION);
    assert_eq!(rotations.1, 2 + 2 + 2 * NUM_TS_PER_ROTATION);
}
