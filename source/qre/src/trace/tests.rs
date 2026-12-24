// Copyright (c) Microsoft Corporation.
// Licensed under the MIT License.

use std::f64::consts::{FRAC_PI_2, FRAC_PI_4, PI};
use std::sync::{Arc, RwLock};

use rustc_hash::FxHashSet;

use crate::isa::{Encoding, ISA, Instruction, ProvenanceGraph};
use crate::result::ErrorComposition;
use crate::trace::{
    PSSPC, Trace, TraceTransform, estimate_parallel, estimate_with_graph, instruction_ids::*,
};

/// A repeated root from serialized input has the same semantics as a child loop.
#[test]
fn oversized_lru_root_matches_literal_execution() {
    use crate::DynamicMemoryCompute;
    for count in [0, 1, 2, 7, 13] {
        let mut raw = Trace::new(5);
        raw.block.repetitions = count;
        for q in 0..5 {
            raw.add_operation(RZ, vec![q], vec![0.125]);
        }
        raw.add_operation(CCX, vec![2, 3, 0], vec![]);
        let mut flat = Trace::new(5);
        for g in raw.walk_iter() {
            flat.add_operation(g.id(), g.qubits().to_vec(), g.params().to_vec());
        }
        let placement = DynamicMemoryCompute::new(3);
        let mut actual = placement.transform(&raw).expect("root placement");
        let expected = placement.transform(&flat).expect("ordinary placement");
        let walk = |t: &Trace| {
            t.walk_iter()
                .map(|g| (g.id(), g.qubits().to_vec(), g.params().to_vec()))
                .collect::<Vec<_>>()
        };
        assert_eq!(walk(&actual), walk(&expected));
        assert_eq!(actual.memory_qubits(), expected.memory_qubits());
        for dedicated in [false, true] {
            let policy = PSSPC::new(16, dedicated);
            let a = policy.transform(&actual).expect("compressed schedule");
            let b = policy.transform(&expected).expect("flat schedule");
            assert_eq!(a.depth(), b.depth());
            assert_eq!(a.get_resource_states(), b.get_resource_states());
        }
        let before = apply_psspc(&actual);
        actual.add_block(3).add_operation(T, vec![0], vec![]);
        assert_eq!(apply_psspc(&actual).depth(), before.depth() + 3);
    }
}

/// Even a fixed point in serialized input must name an allocated address.
#[test]
fn mapped_fixed_point_must_be_in_bounds() {
    let mut block = super::Block::default();
    let perm = super::Permutation::try_from(vec![(99, 99)]).expect("bijection");
    block
        .operations
        .push(super::Operation::MappedBlockOperation(
            super::Block::default(),
            perm,
        ));
    assert!(block.validate_addresses(2, 4).is_err());
}

#[test]
fn test_trace_iteration() {
    let mut trace = Trace::new(2);
    trace.add_operation(1, vec![0], vec![]);
    trace.add_operation(2, vec![1], vec![]);

    assert_eq!(trace.deep_iter().count(), 2);
}

#[test]
fn test_nested_blocks() {
    let mut trace = Trace::new(3);
    trace.add_operation(1, vec![0], vec![]);
    let block = trace.add_block(2);
    block.add_operation(2, vec![1], vec![]);
    let block = block.add_block(3);
    block.add_operation(3, vec![2], vec![]);
    trace.add_operation(1, vec![0], vec![]);

    let repetitions = trace.deep_iter().map(|(_, rep)| rep).collect::<Vec<_>>();
    assert_eq!(repetitions.len(), 4);
    assert_eq!(repetitions, vec![1, 2, 6, 1]);
}

#[test]
fn test_walk_iter_simple() {
    let mut trace = Trace::new(2);
    trace.add_operation(1, vec![0], vec![]);
    trace.add_operation(2, vec![1], vec![]);

    let ids: Vec<u64> = trace.walk_iter().map(|g| g.id).collect();
    assert_eq!(ids, vec![1, 2]);
}

#[test]
fn test_walk_iter_with_block() {
    let mut trace = Trace::new(2);
    trace.add_operation(1, vec![0], vec![]);
    let block = trace.add_block(3);
    block.add_operation(2, vec![1], vec![]);
    trace.add_operation(3, vec![0], vec![]);

    let ids: Vec<u64> = trace.walk_iter().map(|g| g.id).collect();
    assert_eq!(ids, vec![1, 2, 2, 2, 3]);
}

#[test]
fn test_walk_iter_nested_blocks() {
    let mut trace = Trace::new(3);
    trace.add_operation(1, vec![0], vec![]);
    let block = trace.add_block(2);
    block.add_operation(2, vec![1], vec![]);
    let inner = block.add_block(3);
    inner.add_operation(3, vec![2], vec![]);
    trace.add_operation(4, vec![0], vec![]);

    // Expected: gate 1, then 2x(gate 2, 3x(gate 3)), then gate 4
    // = 1, [2, 3, 3, 3, 2, 3, 3, 3], 4
    let ids: Vec<u64> = trace.walk_iter().map(|g| g.id).collect();
    assert_eq!(ids, vec![1, 2, 3, 3, 3, 2, 3, 3, 3, 4]);
}

#[test]
fn test_walk_iter_skips_zero_repetitions() {
    let mut trace = Trace::new(1);
    trace.add_block(0).add_operation(H, vec![0], vec![]);
    let outer = trace.add_block(2);
    outer.add_block(0);
    outer
        .add_block(0)
        .add_block(3)
        .add_operation(H, vec![0], vec![]);
    outer.add_operation(T, vec![0], vec![]);
    trace.add_operation(H, vec![0], vec![]);

    let mut gates = trace.walk_iter().map(|g| g.id);
    assert_eq!(gates.next(), Some(T));
    assert_eq!(gates.next(), Some(T));
    assert_eq!(gates.next(), Some(H));
    assert_eq!(gates.next(), None);
}

#[test]
fn test_walk_iter_count_matches_deep_iter() {
    let mut trace = Trace::new(3);
    trace.add_operation(1, vec![0], vec![]);
    let block = trace.add_block(2);
    block.add_operation(2, vec![1], vec![]);
    let inner = block.add_block(3);
    inner.add_operation(3, vec![2], vec![]);
    trace.add_operation(4, vec![0], vec![]);

    let walk_count = trace.walk_iter().count();
    let deep_count: u64 = trace.deep_iter().map(|(_, m)| m).sum();
    assert_eq!(walk_count as u64, deep_count);
}

#[test]
fn test_depth_simple() {
    let mut trace = Trace::new(2);
    trace.add_operation(1, vec![0], vec![]);
    trace.add_operation(2, vec![1], vec![]);

    // Operations are parallel
    assert_eq!(trace.depth(), 1);

    trace.add_operation(3, vec![0], vec![]);
    // Operation on qubit 0 is sequential to first one
    assert_eq!(trace.depth(), 2);
}

#[test]
fn test_depth_with_blocks() {
    let mut trace = Trace::new(2);
    trace.add_operation(1, vec![0], vec![]); // Depth 1 on q0

    let block = trace.add_block(2);
    block.add_operation(2, vec![1], vec![]); // Depth 1 on q1 * 2 reps = 2

    // Block acts as barrier *only on qubits it touches*.
    // q1 is touched. q0 is not.
    // q0 stays at depth 1.
    // q1 ends at depth 2.

    trace.add_operation(3, vec![0], vec![]);
    // Next op starts at depth 1 (after op 1). Ends at 2.

    assert_eq!(trace.depth(), 2);
}

#[test]
fn test_depth_parallel_blocks() {
    let mut trace = Trace::new(4);

    let block1 = trace.add_block(1);
    block1.add_operation(1, vec![0], vec![]); // q0: 1

    let block2 = trace.add_block(1);
    block2.add_operation(2, vec![1], vec![]); // q1: 1

    // Blocks are parallel
    assert_eq!(trace.depth(), 1);

    trace.add_operation(3, vec![0, 1], vec![]);
    // Dependent on q0 (1) and q1 (1). Start at 1. End at 2.

    assert_eq!(trace.depth(), 2);
}

#[test]
fn test_depth_entangled() {
    let mut trace = Trace::new(2);
    trace.add_operation(1, vec![0], vec![]); // q0: 1
    trace.add_operation(2, vec![1], vec![]); // q1: 1

    trace.add_operation(3, vec![0, 1], vec![]); // q0, q1 synced at 1 -> end at 2

    assert_eq!(trace.depth(), 2);

    trace.add_operation(4, vec![0], vec![]); // q0: 3
    assert_eq!(trace.depth(), 3);
}

#[test]
fn psspc_rejects_overflow() {
    let mut nested = Trace::new(1);
    nested
        .add_block(1 << 32)
        .add_block(1 << 32)
        .add_operation(T, vec![0], vec![]);
    let mut rotations = Trace::new(1);
    rotations
        .add_block(1 << 60)
        .add_operation(RZ, vec![0], vec![0.25]);
    let mut parallel = Trace::new(2);
    let body = parallel.add_block(1 << 59);
    for q in 0..2 {
        body.add_operation(RZ, vec![q], vec![0.25]);
    }
    let mut inherited = Trace::new(1);
    inherited.increment_resource_state(T, u64::MAX);
    inherited.add_operation(T, vec![0], vec![]);
    let mut siblings = Trace::new(1);
    siblings
        .add_block(u64::MAX)
        .add_operation(T, vec![0], vec![]);
    siblings.add_operation(T, vec![0], vec![]);
    for trace in [nested, rotations, parallel, inherited, siblings] {
        assert!(matches!(
            PSSPC::new(16, false).transform(&trace),
            Err(crate::Error::TraceOverflow)
        ));
    }
}

#[test]
fn psspc_accepts_maximum_count_and_empty_nested_blocks() {
    let mut trace = Trace::new(1);
    trace.add_block(1 << 32).add_block(1 << 32);
    trace.add_block(u64::MAX).add_operation(T, vec![0], vec![]);
    let layout = apply_psspc(&trace);
    assert_eq!(layout.get_resource_state_count(T), u64::MAX);
    assert_eq!(layout.depth(), u64::MAX);
}

#[test]
fn test_psspc_transform() {
    let mut trace = Trace::new(3);

    trace.add_operation(T, vec![0], vec![]);
    trace.add_operation(CCX, vec![0, 1, 2], vec![]);
    trace.add_operation(RZ, vec![0], vec![0.1]);
    trace.add_operation(CX, vec![0, 1], vec![]);
    trace.add_operation(RZ, vec![1], vec![0.2]);
    trace.add_operation(MEAS_Z, vec![0], vec![]);

    // Configure PSSPC with 20 T states per rotation, include CCX magic states
    let psspc = PSSPC::new(20, true);

    let transformed = psspc.transform(&trace).expect("Transformation failed");

    assert_eq!(transformed.compute_qubits(), 12);
    assert_eq!(transformed.depth(), 47);

    assert_eq!(transformed.get_resource_state_count(T), 41);
    assert_eq!(transformed.get_resource_state_count(CCX), 1);

    assert!(transformed.base_error() > 0.0);
    // Error is roughly 5e-9 for 20 Ts
    assert!(transformed.base_error() < 1e-8);
}

fn apply_psspc(trace: &Trace) -> Trace {
    PSSPC::new(16, false)
        .transform(trace)
        .expect("PSSPC transformation should succeed")
}

/// A rotation on the target must precede a later rotation on either control.
#[test]
fn psspc_ccx_propagates_rotation_depth_with_either_factory_policy() {
    for control in [0, 1] {
        let mut trace = Trace::new(3);
        trace.add_operation(RZ, vec![2], vec![0.3]);
        trace.add_operation(CCX, vec![0, 1, 2], vec![]);
        trace.add_operation(RX, vec![control], vec![0.2]);

        // Each rotation needs ten T states. The CCX requires either
        // four additional T states or one dedicated CCX state.
        for (ccx_factory, ts, ccxs) in [(false, 24, 0), (true, 20, 1)] {
            let result = PSSPC::new(10, ccx_factory)
                .transform(&trace)
                .expect("PSSPC transformation should succeed");
            // Two rotations, three CCX measurements, and two synthesis layers.
            assert_eq!(result.depth(), 2 + 3 + 2 * 10);
            assert_eq!(result.get_resource_state_count(T), ts);
            assert_eq!(result.get_resource_state_count(CCX), ccxs);
        }
    }
}

/// Preserve cost-only logical counts without accepting arbitrary out-of-range operands.
#[test]
fn psspc_narrow_ccx_placeholder_is_cost_only() {
    for n in [1, 2] {
        let mut trace = Trace::new(2);
        trace.add_operation(RX, vec![0], vec![0.3]);
        trace.add_block(n).add_operation(CCX, vec![0, 1, 2], vec![]);
        trace.add_operation(RY, vec![1], vec![0.2]);
        assert_eq!(apply_psspc(&trace).depth(), 18 + 3 * n);
        trace.add_operation(CCX, vec![0, 1, 3], vec![]);
        assert!(matches!(
            PSSPC::new(16, false).transform(&trace),
            Err(crate::Error::InvalidTraceQubit { qubit: 3, width: 2 })
        ));
    }
}

/// Only executed gates on the dependency path separate rotation layers.
#[test]
fn psspc_ccx_like_dependencies_are_local_to_executed_operands() {
    for gate in [CCX, CCY, CCZ, CSWAP, AND, AND_DAG] {
        // At 16 T states per rotation, the two rotations cost 2 + 2*16
        // on connected wires or 2 + 16 on disjoint wires. Only an executed
        // gate adds three measurements; a skipped block also leaves wires independent.
        for (repetitions, wire, depth) in [(1, 2, 37), (1, 3, 21), (0, 2, 18)] {
            let mut trace = Trace::new(4);
            trace.add_operation(RX, vec![0], vec![0.3]);
            trace
                .add_block(repetitions)
                .add_operation(gate, vec![0, 1, 2], vec![]);
            trace.add_operation(RY, vec![wire], vec![0.2]);

            assert_eq!(apply_psspc(&trace).depth(), depth, "gate {gate}");
        }
    }
}

#[test]
fn psspc_pi_over_four_matches_t_with_parallel_rotations() {
    let transform = |gate, params| {
        let mut trace = Trace::new(2);
        trace.add_operation(RZ, vec![0], vec![0.3]);
        trace.add_operation(gate, vec![1], params);
        trace.add_operation(RX, vec![1], vec![0.7]);
        apply_psspc(&trace)
    };

    let explicit = transform(T, vec![]);
    let rotated = transform(RZ, vec![FRAC_PI_4]);
    assert_eq!(rotated.get_resource_state_count(T), 33);
    assert_eq!(
        rotated.get_resource_states(),
        explicit.get_resource_states()
    );
    assert_eq!(rotated.depth(), explicit.depth());
    assert!((rotated.base_error() - explicit.base_error()).abs() < f64::EPSILON);
}

#[test]
fn psspc_clifford_rotations_need_no_synthesis() {
    let mut trace = Trace::new(2);
    trace.add_operation(RX, vec![0], vec![FRAC_PI_2]);
    trace.add_operation(RY, vec![1], vec![-PI]);
    trace.add_operation(RZZ, vec![0, 1], vec![3.0 * FRAC_PI_2]);

    let result = apply_psspc(&trace);
    assert_eq!(result.get_resource_state_count(T), 0);
    assert_eq!(result.depth(), 0);
    assert!(result.base_error().abs() < f64::EPSILON);
}

#[test]
fn psspc_odd_pi_over_four_multiples_each_cost_one_t() {
    for multiple in [-9.0, -3.0, 5.0, 11.0] {
        let mut trace = Trace::new(2);
        trace.add_operation(RYY, vec![0, 1], vec![multiple * FRAC_PI_4]);

        let result = apply_psspc(&trace);
        assert_eq!(result.get_resource_state_count(T), 1);
        assert_eq!(result.depth(), 1);
        assert!(result.base_error().abs() < f64::EPSILON);
    }
}

#[test]
fn psspc_near_pi_over_four_still_requires_synthesis() {
    for offset in [-1e-10, 1e-10] {
        let mut trace = Trace::new(1);
        trace.add_operation(RZ, vec![0], vec![FRAC_PI_4 + offset]);

        let result = apply_psspc(&trace);
        assert_eq!(result.get_resource_state_count(T), 16);
        assert!(result.base_error() > 0.0);
    }
}

#[test]
fn psspc_repeated_dependency_matches_explicit_depth() {
    for n in [100, 2, 1_000_000_000_000] {
        let mut trace = Trace::new(2);
        let body = trace.add_block(n);
        body.add_operation(RZ, vec![0], vec![0.3]);
        body.add_operation(CX, vec![0, 1], vec![]);
        body.add_operation(RZ, vec![1], vec![0.3]);
        let result = apply_psspc(&trace);
        assert_eq!(result.get_resource_state_count(T), 32 * n);
        // The last rotation and the first of the next iteration can run in parallel.
        assert_eq!(result.depth(), 2 * n + 16 * (n + 1));
    }
}

#[test]
fn psspc_shift_can_differ_between_independent_groups() {
    let mut trace = Trace::new(4);
    let n = 1_000_000_000_000;
    let body = trace.add_block(n).add_block(1);
    body.add_operation(RZ, vec![0], vec![0.3]);
    body.add_operation(CX, vec![0, 1], vec![]);
    body.add_operation(RZ, vec![1], vec![0.3]);
    body.add_operation(H, vec![2], vec![]);
    body.add_block(0).add_operation(CX, vec![1, 2], vec![]);
    body.add_operation(RZ, vec![3], vec![0.3]);
    body.add_operation(RZ, vec![3], vec![0.3]);
    let layout = apply_psspc(&trace);
    assert_eq!(layout.depth(), 4 * n + 16 * 2 * n);
    assert_eq!(layout.get_resource_state_count(T), 64 * n);
}

#[test]
fn psspc_large_inner_loop_preserves_dependencies_and_counts() {
    let mut trace = Trace::new(2);
    let outer = trace.add_block(3);
    let n = 1_000_000_000_000;
    outer.add_block(n).add_operation(RZ, vec![0], vec![0.3]);
    outer.add_operation(CX, vec![0, 1], vec![]);
    outer.add_operation(RZ, vec![1], vec![0.3]);
    let layout = apply_psspc(&trace);
    assert_eq!(layout.depth(), 3 * (n + 1) + 16 * (3 * n + 1));
    assert_eq!(layout.get_resource_state_count(T), 48 * (n + 1));
}

#[test]
fn psspc_empty_inner_loops_do_not_expand_or_charge_gates() {
    let mut trace = Trace::new(1);
    let outer = trace.add_block(9);
    outer.add_block(u64::MAX).add_block(u64::MAX);
    outer.add_block(0).add_operation(T, vec![0], vec![]);
    outer.add_block(3).add_operation(T, vec![0], vec![]);
    let layout = apply_psspc(&trace);
    assert_eq!(layout.depth(), 27);
    assert_eq!(layout.get_resource_state_count(T), 27);
}

#[test]
fn psspc_shift_must_propagate_across_the_whole_block() {
    let mut trace = Trace::new(4);
    let body = trace.add_block(7);
    for q in (1..4).rev() {
        body.add_operation(CX, vec![q - 1, q], vec![]);
    }
    body.add_operation(RZ, vec![0], vec![0.3]);
    // The first rotation reaches q3 only on the fourth pass.
    trace.add_block(10).add_operation(RZ, vec![3], vec![0.3]);
    let layout = apply_psspc(&trace);
    assert_eq!(layout.depth(), 17 + 16 * (4 + 10));
    assert_eq!(layout.get_resource_state_count(T), 17 * 16);
}

#[test]
fn psspc_skipped_dependency_does_not_synchronize_qubits() {
    let mut trace = Trace::new(2);
    trace.add_operation(RZ, vec![0], vec![0.3]);
    trace.add_block(0).add_operation(CX, vec![0, 1], vec![]);
    trace.add_operation(RZ, vec![1], vec![0.3]);
    assert_eq!(apply_psspc(&trace).depth(), 18);
}

#[test]
fn psspc_root_repetitions_match_child_blocks() {
    for n in [0, 1, 2, 7] {
        let mut root = Trace::new(2);
        root.root_block_mut().repetitions = n;
        let mut child = Trace::new(2);
        for body in [root.root_block_mut(), child.add_block(n)] {
            body.add_operation(T, vec![0], vec![]);
            body.add_operation(RZ, vec![0], vec![0.3]);
            body.add_operation(CX, vec![0, 1], vec![]);
            body.add_operation(RZ, vec![1], vec![0.3]);
        }
        assert_eq!(root.num_gates(), root.walk_iter().count() as u64);
        assert_eq!(root.gate_counts(), child.gate_counts());
        let layout = apply_psspc(&root);
        let expected = apply_psspc(&child);
        assert_eq!(layout.get_resource_state_count(T), 33 * n);
        assert_eq!(layout.depth(), expected.depth());
    }
}

#[test]
fn psspc_rejects_unrepresentable_layout_width() {
    for (compute, memory) in [(1 << 63, 0), (1, u64::MAX - 1)] {
        let mut trace = Trace::new(compute);
        trace.set_memory_qubits(memory);
        trace.add_block(2).add_operation(T, vec![0], vec![]);
        assert!(matches!(
            PSSPC::new(16, false).transform(&trace),
            Err(crate::Error::TraceOverflow)
        ));
    }
}

#[test]
fn psspc_checks_executed_operands_with_and_without_repetition() {
    for n in [1, 2] {
        for (id, qubits, params) in [
            (RZ, vec![1], vec![0.3]),
            (CX, vec![0, 1], vec![]),
            (RZZ, vec![0, 1], vec![FRAC_PI_4]),
        ] {
            let mut trace = Trace::new(1);
            trace.add_block(n).add_operation(id, qubits, params);
            assert!(matches!(
                PSSPC::new(16, false).transform(&trace),
                Err(crate::Error::InvalidTraceQubit { qubit: 1, width: 1 })
            ));
        }
    }
    let mut trace = Trace::new(1);
    trace.add_block(0).add_operation(RZ, vec![1], vec![0.3]);
    trace.add_operation(T, vec![0], vec![]);
    assert_eq!(apply_psspc(&trace).depth(), 1);
}

#[test]
fn psspc_cost_only_gates_ignore_placeholder_ids() {
    for n in [1, 2] {
        let mut trace = Trace::new(1);
        let body = trace.add_block(n);
        body.add_operation(CCX, vec![0, 1, 2], vec![]);
        body.add_operation(T, vec![8], vec![]);
        body.add_operation(MEAS_Z, vec![9], vec![]);
        let layout = apply_psspc(&trace);
        assert_eq!(layout.depth(), 5 * n);
        assert_eq!(layout.get_resource_state_count(T), 5 * n);
    }
}

#[test]
fn psspc_alternating_shifts_require_exact_composition() {
    // The connected qubits alternate between shifts (2, 1, 2) and (1, 2, 1).
    // No number of probe iterations can establish a uniform shift.
    for n in [1_000_000_000_000_u64, 1_000_000_000_001] {
        let mut trace = Trace::new(3);
        let body = trace.add_block(n);
        body.add_operation(RZ, vec![0], vec![0.3]);
        body.add_operation(RZ, vec![1], vec![0.3]);
        body.add_operation(CX, vec![1, 2], vec![]);
        body.add_operation(RZ, vec![2], vec![0.3]);
        body.add_operation(CX, vec![0, 1], vec![]);
        body.add_operation(CX, vec![2, 0], vec![]);
        let result = apply_psspc(&trace);
        assert_eq!(result.depth(), 3 * n + 16 * (3 * n).div_ceil(2));
        assert_eq!(result.get_resource_state_count(T), 48 * n);
    }
}

/// Native counts are shared across policies, not across edits to the underlying trace.
#[test]
fn psspc_reuses_finalized_native_schedule_until_mutation() {
    use crate::TraceBuilder;
    use qsc::{Backend, interpret::Value};

    let mut builder = TraceBuilder::default();
    let store = qsc::fir::PackageStore::default();
    builder
        .custom_intrinsic("BeginRepeatEstimatesInternal", Value::Int(7), &store)
        .expect("repeat intrinsic")
        .expect("begin");
    let [a, b, c] = std::array::from_fn(|_| builder.qubit_allocate().expect("allocate"));
    builder.rz(0.3, c).expect("rotation");
    builder.ccx(a, b, c).expect("synchronize");
    for q in [a, c, b] {
        builder.qubit_release(q).expect("release");
    }
    builder
        .custom_intrinsic("EndRepeatEstimatesInternal", Value::Int(0), &store)
        .expect("repeat intrinsic")
        .expect("end");
    let mut trace = builder.into_trace();
    let cache = trace.mapped_counts.as_ref().expect("native mapped trace");
    assert!(cache.get().is_none());
    check_psspc_unrolled(&trace, true);
    assert!(matches!(cache.get(), Some(Ok(_))));
    let policy = PSSPC::new(12, false);
    let before = policy.transform(&trace).expect("second policy");
    assert_eq!(before.get_resource_state_count(T), 7 * (12 + 4));
    let mut narrowed = trace.clone();
    narrowed.set_compute_qubits(2);
    assert!(matches!(
        policy.transform(&narrowed),
        Err(crate::Error::InvalidTraceQubit { .. })
    ));
    trace.root_block_mut().add_operation(T, vec![0], vec![]);
    let after = policy.transform(&trace).expect("after edit");
    assert_eq!(after.depth(), before.depth() + 1);
    assert_eq!(after.get_resource_state_count(T), 7 * (12 + 4) + 1);
}

/// A builder can finish without expanding the gate count, but synthesis must still check it.
#[test]
fn cached_schedule_checks_total_gate_overflow() {
    let mut trace = Trace::new(2);
    let mut body = super::Block::default();
    body.add_operation(H, vec![0], vec![]);
    body.add_operation(H, vec![1], vec![]);
    let swap = super::Permutation::try_from(vec![(0, 1), (1, 0)]).expect("swap");
    trace.block.add_repeat(body, 1 << 63, Some(swap));
    let trace = trace.finish_build(2, true);
    for cost in [12, 22] {
        assert!(matches!(
            PSSPC::new(cost, false).transform(&trace),
            Err(crate::Error::TraceOverflow)
        ));
    }
}

/// A single moving rotation has no constant per-wire shift; the suffix observes the final label.
#[test]
fn psspc_mapped_idle_slots_and_unequal_incoming_depths() {
    for n in [2, 3, 4, 7, 31] {
        for suffix in 0..3 {
            let mut trace = Trace::new(3);
            for _ in 0..5 {
                trace.add_operation(RX, vec![1], vec![0.25]);
            }
            let mut body = super::Block::default();
            body.add_operation(RZ, vec![0], vec![0.3]);
            let cycle = super::Permutation::try_from(vec![(0, 1), (1, 2), (2, 0)]).expect("cycle");
            trace.block.add_repeat(body, n, Some(cycle));
            for _ in 0..8 {
                trace.add_operation(RY, vec![suffix], vec![0.2]);
            }
            check_psspc_unrolled(&trace, false);
        }
    }
}

/// Unequal clocks on a dormant cycle must not prevent a stable active group from skipping.
#[test]
fn mapped_shift_ignores_dormant_cycles() {
    let mut trace = Trace::new(5);
    trace.add_operation(RZ, vec![3], vec![0.3]);
    let mut body = super::Block::default();
    body.add_operation(CCX, vec![0, 1, 2], vec![]);
    body.add_operation(RZ, vec![0], vec![0.3]);
    let cycles = super::Permutation::try_from(vec![(0, 1), (1, 2), (2, 0), (3, 4), (4, 3)])
        .expect("two disjoint cycles");
    trace.block.add_repeat(body, 101, Some(cycles));
    for _ in 0..102 {
        trace.add_operation(RZ, vec![3], vec![0.3]);
    }
    let mut probes = 0;
    let depth = trace
        .block
        .mapped_depth(&mut |g, mult| {
            if mult == 0 {
                probes += 1;
            }
            Ok(Some(u64::from(g.id() == RZ)))
        })
        .expect("mapped depth");
    assert_eq!(depth, 103);
    assert!(
        (1..=6).contains(&probes),
        "unexpected probe count: {probes}"
    );
    check_psspc_unrolled(&trace, false);
}

/// A permuted group may advance independently of a faster fixed wire.
#[test]
fn mapped_shift_skips_stable_iterations_and_restores_labels() {
    let mut trace = Trace::new(4);
    let mut body = super::Block::default();
    body.add_operation(CCX, vec![0, 1, 2], vec![]);
    body.add_operation(RZ, vec![0], vec![0.3]);
    for _ in 0..2 {
        body.add_operation(RZ, vec![3], vec![0.3]);
    }
    let cycle = super::Permutation::try_from(vec![(0, 1), (1, 2), (2, 0)]).expect("cycle");
    let n = 1_000_000_000_000;
    trace.block.add_repeat(body, n, Some(cycle));
    trace.add_operation(RY, vec![0], vec![0.2]);
    let mut probes = 0;
    let depth = trace
        .block
        .mapped_depth(&mut |g, mult| {
            if mult == 0 {
                probes += 1;
            }
            Ok(Some(u64::from(g.id() != CCX && g.qubits() != [3])))
        })
        .expect("mapped depth");
    assert_eq!(depth, n + 1);
    assert!((1..=12).contains(&probes));
    assert_eq!(
        apply_psspc(&trace).get_resource_state_count(T),
        16 * (3 * n + 1) + 4 * n
    );
}

#[test]
fn psspc_mixed_repetitions_match_unrolled() {
    use rand::{RngExt, SeedableRng, rngs::StdRng};

    let mut rng = StdRng::seed_from_u64(4492);
    for case in 0..64 {
        let mut trace = Trace::new(5);
        trace.add_operation(RZ, vec![0], vec![0.3]);
        for _ in 0..2 {
            let outer = trace.add_block(rng.random_range(2..=9));
            let inner = outer.add_block(rng.random_range(1..=5));
            for _ in 0..8 {
                let a = rng.random_range(0..5);
                let b = (a + rng.random_range(1..5)) % 5;
                match rng.random_range(0..5) {
                    0 => inner.add_operation(RZ, vec![a], vec![0.3]),
                    1 => inner.add_operation(RXX, vec![a, b], vec![FRAC_PI_4]),
                    2 => inner.add_operation(CCX, vec![0, 1, 2], vec![]),
                    _ => inner.add_operation(CX, vec![a, b], vec![]),
                }
            }
            outer.add_operation(RY, vec![rng.random_range(0..5)], vec![0.2]);
        }
        trace.add_operation(RZ, vec![4], vec![0.3]);
        check_psspc_unrolled(&trace, case % 2 == 0);
    }
}

#[test]
fn psspc_skipped_blocks_do_not_synchronize_rotations() {
    for (repetitions, nested, expected_depth) in [(0, false, 18), (0, true, 18), (1, false, 34)] {
        let mut trace = Trace::new(2);
        trace.add_operation(RZ, vec![0], vec![0.3]);
        let block = trace.add_block(repetitions);
        if nested {
            block.add_block(3).add_operation(RZZ, vec![0, 1], vec![0.2]);
        } else {
            block.add_operation(CX, vec![0, 1], vec![]);
        }
        trace.add_operation(RZ, vec![1], vec![0.3]);

        let result = apply_psspc(&trace);
        assert_eq!(result.get_resource_state_count(T), 32);
        // Only an executed CNOT forces the rotations into separate layers.
        assert_eq!(result.depth(), expected_depth);
    }
}

#[test]
fn psspc_nested_dependencies_match_unrolled() {
    let mut trace = Trace::new(4);
    trace.add_operation(RZ, vec![1], vec![0.3]);
    let outer = trace.add_block(5);
    outer.add_operation(RX, vec![0], vec![0.3]);
    let inner = outer.add_block(7);
    inner.add_operation(RY, vec![1], vec![0.2]);
    inner.add_operation(CX, vec![2, 1], vec![]);
    inner.add_operation(RY, vec![2], vec![0.2]);
    inner.add_operation(RZZ, vec![0, 1], vec![FRAC_PI_4]);
    outer.add_operation(RY, vec![1], vec![0.3]);
    trace.add_operation(CX, vec![0, 3], vec![]);
    trace.add_operation(RZ, vec![3], vec![0.3]);
    check_psspc_unrolled(&trace, false);
}

fn check_psspc_unrolled(trace: &Trace, ccx_magic_states: bool) {
    let mut flat = Trace::new(trace.compute_qubits());
    for gate in trace.walk_iter() {
        flat.add_operation(gate.id(), gate.qubits().to_vec(), gate.params().to_vec());
    }
    let model = PSSPC::new(16, ccx_magic_states);
    let expected = model.transform(&flat).expect("unrolled estimate");
    let actual = model.transform(trace).expect("compact estimate");
    assert_eq!(actual.get_resource_states(), expected.get_resource_states());
    assert_eq!(
        actual.base_error().to_bits(),
        expected.base_error().to_bits()
    );
    assert_eq!(actual.depth(), expected.depth());
}

#[test]
fn psspc_repeated_pi_over_four_counts_one_t_per_iteration() {
    let mut trace = Trace::new(2);
    trace
        .add_block(7)
        .add_operation(RXX, vec![0, 1], vec![FRAC_PI_4]);

    let result = apply_psspc(&trace);
    assert_eq!(result.get_resource_state_count(T), 7);
    assert_eq!(result.depth(), 7);
    assert!(result.base_error().abs() < f64::EPSILON);
}

#[test]
fn test_lattice_surgery_transform() {
    use crate::trace::LatticeSurgery;

    let mut trace = Trace::new(3);

    trace.add_operation(T, vec![0], vec![]);
    trace.add_operation(CX, vec![1, 2], vec![]);
    trace.add_operation(T, vec![0], vec![]);

    assert_eq!(trace.depth(), 2);

    let ls = LatticeSurgery::default();
    let transformed = ls.transform(&trace).expect("Transformation failed");

    assert_eq!(transformed.compute_qubits(), 3);
    assert_eq!(transformed.depth(), 2);

    // Check that we have a LATTICE_SURGERY operation
    // TraceIterator visits the operation definition once, but with a multiplier.
    let ls_ops: Vec<_> = transformed
        .deep_iter()
        .filter(|(gate, _)| gate.id == LATTICE_SURGERY)
        .collect();

    assert_eq!(ls_ops.len(), 1);

    let (gate, mult) = ls_ops[0];
    assert_eq!(gate.id, LATTICE_SURGERY);
    assert_eq!(mult, 2); // Multiplier should carry the repetition count (depth)
}

#[test]
fn test_estimate_simple() {
    let mut trace = Trace::new(1);
    trace.add_operation(T, vec![0], vec![]);

    // Create ISA
    let mut isa = ISA::new();
    isa.add_instruction(Instruction::fixed_arity(
        T,
        Encoding::Logical,
        1,        // arity
        100,      // time
        Some(50), // space
        None,     // length (defaults to arity)
        0.001,    // error_rate
    ));

    let result = trace
        .estimate(&isa, None, ErrorComposition::UnionBound)
        .expect("Estimation failed");

    assert!((result.error() - 0.001).abs() <= f64::EPSILON);
    assert_eq!(result.runtime(), 100);
    assert_eq!(result.qubits(), 50);
}

#[test]
fn estimate_parallel_propagates_errors() {
    let mut trace = Trace::new(1);
    trace.add_operation(T, vec![0], vec![]);

    let isa = ISA::new();
    let collection = estimate_parallel(
        &[&trace],
        &[&isa],
        None,
        false,
        ErrorComposition::UnionBound,
    );

    assert_eq!(collection.total_jobs(), 1);
    assert_eq!(collection.successful_estimates(), 0);
    assert_eq!(collection.errors().len(), 1);
    assert!(collection.errors()[0].contains("not present in ISA"));
    assert_eq!(
        collection.missing_instruction_ids(),
        &FxHashSet::from_iter([T])
    );
    assert_eq!(collection.maximum_error_exceeded(), 0);
}

#[test]
fn estimate_parallel_records_exact_error_without_cutoff() {
    let mut trace = Trace::new(1);
    trace.add_operation(T, vec![0], vec![]);
    trace.add_operation(T, vec![0], vec![]);

    let mut isa = ISA::new();
    isa.add_instruction(Instruction::fixed_arity(
        T,
        Encoding::Logical,
        1,
        1,
        Some(1),
        None,
        0.1,
    ));

    let collection = estimate_parallel(
        &[&trace],
        &[&isa],
        Some(0.05),
        false,
        ErrorComposition::UnionBound,
    );

    assert_eq!(collection.successful_estimates(), 0);
    assert_eq!(collection.maximum_error_exceeded(), 1);
    assert_eq!(collection.minimum_error_for_success(), Some(0.2));
}

#[test]
fn estimate_with_graph_reports_base_error_over_budget() {
    let mut trace1 = Trace::new(1);
    trace1.increment_base_error(0.3);
    let mut trace2 = Trace::new(1);
    trace2.increment_base_error(0.2);
    let graph = Arc::new(RwLock::new(ProvenanceGraph::new()));

    let collection = estimate_with_graph(
        &[&trace1, &trace2],
        &graph,
        Some(0.1),
        false,
        ErrorComposition::UnionBound,
    );

    assert_eq!(collection.total_jobs(), 0);
    assert_eq!(collection.successful_estimates(), 0);
    assert_eq!(collection.errors().len(), 1);
    assert!(collection.errors()[0].contains("0.2 > 0.1"));
    assert_eq!(collection.minimum_error_for_success(), Some(0.2));
}

#[test]
fn estimate_with_graph_reports_missing_instruction_ids() {
    let mut trace = Trace::new(1);
    trace.add_operation(T, vec![0], vec![]);
    let graph = Arc::new(RwLock::new(ProvenanceGraph::new()));

    let collection =
        estimate_with_graph(&[&trace], &graph, None, false, ErrorComposition::UnionBound);

    assert_eq!(collection.total_jobs(), 0);
    assert_eq!(
        collection.missing_instruction_ids(),
        &FxHashSet::from_iter([T])
    );
}

#[test]
fn estimate_with_graph_reports_missing_encoding_instead_of_error_budget_exceeded() {
    let mut trace = Trace::new(1);
    trace.add_operation(T, vec![0], vec![]);

    let mut isa = ISA::new();
    isa.add_instruction(Instruction::fixed_arity(
        T,
        Encoding::Physical,
        1,
        1,
        Some(1),
        None,
        0.0,
    ));
    let graph = Arc::clone(isa.graph());
    graph
        .write()
        .expect("Graph lock poisoned")
        .build_pareto_index();

    let collection =
        estimate_with_graph(&[&trace], &graph, None, false, ErrorComposition::UnionBound);

    assert_eq!(collection.total_jobs(), 0);
    assert_eq!(collection.maximum_error_exceeded(), 0);
    assert_eq!(
        collection.missing_instruction_ids(),
        &FxHashSet::from_iter([T])
    );
}

#[test]
fn estimate_with_graph_records_exact_error_without_cutoff() {
    let mut trace = Trace::new(1);
    trace.add_operation(T, vec![0], vec![]);

    let mut isa = ISA::new();
    isa.add_instruction(Instruction::fixed_arity(
        T,
        Encoding::Logical,
        1,
        1,
        Some(1),
        None,
        0.1,
    ));
    let graph = Arc::clone(isa.graph());
    graph
        .write()
        .expect("Graph lock poisoned")
        .build_pareto_index();

    let collection = estimate_with_graph(
        &[&trace],
        &graph,
        Some(0.05),
        false,
        ErrorComposition::UnionBound,
    );

    assert_eq!(collection.total_jobs(), 0);
    assert_eq!(collection.successful_estimates(), 0);
    assert_eq!(collection.maximum_error_exceeded(), 1);
    assert_eq!(collection.minimum_error_for_success(), Some(0.1));
}

#[test]
fn estimate_with_graph_ignores_base_error_for_some_traces() {
    let mut rejected_trace = Trace::new(1);
    rejected_trace.increment_base_error(0.2);
    let valid_trace = Trace::new(1);
    let graph = Arc::new(RwLock::new(ProvenanceGraph::new()));

    let collection = estimate_with_graph(
        &[&rejected_trace, &valid_trace],
        &graph,
        Some(0.1),
        false,
        ErrorComposition::UnionBound,
    );

    assert_eq!(collection.total_jobs(), 1);
    assert_eq!(collection.successful_estimates(), 1);
    assert_eq!(collection.errors().len(), 0);
}

#[test]
fn test_estimate_product_composition() {
    // Ten T gates, each with error rate 0.1. Under the union bound the total
    // error is the sum (1.0), while under product composition it is
    // 1 - (1 - 0.1)^10.
    let mut trace = Trace::new(1);
    for _ in 0..10 {
        trace.add_operation(T, vec![0], vec![]);
    }

    let mut isa = ISA::new();
    isa.add_instruction(Instruction::fixed_arity(
        T,
        Encoding::Logical,
        1,        // arity
        100,      // time
        Some(50), // space
        None,     // length (defaults to arity)
        0.1,      // error_rate
    ));

    let union = trace
        .estimate(&isa, None, ErrorComposition::UnionBound)
        .expect("Estimation failed");
    assert!((union.error() - 1.0).abs() <= 1e-9);

    let product = trace
        .estimate(&isa, None, ErrorComposition::Product)
        .expect("Estimation failed");
    let expected = 1.0 - 0.9_f64.powi(10);
    assert!((product.error() - expected).abs() <= 1e-9);
}

#[test]
fn test_estimate_with_factory() {
    let mut trace = Trace::new(1);
    // Algorithm needs 1000 T states
    trace.increment_resource_state(T, 1000);

    // Some compute runtime to allow factories to run
    trace.add_operation(GENERIC, vec![0], vec![]);

    let mut isa = ISA::new();

    // T factory instruction
    // Produces 1 T state
    isa.add_instruction(Instruction::fixed_arity(
        T,
        Encoding::Logical,
        1,        // arity
        10,       // time to produce 1 state
        Some(50), // space for factory
        None,
        0.0001, // error rate of produced state
    ));

    isa.add_instruction(Instruction::fixed_arity(
        GENERIC,
        Encoding::Logical,
        1,
        1000, // runtime 1000
        Some(200),
        None,
        0.0,
    ));

    let result = trace
        .estimate(&isa, None, ErrorComposition::UnionBound)
        .expect("Estimation failed");

    assert_eq!(result.runtime(), 1000);
    assert_eq!(result.qubits(), 700);

    // Check factory result
    let factory_res = result.factories().get(&T).expect("Factory missing");
    assert_eq!(factory_res.copies(), 10);
    assert_eq!(factory_res.runs(), 100);
    assert_eq!(result.factories().len(), 1);
}

#[test]
fn test_trace_display_uses_instruction_names() {
    let mut trace = Trace::new(2);
    trace.add_operation(H, vec![0], vec![]);
    trace.add_operation(CNOT, vec![0, 1], vec![]);
    trace.add_operation(MEAS_Z, vec![0], vec![]);

    let display = format!("{trace}");

    assert!(
        display.contains('H'),
        "Expected 'H' in trace output: {display}"
    );
    assert!(
        display.contains("CNOT"),
        "Expected 'CNOT' in trace output: {display}"
    );
    assert!(
        display.contains("MEAS_Z"),
        "Expected 'MEAS_Z' in trace output: {display}"
    );
}

#[test]
fn test_trace_display_unknown_instruction() {
    let mut trace = Trace::new(1);
    trace.add_operation(0x9999, vec![0], vec![]);

    let display = format!("{trace}");

    assert!(
        display.contains("??"),
        "Expected '??' for unknown instruction in: {display}"
    );
}

#[test]
fn test_block_display_with_repetitions() {
    let mut trace = Trace::new(1);
    let block = trace.add_block(10);
    block.add_operation(H, vec![0], vec![]);

    let display = format!("{trace}");

    assert!(
        display.contains("repeat 10"),
        "Expected 'repeat 10' in: {display}"
    );
    assert!(display.contains('H'), "Expected 'H' in block: {display}");
}

/// Helper to create an ISA with instructions that have known time values.
/// Each entry is (id, arity, time).
fn isa_with_times(entries: &[(u64, u64, u64)]) -> ISA {
    let mut isa = ISA::new();
    for &(id, arity, time) in entries {
        isa.add_instruction(Instruction::fixed_arity(
            id,
            Encoding::Logical,
            arity,
            time,
            Some(1),
            None,
            0.0,
        ));
    }
    isa
}

#[test]
fn test_runtime_single_operation() {
    let mut trace = Trace::new(1);
    trace.add_operation(T, vec![0], vec![]);

    let isa = isa_with_times(&[(T, 1, 100)]);
    let locked = isa.lock();

    assert_eq!(
        trace.runtime(&locked).expect("runtime computation failed"),
        100
    );
}

#[test]
fn test_runtime_parallel_operations() {
    let mut trace = Trace::new(2);
    trace.add_operation(T, vec![0], vec![]);
    trace.add_operation(H, vec![1], vec![]);

    let isa = isa_with_times(&[(T, 1, 100), (H, 1, 50)]);
    let locked = isa.lock();

    // Parallel: runtime is the max of the two = 100
    assert_eq!(
        trace.runtime(&locked).expect("runtime computation failed"),
        100
    );
}

#[test]
fn test_runtime_sequential_operations() {
    let mut trace = Trace::new(1);
    trace.add_operation(T, vec![0], vec![]);
    trace.add_operation(H, vec![0], vec![]);

    let isa = isa_with_times(&[(T, 1, 100), (H, 1, 50)]);
    let locked = isa.lock();

    // Sequential on qubit 0: 100 + 50 = 150
    assert_eq!(
        trace.runtime(&locked).expect("runtime computation failed"),
        150
    );
}

#[test]
fn test_runtime_with_repeated_block() {
    let mut trace = Trace::new(1);
    let block = trace.add_block(5);
    block.add_operation(T, vec![0], vec![]);

    let isa = isa_with_times(&[(T, 1, 100)]);
    let locked = isa.lock();

    // Block depth = 100, repeated 5 times = 500
    assert_eq!(
        trace.runtime(&locked).expect("runtime computation failed"),
        500
    );
}

#[test]
fn test_runtime_nested_blocks() {
    let mut trace = Trace::new(1);
    let outer = trace.add_block(3);
    let inner = outer.add_block(2);
    inner.add_operation(H, vec![0], vec![]);

    let isa = isa_with_times(&[(H, 1, 10)]);
    let locked = isa.lock();

    // Inner: 10 * 2 = 20, outer: 20 * 3 = 60
    assert_eq!(
        trace.runtime(&locked).expect("runtime computation failed"),
        60
    );
}

#[test]
fn test_runtime_multi_qubit_gate() {
    let mut trace = Trace::new(2);
    trace.add_operation(CX, vec![0, 1], vec![]);

    let isa = isa_with_times(&[(CX, 2, 200)]);
    let locked = isa.lock();

    assert_eq!(
        trace.runtime(&locked).expect("runtime computation failed"),
        200
    );
}

#[test]
fn test_runtime_sequential_after_multi_qubit() {
    let mut trace = Trace::new(2);
    trace.add_operation(CX, vec![0, 1], vec![]);
    trace.add_operation(T, vec![0], vec![]);
    trace.add_operation(H, vec![1], vec![]);

    let isa = isa_with_times(&[(CX, 2, 200), (T, 1, 100), (H, 1, 50)]);
    let locked = isa.lock();

    // CX occupies both qubits to time 200
    // T on q0: 200 + 100 = 300
    // H on q1: 200 + 50 = 250
    // max = 300
    assert_eq!(
        trace.runtime(&locked).expect("runtime computation failed"),
        300
    );
}

#[test]
fn test_runtime_empty_trace() {
    let trace = Trace::new(1);

    let isa = ISA::new();
    let locked = isa.lock();

    assert_eq!(
        trace.runtime(&locked).expect("runtime computation failed"),
        0
    );
}

#[test]
fn test_runtime_block_parallel_to_operation() {
    let mut trace = Trace::new(2);
    // Block on q0
    let block = trace.add_block(4);
    block.add_operation(T, vec![0], vec![]);
    // Operation on q1 (parallel to block)
    trace.add_operation(H, vec![1], vec![]);

    let isa = isa_with_times(&[(T, 1, 10), (H, 1, 50)]);
    let locked = isa.lock();

    // Block: 10 * 4 = 40 on q0
    // H: 50 on q1
    // max = 50
    assert_eq!(
        trace.runtime(&locked).expect("runtime computation failed"),
        50
    );
}

#[test]
fn test_runtime_missing_instruction_returns_error() {
    let mut trace = Trace::new(1);
    trace.add_operation(T, vec![0], vec![]);

    // ISA has no T instruction
    let isa = ISA::new();
    let locked = isa.lock();

    assert!(trace.runtime(&locked).is_err());
}

#[test]
fn test_runtime_mixed_sequential_and_parallel() {
    let mut trace = Trace::new(3);
    // q0: T(100) -> CX(200) on q0,q1
    // q1: H(50) -> CX(200) on q0,q1
    // q2: T(100)
    trace.add_operation(T, vec![0], vec![]);
    trace.add_operation(H, vec![1], vec![]);
    trace.add_operation(T, vec![2], vec![]);
    trace.add_operation(CX, vec![0, 1], vec![]);

    let isa = isa_with_times(&[(T, 1, 100), (H, 1, 50), (CX, 2, 200)]);
    let locked = isa.lock();

    // q0: T ends at 100, CX starts at max(100, 50)=100, ends at 300
    // q1: H ends at 50, CX starts at 100, ends at 300
    // q2: T ends at 100
    // max = 300
    assert_eq!(
        trace.runtime(&locked).expect("runtime computation failed"),
        300
    );
}
