// Copyright (c) Microsoft Corporation.
// Licensed under the MIT License.

use qre::instruction_ids::{CX, H, MEMORY, READ_FROM_MEMORY, RZ, WRITE_TO_MEMORY};
use qre::{Block, DynamicMemoryCompute, Error, PSSPC, Trace, TraceTransform, Unmemory};
use rustc_hash::{FxHashMap, FxHashSet};

fn circuit(width: u64, sequence: &[u64]) -> Trace {
    let mut trace = Trace::new(width);
    // Introduce every state before the loop so no iteration needs a fresh qubit.
    for q in 0..width {
        trace.add_operation(H, vec![q], vec![]);
    }
    let body = trace.add_block(2);
    for &q in sequence {
        body.add_operation(H, vec![q], vec![]);
    }
    trace.add_operation(H, vec![0], vec![]);
    trace
}

fn place(trace: &Trace) -> Trace {
    DynamicMemoryCompute::new(2)
        .transform(trace)
        .expect("valid placement")
}

fn unrolled_placement(trace: &Trace) -> Trace {
    let mut flat = Trace::new(trace.compute_qubits());
    for gate in trace.walk_iter() {
        flat.add_operation(gate.id(), gate.qubits().to_vec(), gate.params().to_vec());
    }
    place(&flat)
}

fn traffic(placed: &Trace) -> [usize; 2] {
    [READ_FROM_MEMORY, WRITE_TO_MEMORY]
        .map(|id| placed.walk_iter().filter(|g| g.id() == id).count())
}

// Track logical identities, not just occupied addresses or transfer totals.
fn check_states(trace: &Trace, placed: &Trace) {
    let mut logical = trace.walk_iter();
    let mut seen = FxHashSet::default();
    let mut live = FxHashMap::default();
    for (step, gate) in placed.walk_iter().enumerate() {
        assert!(gate.qubits().iter().all(|&q| q < placed.total_qubits()));
        match gate.id() {
            READ_FROM_MEMORY | WRITE_TO_MEMORY => {
                let [from, to] = gate.qubits() else {
                    panic!("expected a transfer")
                };
                let state = live
                    .remove(from)
                    .unwrap_or_else(|| panic!("step {step}: empty source {from}"));
                if let Some(old) = live.insert(*to, state) {
                    panic!("step {step}: overwrote q{old} at address {to}");
                }
            }
            _ => {
                let original = logical.next().expect("unexpected extra gate");
                assert_eq!(gate.id(), original.id());
                assert_eq!(gate.params(), original.params());
                assert_eq!(gate.qubits().len(), original.qubits().len());
                for (&q, &slot) in original.qubits().iter().zip(gate.qubits()) {
                    assert!(slot < placed.compute_qubits());
                    if seen.insert(q) {
                        assert_eq!(live.insert(slot, q), None);
                    }
                    assert_eq!(
                        live.get(&slot),
                        Some(&q),
                        "step {step}: wrong operand in slot {slot}"
                    );
                }
            }
        }
    }
    assert!(logical.next().is_none());
}

#[test]
fn repeated_sweep_preserves_states_even_when_traffic_matches() {
    let trace = circuit(4, &[0, 1, 2, 3]);
    let reference = unrolled_placement(&trace);
    check_states(&trace, &reference);
    let compact = place(&trace);
    assert_eq!(traffic(&compact), traffic(&reference));
    check_states(&trace, &compact);
}

#[test]
fn repeated_sweep_reads_only_live_addresses() {
    let trace = circuit(3, &[2, 0, 1]);
    check_states(&trace, &unrolled_placement(&trace));
    check_states(&trace, &place(&trace));
}

#[test]
fn repeated_sweep_preserves_operand_identity() {
    let trace = circuit(4, &[0, 1, 3, 0]);
    check_states(&trace, &unrolled_placement(&trace));
    check_states(&trace, &place(&trace));
}

#[test]
fn repeated_sweep_matches_unrolled_lru_traffic() {
    let trace = circuit(3, &[0, 2, 1]);
    let compact = place(&trace);
    let reference = unrolled_placement(&trace);
    check_states(&trace, &reference);
    check_states(&trace, &compact);
    assert_eq!(traffic(&compact), traffic(&reference));
}

/// A one-pass wrapper must not synchronize independent slots between warmup iterations.
#[test]
fn short_warmup_does_not_introduce_a_barrier() {
    let mut trace = Trace::new(3);
    trace.add_operation(H, vec![0], vec![]);
    let inner = trace.add_block(2).add_block(1);
    for q in [0, 0, 1, 2] {
        inner.add_operation(H, vec![q], vec![]);
    }
    assert_eq!(place(&trace).depth(), unrolled_placement(&trace).depth());
}

/// Nested address changes must leave the correct states live for the next gate.
#[test]
fn nested_mappings_preserve_the_suffix() {
    let mut t = Trace::new(4);
    for q in 0..4 {
        t.add_operation(H, vec![q], vec![]);
    }
    let outer = t.add_block(7);
    outer.add_operation(H, vec![3], vec![]);
    let inner = outer.add_block(5);
    for q in 0..3 {
        inner.add_operation(H, vec![q], vec![]);
    }
    outer.add_operation(H, vec![2], vec![]);
    t.add_operation(H, vec![0], vec![]);
    let placed = place(&t);
    check_states(&t, &placed);
    let direct = unrolled_placement(&t);
    assert_eq!(placed.depth(), direct.depth());
    let operands = |trace: &Trace| {
        trace
            .walk_iter()
            .map(|g| (g.id(), g.qubits().to_vec()))
            .collect::<Vec<_>>()
    };
    assert_eq!(operands(&placed), operands(&direct));
    let json = serde_json::to_string(&placed).expect("serialize physical placement");
    let restored = serde_json::from_str(&json).expect("deserialize mapped blocks");
    assert_eq!(operands(&restored), operands(&direct));
    assert_eq!(
        operands(&Unmemory.transform(&restored).expect("recover")),
        operands(&t)
    );
    let mut legacy = serde_json::to_value(&placed).expect("physical placement");
    legacy["memory_qubits"] = serde_json::json!(placed.memory_qubits());
    assert!(serde_json::from_value::<Trace>(legacy).is_err());
}

#[test]
fn mixed_nested_and_sibling_loops_match_execution() {
    use rand::{RngExt, SeedableRng, rngs::StdRng};
    let mut rng = StdRng::seed_from_u64(4476);
    let layout = PSSPC::new(16, false);
    for n in [0, 1, 2, 3, 7, 11] {
        for _ in 0..12 {
            let mut trace = Trace::new(5);
            trace.add_operation(H, vec![0], vec![]);
            for count in [n, 5] {
                let outer = trace.add_block(count);
                outer.add_operation(RZ, vec![rng.random_range(0..5)], vec![0.25]);
                let inner = outer.add_block(rng.random_range(2..=7));
                for a in 0..5 {
                    let b = (a + rng.random_range(1..5)) % 5;
                    inner.add_operation(CX, vec![a, b], vec![]);
                }
                outer.add_operation(RZ, vec![rng.random_range(0..5)], vec![0.125]);
            }
            trace.add_operation(H, vec![0], vec![]);
            let placed = place(&trace);
            let direct = unrolled_placement(&trace);
            check_states(&trace, &placed);
            assert_eq!(placed.memory_qubits(), direct.memory_qubits());
            assert_eq!(placed.gate_counts(), direct.gate_counts());
            assert_eq!(placed.depth(), direct.depth());
            let actual = layout.transform(&placed).expect("compact layout");
            let expected = layout.transform(&direct).expect("explicit layout");
            assert_eq!(actual.depth(), expected.depth());
            assert_eq!(actual.get_resource_states(), expected.get_resource_states());
            assert_eq!(
                actual.base_error().to_bits(),
                expected.base_error().to_bits()
            );
        }
    }
}

#[test]
fn weighted_runtime_and_memory_error_match_explicit_execution() {
    use qre::{Encoding, ErrorComposition, ISA, Instruction};
    let mut trace = Trace::new(4);
    let body = trace.add_block(19);
    body.add_operation(CX, vec![0, 1], vec![]);
    body.add_operation(H, vec![2], vec![]);
    body.add_operation(CX, vec![3, 0], vec![]);
    trace.add_operation(H, vec![1], vec![]);
    let placed = place(&trace);
    let direct = unrolled_placement(&trace);
    let mut isa = ISA::new();
    for (id, arity, time) in [
        (H, 1, 3),
        (CX, 2, 13),
        (READ_FROM_MEMORY, 2, 7),
        (WRITE_TO_MEMORY, 2, 19),
        (MEMORY, direct.memory_qubits().expect("cold states"), 11),
    ] {
        isa.add_instruction(Instruction::fixed_arity(
            id,
            Encoding::Logical,
            arity,
            time,
            None,
            None,
            1e-7,
        ));
    }
    for mode in [ErrorComposition::UnionBound, ErrorComposition::Product] {
        let actual = placed.estimate(&isa, None, mode).expect("compact estimate");
        let expected = direct
            .estimate(&isa, None, mode)
            .expect("explicit estimate");
        assert_eq!(actual.runtime(), expected.runtime());
        assert_eq!(actual.qubits(), expected.qubits());
        assert!((actual.error() - expected.error()).abs() < 1e-12);
    }
}

#[test]
fn long_period_uses_a_compact_template() {
    let n = 1_000_000_000_000_u64;
    let mut trace = Trace::new(179);
    let body = trace.add_block(n);
    for q in 0..179 {
        body.add_operation(H, vec![q], vec![]);
    }
    trace.add_operation(H, vec![0], vec![]);
    let placed = DynamicMemoryCompute::new(89)
        .transform(&trace)
        .expect("placement");
    let accesses = n * 179 + 1;
    assert!(placed.deep_iter().count() <= 3 * 3 * 179 + 3);
    assert_eq!(placed.memory_qubits(), Some(91));
    let layout = PSSPC::new(16, false).transform(&placed).expect("layout");
    assert_eq!(layout.depth(), 2 * (accesses - 89) + accesses - 179);
}

#[test]
fn nested_warmups_fail_explicitly_before_unbounded_expansion() {
    fn nest(b: &mut Block, depth: usize) {
        if depth == 0 {
            for q in 0..3 {
                b.add_operation(H, vec![q], vec![]);
            }
        } else {
            b.add_operation(H, vec![3], vec![]);
            nest(b.add_block(3), depth - 1);
            b.add_operation(H, vec![2], vec![]);
        }
    }
    let mut t = Trace::new(4);
    nest(t.root_block_mut(), 18);
    assert!(matches!(
        DynamicMemoryCompute::new(2).transform(&t),
        Err(Error::PlacementExpansionLimit)
    ));
}
