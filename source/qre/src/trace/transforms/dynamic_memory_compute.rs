// Copyright (c) Microsoft Corporation.
// Licensed under the MIT License.

use rustc_hash::{FxHashMap, FxHashSet};
use std::collections::VecDeque;

use crate::{
    Error, Trace, TraceTransform,
    instruction_ids::{MEMORY, READ_FROM_MEMORY, WRITE_TO_MEMORY},
    trace::{Block, Operation},
};

mod mapped_loop;
#[cfg(test)]
mod tests;

/// Specifies the compute capacity either as an absolute qubit count or as a
/// percentage of the input trace's compute qubits.
pub enum ComputeCapacity {
    /// An absolute number of compute qubits.
    Absolute(u64),
    /// A percentage (0.0–1.0) of the input trace's compute qubits, rounded
    /// down but clamped to at least 1.
    Percentage(f64),
}

/// Strategy for selecting which qubit to evict from the compute area.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum EvictionStrategy {
    /// Evict the first suitable qubit found (fast, but no optimization).
    FirstAvailable,
    /// Evict the least recently used qubit. Oversized repeated blocks
    /// retain their physical address changes as permutations.
    #[default]
    LeastRecentlyUsed,
    /// Evict the least frequently used qubit.
    LeastFrequentlyUsed,
}

pub struct DynamicMemoryCompute {
    /// How the compute capacity is specified.
    compute_capacity: ComputeCapacity,
    /// Which eviction strategy to use.
    eviction_strategy: EvictionStrategy,
}

impl DynamicMemoryCompute {
    #[must_use]
    #[allow(unused)]
    pub fn new(compute_capacity: u64) -> Self {
        Self {
            compute_capacity: ComputeCapacity::Absolute(compute_capacity),
            eviction_strategy: EvictionStrategy::default(),
        }
    }

    #[must_use]
    #[allow(unused)]
    pub fn with_percentage(percentage: f64) -> Self {
        Self {
            compute_capacity: ComputeCapacity::Percentage(percentage),
            eviction_strategy: EvictionStrategy::default(),
        }
    }

    #[must_use]
    #[allow(unused)]
    pub fn with_strategy(mut self, strategy: EvictionStrategy) -> Self {
        self.eviction_strategy = strategy;
        self
    }

    /// Resolve the effective capacity for a given trace.
    #[expect(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        clippy::cast_precision_loss
    )]
    fn effective_capacity(&self, trace: &Trace) -> u64 {
        match self.compute_capacity {
            ComputeCapacity::Absolute(n) => n,
            ComputeCapacity::Percentage(p) => {
                let raw = (trace.compute_qubits() as f64 * p).floor() as u64;
                raw.max(1)
            }
        }
    }
}

/// Tracks qubit usage for eviction decisions.
#[derive(Clone)]
enum EvictionTracker {
    /// No tracking — pick the first available candidate.
    FirstAvailable,
    /// Track recency via a deque (most recent at front).
    Lru(VecDeque<u64>),
    /// Track frequency via a counter map.
    Lfu(FxHashMap<u64, u64>),
}

impl EvictionTracker {
    #[expect(clippy::cast_possible_truncation)]
    fn new(strategy: EvictionStrategy, capacity: u64) -> Self {
        match strategy {
            EvictionStrategy::FirstAvailable => Self::FirstAvailable,
            EvictionStrategy::LeastRecentlyUsed => {
                Self::Lru(VecDeque::with_capacity(capacity as usize))
            }
            EvictionStrategy::LeastFrequentlyUsed => Self::Lfu(FxHashMap::default()),
        }
    }

    /// Record that `qubit` was just used (placed into or accessed in compute).
    fn touch(&mut self, qubit: u64) {
        match self {
            Self::FirstAvailable => {}
            Self::Lru(deque) => {
                if let Some(pos) = deque.iter().position(|&q| q == qubit) {
                    deque.remove(pos);
                }
                deque.push_front(qubit);
            }
            Self::Lfu(freq) => {
                *freq.entry(qubit).or_insert(0) += 1;
            }
        }
    }

    /// Record that `qubit` was removed from the compute area.
    fn remove(&mut self, qubit: u64) {
        match self {
            Self::FirstAvailable => {}
            Self::Lru(deque) => {
                if let Some(pos) = deque.iter().position(|&q| q == qubit) {
                    deque.remove(pos);
                }
            }
            Self::Lfu(freq) => {
                freq.remove(&qubit);
            }
        }
    }

    /// Pick which qubit to evict from the compute area.  `candidates` are all
    /// occupied qubits not in `needed`.
    fn pick_eviction(&self, slot_to_qubit: &[Option<u64>], needed: &FxHashSet<u64>) -> u64 {
        match self {
            Self::FirstAvailable => {
                // Pick the first slot whose occupant is not in `needed`.
                for q in slot_to_qubit.iter().flatten() {
                    if !needed.contains(q) {
                        return *q;
                    }
                }
                unreachable!("gate arity check guarantees an eviction candidate exists");
            }
            Self::Lru(deque) => {
                // Least recently used is at the back of the deque.
                for q in deque.iter().rev() {
                    if !needed.contains(q) {
                        return *q;
                    }
                }
                unreachable!("gate arity check guarantees an eviction candidate exists");
            }
            Self::Lfu(freq) => {
                // Least frequently used: find the qubit with the lowest
                // frequency among candidates.
                let mut best: Option<(u64, u64)> = None; // (qubit, freq)
                for q in slot_to_qubit.iter().flatten() {
                    if needed.contains(q) {
                        continue;
                    }
                    let f = freq.get(q).copied().unwrap_or(0);
                    if best.is_none_or(|(_, bf)| f < bf) {
                        best = Some((*q, f));
                    }
                }
                best.expect("gate arity check guarantees an eviction candidate exists")
                    .0
            }
        }
    }
}

/// Mutable state threaded through the recursive block processing.
#[derive(Clone)]
struct TransformState {
    /// Which logical qubit occupies each compute slot (`None` = empty).
    slot_to_qubit: Vec<Option<u64>>,
    /// Reverse map: logical qubit → compute slot index.
    qubit_to_slot: FxHashMap<u64, u64>,
    /// Logical qubit → memory location ID (only for qubits in memory).
    qubit_to_memory: FxHashMap<u64, u64>,
    /// All logical qubits encountered so far (across the whole trace).
    known_qubits: FxHashSet<u64>,
    /// Pool of freed memory location IDs available for reuse.
    free_memory_slots: Vec<u64>,
    /// Next fresh memory qubit ID to allocate (high-water mark).
    next_memory_id: u64,
    /// Tracks qubit usage for eviction decisions.
    eviction_tracker: EvictionTracker,
    keep_resident: bool,
    remaining_work: usize,
}

impl TransformState {
    #[expect(clippy::cast_possible_truncation)]
    fn new(capacity: u64, strategy: EvictionStrategy, block: &Block) -> Self {
        Self {
            slot_to_qubit: vec![None; capacity as usize],
            qubit_to_slot: FxHashMap::default(),
            qubit_to_memory: FxHashMap::default(),
            known_qubits: FxHashSet::default(),
            free_memory_slots: Vec::new(),
            next_memory_id: capacity,
            eviction_tracker: EvictionTracker::new(strategy, capacity),
            remaining_work: usize::MAX,
            // Hoisting transfers across a mapped child changes its entry state.
            keep_resident: matches!(strategy, EvictionStrategy::LeastRecentlyUsed)
                && loops_fit(block, capacity),
        }
    }
}

/// Links are slot indices, so moving a resident to the newest end needs no search.
#[derive(Default)]
struct Slot {
    older: usize,
    newer: usize,
    qubit: u64,
}

/// First use needs no transfer. Only a previously evicted qubit needs a read.
#[derive(Clone)]
enum Location {
    New,
    Stored,
    Resident(usize),
}

// TODO(#4516): Share LRU policy with materialized placement during the streaming
// refactor. Keep differential tests for operand protection and transfer order.
/// Flat LRU placement for consumers that need compute addresses and transfer
/// counts but not individual memory addresses. `TraceBuilder` emits dense IDs.
///
/// Unlike `TransformState`, this never has to emit a restore sequence for a
/// repeated block. Reusing freed memory addresses means the maximum number
/// of simultaneously stored qubits determines the required memory width.
struct FlatLru {
    // Slot zero is a sentinel: newer points to the oldest, older to the newest.
    // Compute address i lives at index i + 1.
    slots: Vec<Slot>,
    // Reverse map from logical qubit ID to its current home.
    // TODO(#4516): Evaluate paged storage for sparse traces. Each capacity
    // currently reserves an entry for every qubit up to the peak width.
    locations: Vec<Location>,
    stored: u64,
    peak_memory: u64,
    reads: u64,
    writes: u64,
    capacity: u64,
}

// TODO(#4516): Move this orchestration out of placement when the streaming
// pipeline can feed independent reductions such as PSSPC.
/// Placement and rotation dependencies span chunk boundaries.
pub(crate) struct Stream {
    placement: FlatLru,
    mapped: Vec<u64>,
    depths: Vec<u64>,
    counts: super::psspc::PSSPCCounts,
}

impl Stream {
    pub(crate) fn new(capacity: u64) -> Self {
        Self {
            placement: FlatLru::new(capacity),
            mapped: Vec::new(),
            depths: Vec::new(),
            counts: Default::default(),
        }
    }

    pub(crate) fn drain_if_full(streams: &mut [Self], input: &mut Trace) -> Result<(), Error> {
        const CHUNK_SIZE: usize = 8192;
        if input.block.operations.len() >= CHUNK_SIZE {
            Self::drain(streams, input)?;
        }
        Ok(())
    }

    pub(crate) fn drain(streams: &mut [Self], input: &mut Trace) -> Result<(), Error> {
        for stream in streams {
            stream.accumulate(input)?;
        }
        input.block.operations.clear();
        Ok(())
    }

    fn accumulate(&mut self, input: &Trace) -> Result<(), Error> {
        // Depths belong to compute addresses, not logical qubits. Keep them
        // across evictions and chunk boundaries, just as in the placed trace.
        let width = self.placement.grow(input.compute_qubits());
        self.depths.resize(width, 0);
        for op in &input.block.operations {
            let Operation::GateOperation(gate) = op else {
                unreachable!("only flat traces are streamed")
            };
            self.placement.map_gate(gate, &mut self.mapped)?;
            super::PSSPC::accumulate_gate(
                gate.id,
                &self.mapped,
                &gate.params,
                &mut self.counts,
                &mut self.depths,
            )?;
        }
        // PSSPC charges transfers without changing rotation depths. No transfer
        // gates were emitted, so copy the cumulative totals rather than adding them.
        self.counts.read_from_memory = self.placement.reads;
        self.counts.write_to_memory = self.placement.writes;
        Ok(())
    }

    pub(crate) fn finish(self, policies: &[super::PSSPC]) -> Result<Vec<Trace>, Error> {
        let mut input = Trace::new(self.depths.len() as u64);
        if self.placement.peak_memory > 0 {
            input.set_memory_qubits(self.placement.peak_memory);
        }
        let logical_qubits = super::PSSPC::layout_qubits(&input)?;
        policies
            .iter()
            .map(|p| p.get_trace(&input, &self.counts, logical_qubits))
            .collect()
    }
}

impl FlatLru {
    fn new(capacity: u64) -> Self {
        Self {
            slots: vec![Slot::default()],
            locations: Vec::new(),
            stored: 0,
            peak_memory: 0,
            reads: 0,
            writes: 0,
            capacity,
        }
    }

    /// The input width is the peak seen so far. Size storage from that peak,
    /// not from the requested capacity, which may be much larger.
    fn grow(&mut self, width: u64) -> usize {
        self.locations.resize(
            usize::try_from(width).expect("live qubit count fits usize"),
            Location::New,
        );
        usize::try_from(self.capacity.min(width)).expect("compute width fits usize")
    }

    fn map_gate(&mut self, gate: &crate::trace::Gate, mapped: &mut Vec<u64>) -> Result<(), Error> {
        // Only count distinct operands when the raw count might exceed capacity.
        // Reject an impossible gate before changing any placement state.
        if gate.qubits.len() as u64 > self.capacity {
            let arity = gate.qubits.iter().collect::<FxHashSet<_>>().len() as u64;
            if arity > self.capacity {
                return Err(Error::GateArityExceedsCapacity {
                    id: gate.id,
                    arity,
                    capacity: self.capacity,
                });
            }
        }
        // Match the materialized transform's access order, but protect the
        // entire gate, including operands we have not visited yet.
        mapped.clear();
        for &q in &gate.qubits {
            let slot = self.place(q, &gate.qubits);
            self.touch(slot);
            mapped.push((slot - 1) as u64);
        }
        Ok(())
    }

    fn place(&mut self, q: u64, operands: &[u64]) -> usize {
        let index = usize::try_from(q).expect("trace qubit fits usize");
        if let Location::Resident(slot) = self.locations[index] {
            return slot;
        }
        let slot = if self.slots.len() as u64 <= self.capacity {
            self.slots.push(Slot::default());
            self.slots.len() - 1
        } else {
            // The distinct-arity check guarantees an unprotected victim.
            let mut victim = self.slots[0].newer;
            while operands.contains(&self.slots[victim].qubit) {
                victim = self.slots[victim].newer;
            }
            let evicted =
                usize::try_from(self.slots[victim].qubit).expect("trace qubit fits usize");
            self.locations[evicted] = Location::Stored;
            self.writes += 1;
            // The write precedes the read, so both memory slots can be live.
            self.stored += 1;
            self.peak_memory = self.peak_memory.max(self.stored);
            victim
        };
        if matches!(self.locations[index], Location::Stored) {
            self.reads += 1;
            self.stored -= 1;
        }
        self.locations[index] = Location::Resident(slot);
        self.slots[slot].qubit = q;
        slot
    }

    /// Move the slot to the newest end. An eviction reuses the victim's
    /// links, whereas a newly allocated slot starts outside the list.
    fn touch(&mut self, slot: usize) {
        if self.slots[0].older == slot {
            return;
        }
        // A slot that is neither newest nor newly allocated has a successor.
        let newer = self.slots[slot].newer;
        if newer != 0 {
            let older = self.slots[slot].older;
            self.slots[older].newer = newer;
            self.slots[newer].older = older;
        }
        // On the first insertion, `last` is the sentinel, so this also
        // establishes the oldest slot without a separate empty-list case.
        let last = self.slots[0].older;
        self.slots[last].newer = slot;
        self.slots[slot].older = last;
        self.slots[slot].newer = 0;
        self.slots[0].older = slot;
    }
}

impl TraceTransform for DynamicMemoryCompute {
    fn transform(&self, trace: &Trace) -> Result<Trace, Error> {
        let mapped = trace.block.has_mapping();
        if trace.has_memory_qubits() || (mapped && trace.physical_addresses) {
            return Err(Error::UnsupportedInstruction {
                id: MEMORY,
                name: "DynamicMemory",
            });
        }

        let capacity = self.effective_capacity(trace);

        if capacity >= trace.compute_qubits() {
            let mut full = trace.clone();
            if mapped {
                mapped_loop::validate(&trace.block, trace.compute_qubits())?;
                full.block.checked_gate_count()?;
                full.mapped_counts = Some(Default::default());
            }
            return Ok(full);
        }

        if mapped && self.eviction_strategy != EvictionStrategy::LeastRecentlyUsed {
            return Err(Error::UnsupportedInstruction {
                id: MEMORY,
                name: "non-LRU placement of changing temporary IDs",
            });
        }
        if capacity == 0 {
            return Err(Error::ZeroComputeCapacity);
        }

        let mut transformed = trace.clone_empty(Some(capacity));
        let mut state = TransformState::new(capacity, self.eviction_strategy, &trace.block);
        if self.eviction_strategy == EvictionStrategy::LeastRecentlyUsed && !state.keep_resident {
            let stored = mapped_loop::validate(&trace.block, trace.compute_qubits())?;
            // Allow a cold pass, a scratch-allocation pass, and the steady
            // template, with bounded extra work for nested warmups.
            state.remaining_work = stored.saturating_mul(3).saturating_add(65_536);
        }

        match trace.block.repetitions {
            0 => return Ok(transformed),
            1 => process_block(
                &mut state,
                &trace.block,
                transformed.root_block_mut(),
                capacity,
                None,
            )?,
            _ => process_loop(
                &mut state,
                &trace.block,
                transformed.root_block_mut(),
                capacity,
            )?,
        }

        let memory_qubits = state.next_memory_id - capacity;
        if memory_qubits > 0 {
            transformed.set_memory_qubits(memory_qubits);
            transformed.physical_addresses =
                self.eviction_strategy == EvictionStrategy::LeastRecentlyUsed;
        }
        if transformed.block.has_mapping() {
            transformed.physical_addresses = true;
            transformed.block.checked_gate_count()?;
            transformed.mapped_counts = Some(Default::default());
        }

        Ok(transformed)
    }
}

fn loops_fit(block: &Block, capacity: u64) -> bool {
    if block.repetitions != 1 {
        return fits_in_compute(block, &mut FxHashSet::default(), capacity);
    }
    block.operations.iter().all(|op| match op {
        Operation::MappedBlockOperation(..) => false,
        Operation::GateOperation(_) => true,
        Operation::BlockOperation(inner) if inner.repetitions == 1 => loops_fit(inner, capacity),
        Operation::BlockOperation(inner) => {
            fits_in_compute(inner, &mut FxHashSet::default(), capacity)
        }
    })
}

fn fits_in_compute(block: &Block, qubits: &mut FxHashSet<u64>, capacity: u64) -> bool {
    block.repetitions == 0
        || block.operations.iter().all(|op| match op {
            Operation::MappedBlockOperation(..) => false,
            Operation::GateOperation(gate) => {
                qubits.extend(&gate.qubits);
                qubits.len() as u64 <= capacity
            }
            Operation::BlockOperation(inner) => fits_in_compute(inner, qubits, capacity),
        })
}

/// For a resident loop, send transfers from the entire subtree to `prologue`.
#[expect(clippy::cast_possible_truncation)]
fn process_block(
    state: &mut TransformState,
    input: &Block,
    output: &mut Block,
    capacity: u64,
    mut prologue: Option<&mut Block>,
) -> Result<(), Error> {
    for op in &input.operations {
        state.remaining_work = state
            .remaining_work
            .checked_sub(1)
            .ok_or(Error::PlacementExpansionLimit)?;
        match op {
            Operation::MappedBlockOperation(inner, step) => {
                mapped_loop::process(state, inner, output, capacity, Some(step))?;
            }
            Operation::GateOperation(gate) => {
                let needed: FxHashSet<u64> = gate.qubits.iter().copied().collect();

                if needed.len() as u64 > capacity {
                    return Err(Error::GateArityExceedsCapacity {
                        id: gate.id,
                        arity: needed.len() as u64,
                        capacity,
                    });
                }

                // Bring every qubit needed by this gate into the compute area.
                let transfers = prologue.as_deref_mut().unwrap_or(output);
                for &qubit in &gate.qubits {
                    // Skip qubits that are already in the compute area.
                    if state.qubit_to_slot.contains_key(&qubit) {
                        state.eviction_tracker.touch(qubit);
                        continue;
                    }

                    let is_new = state.known_qubits.insert(qubit);

                    let slot = if let Some(s) = find_free_slot(&state.slot_to_qubit) {
                        s
                    } else {
                        let evicted = state
                            .eviction_tracker
                            .pick_eviction(&state.slot_to_qubit, &needed);
                        let evict_slot = *state
                            .qubit_to_slot
                            .get(&evicted)
                            .expect("evicted qubit must be in compute");

                        let mem = allocate_memory_slot(
                            &mut state.free_memory_slots,
                            &mut state.next_memory_id,
                        );
                        transfers.add_operation(WRITE_TO_MEMORY, vec![evict_slot, mem], vec![]);
                        state.qubit_to_memory.insert(evicted, mem);
                        state.qubit_to_slot.remove(&evicted);
                        state.slot_to_qubit[evict_slot as usize] = None;
                        state.eviction_tracker.remove(evicted);

                        evict_slot
                    };

                    if is_new {
                        // First encounter: place directly (lazy placement).
                    } else {
                        // Previously evicted — read back from memory.
                        let mem_location = state
                            .qubit_to_memory
                            .remove(&qubit)
                            .expect("qubit must be in memory");
                        transfers.add_operation(READ_FROM_MEMORY, vec![mem_location, slot], vec![]);
                        state.free_memory_slots.push(mem_location);
                    }

                    state.slot_to_qubit[slot as usize] = Some(qubit);
                    state.qubit_to_slot.insert(qubit, slot);
                    state.eviction_tracker.touch(qubit);
                }

                // Emit the gate with remapped compute-slot qubit IDs.
                let mapped_qubits: Vec<u64> = gate
                    .qubits
                    .iter()
                    .map(|q| {
                        *state
                            .qubit_to_slot
                            .get(q)
                            .expect("qubit must be in compute area")
                    })
                    .collect();
                output.add_operation(gate.id, mapped_qubits, gate.params.clone());
            }

            Operation::BlockOperation(inner) if inner.repetitions == 0 => {}
            Operation::BlockOperation(inner) if inner.repetitions == 1 || prologue.is_some() => {
                process_block(
                    state,
                    inner,
                    output.add_block(inner.repetitions),
                    capacity,
                    prologue.as_deref_mut(),
                )?;
            }
            Operation::BlockOperation(inner) => process_loop(state, inner, output, capacity)?,
        }
    }
    Ok(())
}

fn process_loop(
    state: &mut TransformState,
    inner: &Block,
    output: &mut Block,
    capacity: u64,
) -> Result<(), Error> {
    if state.keep_resident {
        // LRU cannot evict an operand already touched in this loop: an
        // older, untouched victim exists for every miss. Transfers thus
        // precede the first use of their slots and can run once outside
        // the loop. One pass also gives the final last-use order.
        let mut body = Block {
            repetitions: inner.repetitions,
            ..Block::default()
        };
        process_block(state, inner, &mut body, capacity, Some(output))?;
        output.operations.push(Operation::BlockOperation(body));
        return Ok(());
    }
    if matches!(state.eviction_tracker, EvictionTracker::Lru(_)) {
        return mapped_loop::process(state, inner, output, capacity, None);
    }
    // Other eviction strategies do not necessarily stabilize in LRU order.
    let entry = state.clone();

    let out_inner = output.add_block(inner.repetitions);
    process_block(state, inner, out_inner, capacity, None)?;

    // Append restore operations *inside* the repeated block so
    // they execute at the end of every iteration.
    emit_restore(state, &entry, out_inner, capacity);

    // Collect memory locations for qubits first encountered
    // inside this block (they were written to memory during
    // restore).
    let new_qubit_memory: Vec<(u64, u64)> = state
        .known_qubits
        .iter()
        .filter(|q| !entry.known_qubits.contains(q))
        .filter_map(|q| state.qubit_to_memory.get(q).map(|m| (*q, *m)))
        .collect();

    // Reset compute / memory layout to entry state.
    state.slot_to_qubit = entry.slot_to_qubit;
    state.qubit_to_slot = entry.qubit_to_slot;
    state.qubit_to_memory = entry.qubit_to_memory;
    state.eviction_tracker = entry.eviction_tracker;

    // Persist memory locations for newly introduced qubits so
    // they remain reachable after the block.
    for (q, mem) in &new_qubit_memory {
        state.qubit_to_memory.insert(*q, *mem);
    }

    // Rebuild free list to maintain the invariant that no
    // occupied memory location appears in the free pool.
    let occupied: FxHashSet<u64> = state.qubit_to_memory.values().copied().collect();
    state.free_memory_slots = (capacity..state.next_memory_id)
        .filter(|id| !occupied.contains(id))
        .collect();
    Ok(())
}

/// Emit `WRITE_TO_MEMORY` / `READ_FROM_MEMORY` operations into `block` that
/// restore the compute-area layout to `entry`.
///
/// Phase 1 writes all "displaced" qubits (in compute but not at their entry
/// slot) to **fresh** memory locations.  This avoids clobbering memory
/// locations that Phase 2 reads from.
///
/// Phase 2 reads every entry qubit that is missing from its slot back from
/// wherever it currently resides in memory.
#[expect(clippy::cast_possible_truncation)]
fn emit_restore(
    state: &mut TransformState,
    entry: &TransformState,
    block: &mut Block,
    capacity: u64,
) {
    // Phase 1: evict displaced qubits to fresh memory.
    for slot in 0..capacity as usize {
        let current_q = state.slot_to_qubit[slot];
        let entry_q = entry.slot_to_qubit[slot];

        if current_q == entry_q {
            continue;
        }

        if let Some(q) = current_q {
            // Always allocate a fresh memory slot to avoid overwriting a
            // location that Phase 2 will read from.
            let mem = allocate_memory_slot(&mut state.free_memory_slots, &mut state.next_memory_id);
            block.add_operation(WRITE_TO_MEMORY, vec![slot as u64, mem], vec![]);
            state.qubit_to_memory.insert(q, mem);
            state.qubit_to_slot.remove(&q);
            state.slot_to_qubit[slot] = None;
        }
    }

    // Phase 2: load entry qubits back into their slots.
    for slot in 0..capacity as usize {
        let entry_q = entry.slot_to_qubit[slot];

        if state.slot_to_qubit[slot] == entry_q {
            continue;
        }

        if let Some(q) = entry_q {
            let mem = state
                .qubit_to_memory
                .remove(&q)
                .expect("entry qubit must be in memory for restore");
            block.add_operation(READ_FROM_MEMORY, vec![mem, slot as u64], vec![]);
            state.free_memory_slots.push(mem);
            state.slot_to_qubit[slot] = Some(q);
            state.qubit_to_slot.insert(q, slot as u64);
        }
    }
}

/// Return the index of the first empty compute slot, if any.
fn find_free_slot(slot_to_qubit: &[Option<u64>]) -> Option<u64> {
    slot_to_qubit
        .iter()
        .position(Option::is_none)
        .map(|i| i as u64)
}

/// Allocate a memory location, reusing a freed one when possible.
fn allocate_memory_slot(free_memory_slots: &mut Vec<u64>, next_memory_id: &mut u64) -> u64 {
    if let Some(slot) = free_memory_slots.pop() {
        slot
    } else {
        let slot = *next_memory_id;
        *next_memory_id += 1;
        slot
    }
}
