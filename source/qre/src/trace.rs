// Copyright (c) Microsoft Corporation.
// Licensed under the MIT License.

use std::{
    borrow::Cow,
    fmt::{Display, Formatter},
    vec,
};

use rustc_hash::{FxHashMap, FxHashSet};
use serde::{Deserialize, Serialize};

use crate::{
    ConstraintBound, Encoding, Error, ErrorComposition, EstimationResult, FactoryResult, ISA,
    ISARequirements, Instruction, InstructionConstraint, LockedISA,
    property_keys::{
        LOGICAL_COMPUTE_QUBITS, LOGICAL_MEMORY_QUBITS, PHYSICAL_COMPUTE_QUBITS,
        PHYSICAL_FACTORY_QUBITS, PHYSICAL_MEMORY_QUBITS,
    },
};

mod estimation;
mod mapped_depth;
pub use estimation::{estimate_parallel, estimate_with_graph};

pub mod instruction_ids;
use instruction_ids::instruction_name;
#[cfg(test)]
mod tests;

mod transforms;
pub use transforms::{
    ComputeCapacity, DynamicMemoryCompute, EvictionStrategy, LatticeSurgery, PSSPC, TraceTransform,
    Unmemory,
};

// Older readers expect an integer and must reject physical addresses rather
// than silently interpret them as logical qubit IDs.
#[derive(Clone, Copy, Serialize, Deserialize)]
#[serde(untagged)]
enum MemoryQubits {
    Logical(u64),
    Physical { physical_addresses: u64 },
}

#[derive(Clone, Default, Serialize)]
pub struct Trace {
    block: Block,
    // Only freshly built, placed, or deserialized traces can enable reuse. Exposing a mutable block
    // disables it permanently, since Python block handles can outlive a call.
    #[serde(skip)]
    mapped_counts: Option<std::sync::OnceLock<Result<transforms::psspc::PSSPCCounts, Error>>>,
    base_error: f64,
    compute_qubits: u64,
    memory_qubits: Option<MemoryQubits>,
    resource_states: Option<FxHashMap<u64, u64>>,
    properties: FxHashMap<u64, Property>,
}

impl<'de> Deserialize<'de> for Trace {
    /// Accept legacy traces and check physical address domains before walking new traces.
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        use serde::de::Error as _;
        #[derive(Deserialize)]
        struct StoredTrace {
            block: Block,
            base_error: f64,
            compute_qubits: u64,
            memory_qubits: Option<MemoryQubits>,
            resource_states: Option<FxHashMap<u64, u64>>,
            properties: FxHashMap<u64, Property>,
        }
        let data = StoredTrace::deserialize(deserializer)?;
        let mapped = data.block.has_mapping();
        if mapped {
            // Only physical permutations can name memory slots.
            let domain = match data.memory_qubits {
                Some(MemoryQubits::Physical { physical_addresses }) => data
                    .compute_qubits
                    .checked_add(physical_addresses)
                    .ok_or_else(|| D::Error::custom("trace width overflow"))?,
                _ => data.compute_qubits,
            };
            data.block
                .validate_addresses(data.compute_qubits, domain)
                .map_err(D::Error::custom)?;
            data.block.checked_gate_count().map_err(D::Error::custom)?;
        }
        Ok(Self {
            block: data.block,
            mapped_counts: mapped.then(Default::default),
            base_error: data.base_error,
            compute_qubits: data.compute_qubits,
            memory_qubits: data.memory_qubits,
            resource_states: data.resource_states,
            properties: data.properties,
        })
    }
}

impl Trace {
    #[must_use]
    pub fn new(compute_qubits: u64) -> Self {
        Self {
            compute_qubits,
            ..Default::default()
        }
    }

    #[must_use]
    pub fn clone_empty(&self, compute_qubits: Option<u64>) -> Self {
        Self {
            block: Block::default(),
            mapped_counts: None,
            base_error: self.base_error,
            compute_qubits: compute_qubits.unwrap_or(self.compute_qubits),
            memory_qubits: self.memory_qubits().map(MemoryQubits::Logical),
            resource_states: self.resource_states.clone(),
            properties: self.properties.clone(),
        }
    }

    #[must_use]
    pub fn compute_qubits(&self) -> u64 {
        self.compute_qubits
    }

    pub fn set_compute_qubits(&mut self, compute_qubits: u64) {
        self.mapped_counts = None;
        self.compute_qubits = compute_qubits;
    }

    /// Finalize a builder-owned trace before any mutable block handles can escape.
    pub(crate) fn finish_build(mut self, width: u64, changing_ids: bool) -> Self {
        self.compute_qubits = width;
        self.mapped_counts = changing_ids.then(Default::default);
        self
    }

    pub fn add_operation(&mut self, id: u64, qubits: Vec<u64>, params: Vec<f64>) {
        self.root_block_mut().add_operation(id, qubits, params);
    }

    pub fn add_block(&mut self, repetitions: u64) -> &mut Block {
        self.root_block_mut().add_block(repetitions)
    }

    pub fn root_block_mut(&mut self) -> &mut Block {
        self.mapped_counts = None;
        &mut self.block
    }

    #[must_use]
    pub fn base_error(&self) -> f64 {
        self.base_error
    }

    pub fn increment_base_error(&mut self, amount: f64) {
        self.base_error += amount;
    }

    #[must_use]
    pub fn memory_qubits(&self) -> Option<u64> {
        // A placement can permute compute slots without allocating memory.
        if matches!(
            self.memory_qubits,
            Some(MemoryQubits::Physical {
                physical_addresses: 0
            })
        ) {
            return None;
        }
        self.memory_qubits.map(|memory| match memory {
            MemoryQubits::Logical(n)
            | MemoryQubits::Physical {
                physical_addresses: n,
            } => n,
        })
    }

    #[must_use]
    pub fn has_memory_qubits(&self) -> bool {
        self.memory_qubits().is_some()
    }

    pub fn set_memory_qubits(&mut self, qubits: u64) {
        self.mapped_counts = None;
        self.memory_qubits = Some(match self.memory_qubits {
            Some(MemoryQubits::Physical { .. }) => MemoryQubits::Physical {
                physical_addresses: qubits,
            },
            _ => MemoryQubits::Logical(qubits),
        });
    }

    pub fn increment_memory_qubits(&mut self, amount: u64) {
        if amount == 0 {
            return;
        }
        self.set_memory_qubits(self.memory_qubits().unwrap_or(0) + amount);
    }

    #[must_use]
    pub fn total_qubits(&self) -> u64 {
        self.compute_qubits + self.memory_qubits().unwrap_or(0)
    }

    pub fn increment_resource_state(&mut self, resource_id: u64, amount: u64) {
        if amount == 0 {
            return;
        }
        let states = self.resource_states.get_or_insert_with(FxHashMap::default);
        *states.entry(resource_id).or_default() += amount;
    }

    #[must_use]
    pub fn get_resource_states(&self) -> Option<&FxHashMap<u64, u64>> {
        self.resource_states.as_ref()
    }

    #[must_use]
    pub fn get_resource_state_count(&self, resource_id: u64) -> u64 {
        if let Some(states) = &self.resource_states
            && let Some(count) = states.get(&resource_id)
        {
            return *count;
        }
        0
    }

    pub fn set_property(&mut self, key: u64, value: Property) {
        self.properties.insert(key, value);
    }

    #[must_use]
    pub fn get_property(&self, key: u64) -> Option<&Property> {
        self.properties.get(&key)
    }

    #[must_use]
    pub fn has_property(&self, key: u64) -> bool {
        self.properties.contains_key(&key)
    }

    /// Visit stored gates with execution multiplicities. Operands are template
    /// addresses; use `walk_iter` for the physical operands of each execution.
    #[must_use]
    pub fn deep_iter(&self) -> TraceIterator<'_> {
        TraceIterator::new(&self.block)
    }

    /// Visit executed gates, borrowing fixed gates and owning relabeled gates.
    ///
    /// A repeated block can execute the same stored gate at different physical
    /// addresses. Returning `Cow` avoids retaining every distinct relabeling
    /// in the trace. Use `gate.as_ref()` for a temporary borrow, or replace
    /// `walk_iter().cloned()` with `walk_iter().map(|gate| gate.into_owned())`.
    #[must_use]
    pub fn walk_iter(&self) -> WalkIterator<'_> {
        WalkIterator::new(&self.block)
    }

    /// Returns the set of instruction IDs required by this trace, along with
    /// their arity constraints if available.  We take the actual arity from the
    /// instruction, and if we see instructions with the same ID but different
    /// arities, we mark them as variable arity in the returned requirements.
    /// If `max_error` is provided, also adds error rate constraints based on
    /// the instruction usage volume and the maximum allowed error.  These error
    /// rate constraints can be used for instruction pruning during estimation.
    #[allow(clippy::cast_precision_loss)]
    #[must_use]
    pub fn required_instruction_ids(&self, max_error: Option<f64>) -> ISARequirements {
        let mut constraints = FxHashMap::<u64, (InstructionConstraint, u64)>::default();

        let mut update_constraints = |id: u64, arity: u64, added_volume: u64| {
            constraints
                .entry(id)
                .and_modify(|(constraint, volume)| {
                    if let Some(prev_arity) = constraint.arity()
                        && prev_arity != arity
                    {
                        constraint.set_arity(None);
                    }
                    *volume += added_volume;
                })
                .or_insert({
                    let constraint =
                        InstructionConstraint::new(id, Encoding::Logical, Some(arity), None);
                    (constraint, added_volume)
                });
        };

        for (gate, mult) in self.deep_iter() {
            let arity = gate.qubits.len() as u64;
            update_constraints(gate.id, arity, mult * arity);
        }
        if let Some(ref rs) = self.resource_states {
            for (res_id, count) in rs {
                update_constraints(*res_id, 1, *count);
            }
        }
        if let Some(memory_qubits) = self.memory_qubits() {
            update_constraints(instruction_ids::MEMORY, memory_qubits, memory_qubits);
        }

        if let Some(max_error) = max_error {
            constraints
                .into_values()
                .map(|(mut c, volume)| {
                    c.set_error_rate(Some(ConstraintBound::less_equal(
                        max_error / (volume as f64),
                    )));
                    c
                })
                .collect()
        } else {
            constraints.into_values().map(|(c, _)| c).collect()
        }
    }

    #[must_use]
    pub fn depth(&self) -> u64 {
        self.block.depth()
    }

    #[must_use]
    pub fn num_gates(&self) -> u64 {
        self.deep_iter().map(|(_, m)| m).sum()
    }

    #[must_use]
    pub fn gate_counts(&self) -> FxHashMap<u64, u64> {
        let mut counts = FxHashMap::default();
        for (gate, mult) in self.deep_iter() {
            *counts.entry(gate.id).or_default() += mult;
        }
        counts
    }

    pub fn runtime(&self, locked: &LockedISA) -> Result<u64, Error> {
        if self.block.has_mapping() {
            return self.block.mapped_depth(&mut |gate, _| {
                let instr = get_instruction(locked, gate.id)?;
                Ok(Some(
                    instr.expect_time(Some(gate.qubits.len() as u64), &gate.params),
                ))
            });
        }
        Ok(self
            .block
            .depth_and_used(Some(&|op: &Gate| {
                let instr = get_instruction(locked, op.id)?;
                Ok(instr.expect_time(Some(op.qubits.len() as u64), &op.params))
            }))?
            .0)
    }

    #[allow(
        clippy::cast_precision_loss,
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        clippy::too_many_lines
    )]
    pub fn estimate(
        &self,
        isa: &ISA,
        max_error: Option<f64>,
        composition: ErrorComposition,
    ) -> Result<EstimationResult, Error> {
        let locked = isa.lock();
        let max_error = max_error.unwrap_or(1.0);

        if self.base_error > max_error {
            return Err(Error::MaximumErrorExceeded {
                actual_error: self.base_error,
                max_error,
            });
        }

        let mut result = EstimationResult::new();
        result.set_error_composition(composition);

        // base error starts with the error already present in the trace
        result.add_error(self.base_error, 1.0);

        // Counts how many magic state factories are needed per resource state ID
        let mut factories: FxHashMap<u64, u64> = FxHashMap::default();

        // This will track the number of physical qubits per logical qubit while
        // processing all the instructions.  Normally, we assume that the number
        // is always the same.
        let mut qubit_counts: Vec<f64> = vec![];

        // ------------------------------------------------------------------
        // Add errors from resource states. Allow callable error rates.
        // ------------------------------------------------------------------
        if let Some(resource_states) = &self.resource_states {
            for (state_id, count) in resource_states {
                let rate = get_error_rate_by_id(&locked, *state_id, &[])?;
                let actual_error = result.add_error(rate, *count as f64);
                if actual_error > max_error {
                    return Err(Error::MaximumErrorExceeded {
                        actual_error,
                        max_error,
                    });
                }
                factories.insert(*state_id, *count);
            }
        }

        // ------------------------------------------------------------------
        // Gate error accumulation using recursion over block structure.
        // Each block contributes repetitions * internal_gate_errors.
        // Missing instructions raise an error. Callable rates use arity.
        // ------------------------------------------------------------------
        for (gate, mult) in self.deep_iter() {
            let instr = get_instruction(&locked, gate.id)?;

            let arity = gate.qubits.len() as u64;

            let rate = instr.expect_error_rate(Some(arity), &gate.params);

            let qubit_count = instr.expect_space(Some(arity), &gate.params) as f64 / arity as f64;

            if let Err(i) = qubit_counts.binary_search_by(|qc| qc.total_cmp(&qubit_count)) {
                qubit_counts.insert(i, qubit_count);
            }

            let actual_error = result.add_error(rate, mult as f64);
            if actual_error > max_error {
                return Err(Error::MaximumErrorExceeded {
                    actual_error,
                    max_error,
                });
            }
        }

        let total_compute_qubits = (self.compute_qubits() as f64
            * qubit_counts.last().copied().unwrap_or(1.0))
        .ceil() as u64;
        result.add_qubits(total_compute_qubits);
        result.set_property(
            PHYSICAL_COMPUTE_QUBITS,
            Property::Int(total_compute_qubits.cast_signed()),
        );

        result.add_runtime(self.runtime(&locked)?);

        // ------------------------------------------------------------------
        // Factory overhead estimation. Each factory produces states at
        // a certain rate, so we need enough copies to meet the demand.
        // ------------------------------------------------------------------
        let mut total_factory_qubits = 0;
        for (factory, count) in &factories {
            let instr = get_instruction(&locked, *factory)?;
            let factory_time = get_time(instr, &[])?;
            let factory_space = get_space(instr, &[])?;
            let factory_error_rate = get_error_rate(instr, &[])?;
            let runs = result.runtime() / factory_time;

            if runs == 0 {
                return Err(Error::FactoryTimeExceedsAlgorithmRuntime {
                    id: *factory,
                    factory_time,
                    algorithm_runtime: result.runtime(),
                });
            }

            let copies = count.div_ceil(runs);

            total_factory_qubits += copies * factory_space;
            result.add_factory_result(
                *factory,
                FactoryResult::new(copies, runs, *count, factory_error_rate),
            );
        }
        result.add_qubits(total_factory_qubits);
        result.set_property(
            PHYSICAL_FACTORY_QUBITS,
            Property::Int(total_factory_qubits.cast_signed()),
        );

        // Memory qubits
        if let Some(memory_qubits) = self.memory_qubits() {
            // We need a MEMORY instruction in our ISA
            let memory = locked
                .get(&instruction_ids::MEMORY)
                .ok_or(Error::InstructionNotFound(instruction_ids::MEMORY))?;

            let memory_space = memory.expect_space(Some(memory_qubits), &[]);
            result.add_qubits(memory_space);
            result.set_property(
                PHYSICAL_MEMORY_QUBITS,
                Property::Int(memory_space.cast_signed()),
            );

            // The number of rounds for the memory qubits to stay alive with
            // respect to the total runtime of the algorithm.
            let rounds = result
                .runtime()
                .div_ceil(memory.expect_time(Some(memory_qubits), &[]));

            let actual_error = result.add_error(
                memory.expect_error_rate(Some(memory_qubits), &[]),
                rounds as f64,
            );
            if actual_error > max_error {
                return Err(Error::MaximumErrorExceeded {
                    actual_error,
                    max_error,
                });
            }
        }

        // Make main trace metrics properties to access them from the result
        result.set_property(
            LOGICAL_COMPUTE_QUBITS,
            Property::Int(self.compute_qubits.cast_signed()),
        );
        result.set_property(
            LOGICAL_MEMORY_QUBITS,
            Property::Int(self.memory_qubits().unwrap_or(0).cast_signed()),
        );

        // Copy properties from the trace to the result
        for (key, value) in &self.properties {
            result.set_property(*key, value.clone());
        }

        Ok(result)
    }
}

impl Display for Trace {
    fn fmt(&self, f: &mut Formatter<'_>) -> std::fmt::Result {
        writeln!(f, "@compute_qubits({})", self.compute_qubits())?;

        if let Some(memory_qubits) = self.memory_qubits() {
            writeln!(f, "@memory_qubits({memory_qubits})")?;
        }
        if self.base_error > 0.0 {
            writeln!(f, "@base_error({})", self.base_error)?;
        }
        if let Some(resource_states) = &self.resource_states {
            for (res_id, amount) in resource_states {
                writeln!(
                    f,
                    "@resource_state({}, {amount})",
                    instruction_name(*res_id).unwrap_or("??")
                )?;
            }
        }
        write!(f, "{}", self.block)
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[allow(
    clippy::enum_variant_names,
    reason = "variant names are serialized trace tags"
)]
pub enum Operation {
    GateOperation(Gate),
    BlockOperation(Block),
    // A distinct variant prevents old readers from silently ignoring relabeling.
    MappedBlockOperation(Block, Permutation),
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(try_from = "Vec<(u64, u64)>")]
pub struct Permutation(Vec<(u64, u64)>);

impl TryFrom<Vec<(u64, u64)>> for Permutation {
    type Error = &'static str;
    /// Keep fixed points until the enclosing trace has checked their bounds.
    fn try_from(mut map: Vec<(u64, u64)>) -> Result<Self, Self::Error> {
        map.sort_unstable();
        let mut targets: Vec<_> = map.iter().map(|&(_, to)| to).collect();
        targets.sort_unstable();
        targets.dedup();
        if !map.iter().map(|&(from, _)| from).eq(targets) {
            return Err("mapped block addresses must form a permutation");
        }
        Ok(Self(map))
    }
}

impl Permutation {
    /// Include labels reached only on subsequent iterations of an active cycle.
    fn close_cycles(&self, used: &mut FxHashSet<u64>) {
        for &(src, mut dst) in &self.0 {
            if used.contains(&src) {
                while used.insert(dst) {
                    dst = self.apply(dst);
                }
            }
        }
    }

    /// Drop complete cycles that cannot affect this operation's operands.
    fn active_cycles(&self, mut used: FxHashSet<u64>) -> Self {
        self.close_cycles(&mut used);
        Self(
            self.0
                .iter()
                .copied()
                .filter(|(q, _)| used.contains(q))
                .collect(),
        )
    }

    /// Resolve a physical label, treating absent entries as fixed points.
    pub(crate) fn apply(&self, q: u64) -> u64 {
        self.0
            .binary_search_by_key(&q, |&(from, _)| from)
            .map_or(q, |i| self.0[i].1)
    }

    /// Apply the inner loop's renaming before the enclosing one.
    fn compose(&self, inner: &Self) -> Self {
        let mut keys: Vec<_> = self.0.iter().chain(&inner.0).map(|&(q, _)| q).collect();
        keys.sort_unstable();
        keys.dedup();
        Self(
            keys.into_iter()
                .filter_map(|q| {
                    let dest = self.apply(inner.apply(q));
                    (q != dest).then_some((q, dest))
                })
                .collect(),
        )
    }

    /// Skip iterations by squaring the address permutation.
    pub(crate) fn power(&self, mut n: u64) -> Self {
        let mut result = Self(vec![]);
        let mut step = self.clone();
        while n > 0 {
            if n & 1 != 0 {
                result = step.compose(&result);
            }
            n >>= 1;
            if n > 0 {
                step = step.compose(&step);
            }
        }
        result
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Gate {
    id: u64,
    qubits: Vec<u64>,
    params: Vec<f64>,
}

impl Gate {
    #[must_use]
    pub fn id(&self) -> u64 {
        self.id
    }

    #[must_use]
    pub fn qubits(&self) -> &[u64] {
        &self.qubits
    }

    #[must_use]
    pub fn params(&self) -> &[f64] {
        &self.params
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Block {
    operations: Vec<Operation>,
    repetitions: u64,
}

impl Default for Block {
    fn default() -> Self {
        Self {
            operations: Vec::new(),
            repetitions: 1,
        }
    }
}

impl Block {
    /// Append a sampled body, preserving the ordinary representation for fixed IDs.
    pub(crate) fn add_repeat(
        &mut self,
        mut body: Self,
        repetitions: u64,
        step: Option<Permutation>,
    ) {
        if repetitions <= 1 {
            self.operations.append(&mut body.operations);
            return;
        }
        body.repetitions = repetitions;
        self.operations.push(match step {
            Some(p) if !p.0.is_empty() => Operation::MappedBlockOperation(body, p),
            _ => Operation::BlockOperation(body),
        });
    }

    /// Check the compute and memory domains of gates and permutations.
    fn validate_addresses(&self, compute: u64, total: u64) -> Result<(), &'static str> {
        for op in &self.operations {
            match op {
                Operation::MappedBlockOperation(b, p) => {
                    if p.0
                        .iter()
                        .any(|&(src, dst)| src >= total || (src < compute) != (dst < compute))
                    {
                        return Err(
                            "mapped block permutation exceeds allocation or crosses the compute boundary",
                        );
                    }
                    b.validate_addresses(compute, total)?;
                }
                Operation::BlockOperation(b) => b.validate_addresses(compute, total)?,
                Operation::GateOperation(g) => {
                    let valid = match (g.id, g.qubits.as_slice()) {
                        (instruction_ids::READ_FROM_MEMORY, [m, c])
                        | (instruction_ids::WRITE_TO_MEMORY, [c, m]) => {
                            *c < compute && (compute..total).contains(m)
                        }
                        (
                            instruction_ids::READ_FROM_MEMORY | instruction_ids::WRITE_TO_MEMORY,
                            _,
                        ) => false,
                        _ => g.qubits.iter().all(|&q| q < compute),
                    };
                    if !valid {
                        return Err("invalid physical operand in mapped trace");
                    }
                }
            }
        }
        Ok(())
    }

    fn executes_gates(&self) -> bool {
        self.repetitions != 0
            && self.operations.iter().any(|op| match op {
                Operation::GateOperation(_) => true,
                Operation::BlockOperation(b) | Operation::MappedBlockOperation(b, _) => {
                    b.executes_gates()
                }
            })
    }

    fn checked_gate_count(&self) -> Result<u64, Error> {
        if self.repetitions == 0 {
            return Ok(0);
        }
        let mut count = 0_u64;
        for op in &self.operations {
            let gates = match op {
                Operation::GateOperation(_) => 1,
                Operation::BlockOperation(b) | Operation::MappedBlockOperation(b, _) => {
                    b.checked_gate_count()?
                }
            };
            count = count.checked_add(gates).ok_or(Error::TraceOverflow)?;
        }
        count
            .checked_mul(self.repetitions)
            .ok_or(Error::TraceOverflow)
    }

    fn has_repetitions(&self) -> bool {
        self.operations.iter().any(|op| match op {
            Operation::MappedBlockOperation(..) => true,
            Operation::BlockOperation(b) => {
                b.repetitions > 1 || (b.repetitions == 1 && b.has_repetitions())
            }
            Operation::GateOperation(_) => false,
        })
    }

    /// Detect blocks that require iteration-specific operand labels.
    fn has_mapping(&self) -> bool {
        self.operations.iter().any(|op| match op {
            Operation::MappedBlockOperation(..) => true,
            Operation::BlockOperation(b) => b.has_mapping(),
            Operation::GateOperation(_) => false,
        })
    }

    pub fn add_operation(&mut self, id: u64, qubits: Vec<u64>, params: Vec<f64>) {
        self.operations
            .push(Operation::gate_operation(id, qubits, params));
    }

    pub fn add_block(&mut self, repetitions: u64) -> &mut Block {
        self.operations
            .push(Operation::block_operation(repetitions));

        match self.operations.last_mut() {
            Some(Operation::BlockOperation(b)) => b,
            _ => unreachable!("Last operation must be a block operation"),
        }
    }

    pub fn write(&self, f: &mut Formatter<'_>, indent: usize) -> std::fmt::Result {
        let indent_str = " ".repeat(indent);
        if self.repetitions == 1 {
            writeln!(f, "{indent_str}{{")?;
        } else {
            writeln!(f, "{indent_str}repeat {} {{", self.repetitions)?;
        }

        for op in &self.operations {
            match op {
                Operation::GateOperation(Gate { id, qubits, params }) => {
                    let name = instruction_name(*id).unwrap_or("??");
                    write!(f, "{indent_str}  {name}")?;
                    if !params.is_empty() {
                        write!(
                            f,
                            "({})",
                            params
                                .iter()
                                .map(f64::to_string)
                                .collect::<Vec<_>>()
                                .join(", ")
                        )?;
                    }
                    writeln!(
                        f,
                        "({})",
                        qubits
                            .iter()
                            .map(u64::to_string)
                            .collect::<Vec<_>>()
                            .join(", ")
                    )?;
                }
                Operation::BlockOperation(b) => {
                    b.write(f, indent + 2)?;
                }
                Operation::MappedBlockOperation(b, perm) => {
                    writeln!(f, "{indent_str}  @permute_after_iteration({:?})", perm.0)?;
                    b.write(f, indent + 2)?;
                }
            }
        }
        writeln!(f, "{indent_str}}}")
    }

    fn depth_and_used<FnDuration: Fn(&Gate) -> Result<u64, Error>>(
        &self,
        duration_fn: Option<&FnDuration>,
    ) -> Result<(u64, FxHashSet<u64>), Error> {
        let mut qubit_depths: FxHashMap<u64, u64> = FxHashMap::default();
        let mut all_used = FxHashSet::default();

        for op in &self.operations {
            match op {
                Operation::GateOperation(gate) => {
                    let start_time = gate
                        .qubits
                        .iter()
                        .filter_map(|q| qubit_depths.get(q))
                        .max()
                        .copied()
                        .unwrap_or(0);

                    let duration = match duration_fn {
                        Some(f) => f(gate)?,
                        _ => 1,
                    };

                    let end_time = start_time + duration;
                    for q in &gate.qubits {
                        qubit_depths.insert(*q, end_time);
                        all_used.insert(*q);
                    }
                }
                Operation::BlockOperation(block) | Operation::MappedBlockOperation(block, _) => {
                    let (duration, used) = block.depth_and_used(duration_fn)?;
                    if used.is_empty() {
                        continue;
                    }

                    let start_time = used
                        .iter()
                        .filter_map(|q| qubit_depths.get(q))
                        .max()
                        .copied()
                        .unwrap_or(0);

                    let end_time = start_time + duration;
                    for q in &used {
                        qubit_depths.insert(*q, end_time);
                    }
                    all_used.extend(used);
                }
            }
        }

        let max_depth = qubit_depths.values().max().copied().unwrap_or(0);
        Ok((max_depth * self.repetitions, all_used))
    }

    #[must_use]
    pub fn depth(&self) -> u64 {
        if self.has_mapping() {
            return self
                .mapped_depth(&mut |_, _| Ok(Some(1)))
                .expect("unit duration");
        }
        self.depth_and_used::<fn(&Gate) -> Result<u64, Error>>(None)
            .expect("Duration function is None")
            .0
    }
}

impl Display for Block {
    fn fmt(&self, f: &mut Formatter<'_>) -> std::fmt::Result {
        self.write(f, 0)
    }
}

impl Operation {
    fn gate_operation(id: u64, qubits: Vec<u64>, params: Vec<f64>) -> Self {
        Operation::GateOperation(Gate { id, qubits, params })
    }

    fn block_operation(repetitions: u64) -> Self {
        Operation::BlockOperation(Block {
            operations: Vec::new(),
            repetitions,
        })
    }
}

pub struct TraceIterator<'a> {
    stack: Vec<(std::slice::Iter<'a, Operation>, u64)>,
}

impl<'a> TraceIterator<'a> {
    fn new(block: &'a Block) -> Self {
        Self {
            stack: vec![(block.operations.iter(), block.repetitions)],
        }
    }
}

impl<'a> Iterator for TraceIterator<'a> {
    type Item = (&'a Gate, u64);

    fn next(&mut self) -> Option<Self::Item> {
        loop {
            let (iter, multiplier) = self.stack.last_mut()?;
            match iter.next() {
                Some(op) => match op {
                    Operation::GateOperation(g) => return Some((g, *multiplier)),
                    Operation::BlockOperation(block)
                    | Operation::MappedBlockOperation(block, _) => {
                        if !block.executes_gates() && block.repetitions != 0 {
                            continue;
                        }
                        let new_multiplier = *multiplier * block.repetitions;
                        self.stack.push((block.operations.iter(), new_multiplier));
                    }
                },
                _ => {
                    self.stack.pop();
                }
            }
        }
    }
}

pub struct WalkIterator<'a> {
    stack: Vec<WalkFrame<'a>>,
}

struct WalkFrame<'a> {
    block: &'a Block,
    index: usize,
    remaining: u64,
    step: Option<&'a Permutation>,
    labels: Permutation,
}

impl<'a> WalkIterator<'a> {
    fn new(block: &'a Block) -> Self {
        Self {
            stack: vec![WalkFrame {
                block,
                index: 0,
                remaining: if block.executes_gates() {
                    block.repetitions
                } else {
                    0
                },
                step: None,
                labels: Permutation(vec![]),
            }],
        }
    }
}

impl<'a> Iterator for WalkIterator<'a> {
    type Item = Cow<'a, Gate>;

    fn next(&mut self) -> Option<Self::Item> {
        loop {
            let frame = self.stack.last_mut()?;
            if frame.remaining == 0 || frame.block.operations.is_empty() {
                self.stack.pop();
            } else if let Some(op) = frame.block.operations.get(frame.index) {
                frame.index += 1;
                match op {
                    Operation::GateOperation(g) => {
                        if frame.labels.0.is_empty() {
                            return Some(Cow::Borrowed(g));
                        }
                        let mut gate = g.clone();
                        for q in &mut gate.qubits {
                            *q = frame.labels.apply(*q);
                        }
                        return Some(Cow::Owned(gate));
                    }
                    Operation::BlockOperation(block)
                    | Operation::MappedBlockOperation(block, _) => {
                        if !block.executes_gates() {
                            continue;
                        }
                        let labels = frame.labels.clone();
                        let step = if let Operation::MappedBlockOperation(_, perm) = op {
                            Some(perm)
                        } else {
                            None
                        };
                        self.stack.push(WalkFrame {
                            block,
                            index: 0,
                            remaining: block.repetitions,
                            step,
                            labels,
                        });
                    }
                }
            } else {
                frame.remaining -= 1;
                frame.index = 0;
                if frame.remaining > 0
                    && let Some(step) = frame.step
                {
                    frame.labels = frame.labels.compose(step);
                }
            }
        }
    }
}

#[derive(Clone, Serialize, Deserialize)]
pub enum Property {
    Bool(bool),
    Int(i64),
    Float(f64),
    Str(String),
}

impl Property {
    #[must_use]
    pub fn new_bool(b: bool) -> Self {
        Property::Bool(b)
    }

    #[must_use]
    pub fn new_int(i: i64) -> Self {
        Property::Int(i)
    }

    #[must_use]
    pub fn new_float(f: f64) -> Self {
        Property::Float(f)
    }

    #[must_use]
    pub fn new_str(s: String) -> Self {
        Property::Str(s)
    }

    #[must_use]
    pub fn as_bool(&self) -> Option<bool> {
        match self {
            Property::Bool(b) => Some(*b),
            _ => None,
        }
    }

    #[must_use]
    pub fn as_int(&self) -> Option<i64> {
        match self {
            Property::Int(i) => Some(*i),
            _ => None,
        }
    }

    #[must_use]
    pub fn as_float(&self) -> Option<f64> {
        match self {
            Property::Float(f) => Some(*f),
            _ => None,
        }
    }

    #[must_use]
    pub fn as_str(&self) -> Option<&str> {
        match self {
            Property::Str(s) => Some(s),
            _ => None,
        }
    }

    #[must_use]
    pub fn is_bool(&self) -> bool {
        matches!(self, Property::Bool(_))
    }

    #[must_use]
    pub fn is_int(&self) -> bool {
        matches!(self, Property::Int(_))
    }

    #[must_use]
    pub fn is_float(&self) -> bool {
        matches!(self, Property::Float(_))
    }

    #[must_use]
    pub fn is_str(&self) -> bool {
        matches!(self, Property::Str(_))
    }
}

impl Display for Property {
    fn fmt(&self, f: &mut Formatter<'_>) -> std::fmt::Result {
        match self {
            Property::Bool(b) => write!(f, "{b}"),
            Property::Int(i) => write!(f, "{i}"),
            Property::Float(fl) => write!(f, "{fl}"),
            Property::Str(s) => write!(f, "{s}"),
        }
    }
}

// Some helper functions to extract instructions and their metrics together with
// error handling

fn get_instruction<'a>(isa: &'a LockedISA<'_>, id: u64) -> Result<&'a Instruction, Error> {
    isa.get(&id).ok_or(Error::InstructionNotFound(id))
}

fn get_space(instruction: &Instruction, params: &[f64]) -> Result<u64, Error> {
    instruction
        .space(None, params)
        .ok_or(Error::CannotExtractSpace(instruction.id()))
}

fn get_time(instruction: &Instruction, params: &[f64]) -> Result<u64, Error> {
    instruction
        .time(None, params)
        .ok_or(Error::CannotExtractTime(instruction.id()))
}

fn get_error_rate(instruction: &Instruction, params: &[f64]) -> Result<f64, Error> {
    instruction
        .error_rate(None, params)
        .ok_or(Error::CannotExtractErrorRate(instruction.id()))
}

fn get_error_rate_by_id(isa: &LockedISA<'_>, id: u64, params: &[f64]) -> Result<f64, Error> {
    let instr = get_instruction(isa, id)?;
    instr
        .error_rate(None, params)
        .ok_or(Error::CannotExtractErrorRate(id))
}
