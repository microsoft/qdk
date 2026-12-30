// Copyright (c) Microsoft Corporation.
// Licensed under the MIT License.

use crate::instruction_ids::{CX, H, READ_FROM_MEMORY, WRITE_TO_MEMORY};
use crate::trace::Operation;
use crate::trace::{
    Gate, Trace,
    transforms::{DynamicMemoryCompute, TraceTransform, Unmemory},
};

/// Collect all gates from a trace into a vec of (id, qubits).
fn collect_gates(trace: &Trace) -> Vec<(u64, Vec<u64>)> {
    trace
        .deep_iter()
        .map(|(Gate { id, qubits, .. }, _)| (*id, qubits.clone()))
        .collect()
}

#[test]
fn no_memory_passthrough() {
    // A trace without memory qubits passes through unchanged.
    let mut trace = Trace::new(3);
    trace.add_operation(H, vec![0], vec![]);
    trace.add_operation(CX, vec![0, 1], vec![]);

    let result = Unmemory
        .transform(&trace)
        .expect("transform should succeed");

    assert_eq!(result.compute_qubits(), 3);
    assert!(!result.has_memory_qubits());
    let gates = collect_gates(&result);
    assert_eq!(gates.len(), 2);
    assert_eq!(gates[0], (H, vec![0]));
    assert_eq!(gates[1], (CX, vec![0, 1]));
}

/// Physical memory addresses identify storage locations, not logical qubits.
/// First use is in numerical order here, so recovery should reproduce the original IDs.
#[test]
fn round_trip_with_dynamic_memory_compute() {
    let mut trace = Trace::new(3);
    trace.add_operation(H, vec![0], vec![]);
    trace.add_operation(H, vec![1], vec![]);
    trace.add_operation(H, vec![2], vec![]);

    let memorized = DynamicMemoryCompute::new(2)
        .transform(&trace)
        .expect("DynamicMemoryCompute should succeed");

    assert!(memorized.has_memory_qubits());
    assert_eq!(memorized.compute_qubits(), 2);

    let unmemorized = Unmemory
        .transform(&memorized)
        .expect("Unmemory should succeed");

    assert!(!unmemorized.has_memory_qubits());

    assert_eq!(collect_gates(&unmemorized), collect_gates(&trace));
}

/// q2 reuses q0's compute slot, but the final gate must still act on q0, not q2.
#[test]
fn round_trip_with_eviction_and_reload() {
    #[derive(serde::Deserialize)]
    struct LegacyTrace {
        #[serde(rename = "memory_qubits")]
        _memory_qubits: Option<u64>,
    }

    let mut trace = Trace::new(3);
    trace.add_operation(H, vec![0], vec![]);
    trace.add_operation(H, vec![1], vec![]);
    trace.add_operation(H, vec![2], vec![]); // evicts q0
    trace.add_operation(H, vec![0], vec![]); // reloads q0

    let memorized = DynamicMemoryCompute::new(2)
        .transform(&trace)
        .expect("DynamicMemoryCompute should succeed");

    let unmemorized = Unmemory
        .transform(&memorized)
        .expect("Unmemory should succeed");

    assert!(!unmemorized.has_memory_qubits());

    assert_eq!(collect_gates(&unmemorized), collect_gates(&trace));
    let json = serde_json::to_string(&memorized).expect("serialize placement");
    // A legacy reader must reject the new format rather than silently
    // interpret physical addresses as logical IDs.
    assert!(serde_json::from_str::<LegacyTrace>(&json).is_err());
    let restored = serde_json::from_str(&json).expect("read placement");
    let recovered = Unmemory.transform(&restored).expect("recover placement");
    assert_eq!(recovered.compute_qubits(), 3);
    assert_eq!(collect_gates(&recovered), collect_gates(&trace));
}

#[test]
fn explicit_memory_ops() {
    // Manually construct a trace with memory operations using the convention:
    //   READ_FROM_MEMORY(logical_qubit, compute_slot)
    //   WRITE_TO_MEMORY(compute_slot, logical_qubit)
    // 2 compute qubits, 1 memory qubit.
    let mut trace = Trace::new(2);
    trace.set_memory_qubits(1);

    // H on slot 0 → lazily assigned logical q0.
    trace.add_operation(H, vec![0], vec![]);
    // Evict slot 1 (logical q1) to memory.
    trace.add_operation(WRITE_TO_MEMORY, vec![1, 1], vec![]);
    // Read logical qubit 2 from memory into slot 1.
    trace.add_operation(READ_FROM_MEMORY, vec![2, 1], vec![]);
    // Now slot 0 = q0, slot 1 = q2.
    trace.add_operation(CX, vec![0, 1], vec![]); // CX on q0, q2.

    let json = serde_json::to_value(&trace).expect("serialize manual transfers");
    assert_eq!(json["memory_qubits"], 1);
    let restored = serde_json::from_value(json).expect("read legacy transfers");
    let result = Unmemory
        .transform(&restored)
        .expect("transform should succeed");

    assert!(!result.has_memory_qubits());
    assert_eq!(result.compute_qubits(), 3);

    let gates = collect_gates(&result);
    assert_eq!(gates.len(), 2);
    assert_eq!(gates[0], (H, vec![0])); // H on logical q0
    assert_eq!(gates[1], (CX, vec![0, 2])); // CX on logical q0, q2
}

/// First use is q0, q2, then q1, so the shared target q2 gets ID 1 in both gates.
#[test]
fn round_trip_with_two_qubit_gate() {
    let mut trace = Trace::new(3);
    trace.add_operation(CX, vec![0, 2], vec![]);
    trace.add_operation(CX, vec![1, 2], vec![]);

    let memorized = DynamicMemoryCompute::new(2)
        .transform(&trace)
        .expect("DynamicMemoryCompute should succeed");

    let unmemorized = Unmemory
        .transform(&memorized)
        .expect("Unmemory should succeed");

    assert!(!unmemorized.has_memory_qubits());

    assert_eq!(
        collect_gates(&unmemorized),
        [(CX, vec![0, 1]), (CX, vec![2, 1])]
    );
}

/// The loop evicts q0, which the gate after the loop needs again.
#[test]
fn round_trip_with_repeated_block() {
    let mut trace = Trace::new(3);
    trace.add_operation(H, vec![0], vec![]);
    trace.add_operation(H, vec![1], vec![]);
    let block = trace.add_block(5);
    block.add_operation(H, vec![2], vec![]);
    trace.add_operation(H, vec![0], vec![]);

    let memorized = DynamicMemoryCompute::new(2)
        .transform(&trace)
        .expect("DynamicMemoryCompute should succeed");

    let unmemorized = Unmemory
        .transform(&memorized)
        .expect("Unmemory should succeed");

    assert!(!unmemorized.has_memory_qubits());

    assert_eq!(collect_gates(&unmemorized), collect_gates(&trace));
    // The trace stores the loop body once. Execution visits two gates
    // before the loop, five in the loop, and one after it.
    assert_eq!(unmemorized.walk_iter().count(), 8);
}

/// Malformed transfers must not overwrite live states or invent missing ones.
#[test]
fn rejects_invalid_physical_moves() {
    let mut trace = Trace::new(3);
    for q in [0, 1, 2] {
        trace.add_operation(H, vec![q], vec![]);
    }
    let placed = DynamicMemoryCompute::new(2)
        .transform(&trace)
        .expect("place");
    for (id, operands) in [
        (READ_FROM_MEMORY, vec![2, 0]),
        (WRITE_TO_MEMORY, vec![1, 2]),
        (READ_FROM_MEMORY, vec![3, 0]),
        (WRITE_TO_MEMORY, vec![0]),
    ] {
        let mut invalid = placed.clone();
        invalid.add_operation(id, operands, vec![]);
        assert!(Unmemory.transform(&invalid).is_err());
    }
}

#[test]
fn preserves_block_structure() {
    // Verify that block structure is preserved through round-trip.
    let mut trace = Trace::new(3);
    trace.add_operation(H, vec![0], vec![]);
    let block = trace.add_block(10);
    block.add_operation(H, vec![1], vec![]);

    let memorized = DynamicMemoryCompute::new(2)
        .transform(&trace)
        .expect("DynamicMemoryCompute should succeed");

    let unmemorized = Unmemory
        .transform(&memorized)
        .expect("Unmemory should succeed");

    // Check block structure.
    let child_blocks: Vec<_> = unmemorized
        .block
        .operations
        .iter()
        .filter_map(|op| match op {
            Operation::BlockOperation(b) | Operation::MappedBlockOperation(b, _) => Some(b),
            Operation::GateOperation(..) => None,
        })
        .collect();
    assert_eq!(child_blocks.len(), 1);
    assert_eq!(child_blocks[0].repetitions, 10);
}
