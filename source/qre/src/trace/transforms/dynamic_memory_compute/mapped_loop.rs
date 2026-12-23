// Copyright (c) Microsoft Corporation.
// Licensed under the MIT License.

use super::{Block, EvictionTracker, FxHashSet, Operation, TransformState, process_block};
use crate::{Error, trace::Permutation};

/// Check active logical operands and size the placement work budget.
pub(super) fn validate(block: &Block, width: u64) -> Result<usize, Error> {
    let mut stored = block.operations.len();
    for op in &block.operations {
        match op {
            Operation::GateOperation(gate) => {
                if matches!(gate.id, super::READ_FROM_MEMORY | super::WRITE_TO_MEMORY) {
                    return Err(Error::UnsupportedInstruction {
                        id: gate.id,
                        name: "DynamicMemory",
                    });
                }
                if let Some(&qubit) = gate.qubits.iter().find(|&&q| q >= width) {
                    return Err(Error::InvalidTraceQubit { qubit, width });
                }
            }
            Operation::BlockOperation(child) | Operation::MappedBlockOperation(child, _)
                if child.repetitions != 0 =>
            {
                // A width change can invalidate IDs reached only on later iterations.
                if let Operation::MappedBlockOperation(_, step) = op
                    && let Some(&(qubit, _)) = step.0.last()
                    && qubit >= width
                {
                    return Err(Error::InvalidTraceQubit { qubit, width });
                }
                stored = stored.saturating_add(validate(child, width)?);
            }
            Operation::BlockOperation(_) | Operation::MappedBlockOperation(..) => (),
        }
    }
    Ok(stored)
}

/// Collect logical operands, including IDs reached by nested allocator cycles.
fn operands(block: &Block, used: &mut FxHashSet<u64>) {
    for op in &block.operations {
        match op {
            Operation::GateOperation(gate) => used.extend(&gate.qubits),
            Operation::BlockOperation(b) | Operation::MappedBlockOperation(b, _)
                if b.repetitions == 0 => {}
            Operation::BlockOperation(b) => operands(b, used),
            Operation::MappedBlockOperation(b, p) => {
                let mut nested = FxHashSet::default();
                operands(b, &mut nested);
                close_cycles(&mut nested, p);
                used.extend(nested);
            }
        }
    }
}

/// Keep whole cycles: a label absent from the sample may be used on a later pass.
fn close_cycles(used: &mut FxHashSet<u64>, p: &Permutation) {
    for &(src, mut dst) in &p.0 {
        if used.contains(&src) {
            while used.insert(dst) {
                dst = p.apply(dst);
            }
        }
    }
}

/// Emit warmup iterations until the LRU state repeats up to address renaming.
pub(super) fn process(
    state: &mut TransformState,
    inner: &Block,
    output: &mut Block,
    capacity: u64,
    step: Option<&Permutation>,
) -> Result<(), Error> {
    if !inner.executes_gates() {
        return Ok(());
    }
    // The builder already advanced the full allocator for the suffix. Rotating
    // unrelated LRU entries here can prevent an otherwise steady state.
    let step = step
        .map(|p| {
            let mut used = FxHashSet::default();
            operands(inner, &mut used);
            close_cycles(&mut used, p);
            Permutation(
                p.0.iter()
                    .copied()
                    .filter(|(q, _)| used.contains(q))
                    .collect(),
            )
        })
        .filter(|p| !p.0.is_empty());
    let inverse = step.as_ref().map(|p| {
        Permutation::try_from(p.0.iter().map(|&(a, b)| (b, a)).collect::<Vec<_>>())
            .expect("inverse permutation")
    });
    for count in (1..=inner.repetitions).rev() {
        let entry = state.clone();
        let mut body = Block::default();
        process_block(state, inner, &mut body, capacity, None)?;
        // Compare states in the next iteration's logical coordinates. Physical
        // addresses are unchanged until we skip a steady sequence below.
        if let Some(inv) = &inverse {
            relabel(state, inv);
        }
        if count > 1
            && let Some(perm) = mapping(&entry, state)
        {
            // One iteration has already advanced the physical state.
            rename(state, &perm.power(count - 1));
            body.repetitions = count;
            output
                .operations
                .push(Operation::MappedBlockOperation(body, perm));
            break;
        }
        output.operations.append(&mut body.operations);
    }
    if let Some(p) = step {
        relabel(state, &p.power(inner.repetitions));
    }
    Ok(())
}

/// Rename logical wires while preserving the physical slots and eviction order.
fn relabel(state: &mut TransformState, p: &Permutation) {
    let EvictionTracker::Lru(order) = &mut state.eviction_tracker else {
        unreachable!("mapped placement requires LRU")
    };
    for q in order
        .iter_mut()
        .chain(state.slot_to_qubit.iter_mut().flatten())
    {
        *q = p.apply(*q);
    }
    for map in [&mut state.qubit_to_slot, &mut state.qubit_to_memory] {
        *map = map.drain().map(|(q, slot)| (p.apply(q), slot)).collect();
    }
    state.known_qubits = state.known_qubits.drain().map(|q| p.apply(q)).collect();
}

/// Convert an allocated slot ID to a vector index.
fn index(q: u64) -> usize {
    usize::try_from(q).expect("address fits in memory")
}

// Equal logical LRU order determines the same victims. The free-list order
// also matters: it determines the physical destination of the next write.
/// Match both live addresses and free-list positions to preserve future allocations.
fn mapping(before: &TransformState, after: &TransformState) -> Option<Permutation> {
    let (EvictionTracker::Lru(a), EvictionTracker::Lru(b)) =
        (&before.eviction_tracker, &after.eviction_tracker)
    else {
        return None;
    };
    if a != b
        || before.known_qubits != after.known_qubits
        || before.next_memory_id != after.next_memory_id
    {
        return None;
    }
    let mut map = vec![];
    for (src, dst) in [
        (&before.qubit_to_slot, &after.qubit_to_slot),
        (&before.qubit_to_memory, &after.qubit_to_memory),
    ] {
        for (q, &addr) in src {
            if addr != dst[q] {
                map.push((addr, dst[q]));
            }
        }
    }
    assert_eq!(
        before.free_memory_slots.len(),
        after.free_memory_slots.len()
    );
    for (&src, &dst) in before
        .free_memory_slots
        .iter()
        .zip(&after.free_memory_slots)
    {
        if src != dst {
            map.push((src, dst));
        }
    }
    Some(Permutation::try_from(map).expect("LRU state must map addresses bijectively"))
}

/// Advance both directions of the placement map to the loop exit.
fn rename(state: &mut TransformState, map: &Permutation) {
    for addr in state
        .qubit_to_slot
        .values_mut()
        .chain(state.qubit_to_memory.values_mut())
        .chain(&mut state.free_memory_slots)
    {
        *addr = map.apply(*addr);
    }
    state.slot_to_qubit.fill(None);
    for (&q, &slot) in &state.qubit_to_slot {
        state.slot_to_qubit[index(slot)] = Some(q);
    }
}
