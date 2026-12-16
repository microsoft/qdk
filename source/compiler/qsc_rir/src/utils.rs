// Copyright (c) Microsoft Corporation.
// Licensed under the MIT License.

use std::collections::VecDeque;

use crate::rir::{
    Block, BlockId, Callable, Instruction, Operand, OperandMapping, Program, Variable, VariableId,
};
use qsc_data_structures::index_map::IndexMap;
use rustc_hash::{FxHashMap, FxHashSet};

/// Given a block, return the block IDs of its successors.
#[must_use]
pub(crate) fn get_block_successors(block: &Block) -> Vec<BlockId> {
    let mut successors = Vec::new();
    // Assume that the block is well-formed and that terminators only appear as the last instruction.
    match &block
        .0
        .last()
        .expect("block should have at least one instruction")
    {
        Instruction::Branch(_, target1, target2, _) => {
            successors.push(*target1);
            successors.push(*target2);
        }
        Instruction::Jump(target) => successors.push(*target),
        _ => {}
    }
    successors
}

#[must_use]
pub fn get_callable_blocks(callable: &Callable, program: &Program) -> Vec<BlockId> {
    let Some(entry) = callable.body else {
        return Vec::new();
    };
    let mut blocks_to_visit = VecDeque::default();
    blocks_to_visit.push_front(entry);
    let mut blocks_visited = FxHashSet::default();
    while let Some(block_id) = blocks_to_visit.pop_front() {
        if !blocks_visited.insert(block_id) {
            continue;
        }
        let block = program.get_block(block_id);
        for successor in get_block_successors(block) {
            blocks_to_visit.push_front(successor);
        }
    }
    let mut blocks = blocks_visited.into_iter().collect::<Vec<_>>();
    blocks.sort_unstable();
    blocks
}

/// Given a program, return a map from block IDs to the block IDs of their predecessors.
/// The vectors used as values in the map are sorted in ascending order, ensuring that block ids
/// for predecessors are listed lowest to highest.
#[must_use]
pub(crate) fn build_predecessors_map(
    program: &Program,
    validate_dag: bool,
) -> IndexMap<BlockId, Vec<BlockId>> {
    let mut preds: IndexMap<BlockId, Vec<BlockId>> = IndexMap::default();

    for (block_id, block) in program.blocks.iter() {
        for successor in get_block_successors(block) {
            assert!(
                !validate_dag || successor >= block_id,
                "after remapping of a DAG, successors should have greater block IDs than their predecessors"
            );
            if let Some(preds_list) = preds.get_mut(successor) {
                preds_list.push(block_id);
            } else {
                preds.insert(successor, vec![block_id]);
            }
        }
    }

    for preds_list in preds.values_mut() {
        preds_list.sort_unstable();
    }

    preds
}

#[must_use]
pub(crate) fn get_variable_assignments(
    program: &Program,
) -> IndexMap<VariableId, (BlockId, usize)> {
    let mut assignments = IndexMap::default();
    let mut has_store = false;
    let mut has_phi = false;
    for (block_id, block) in program.blocks.iter() {
        for (idx, instr) in block.0.iter().enumerate() {
            match instr {
                Instruction::Call(_, _, Some(var), _)
                | Instruction::Convert(_, var)
                | Instruction::Add(_, _, var)
                | Instruction::Sub(_, _, var)
                | Instruction::Mul(_, _, var)
                | Instruction::Sdiv(_, _, var)
                | Instruction::Srem(_, _, var)
                | Instruction::Shl(_, _, var)
                | Instruction::Ashr(_, _, var)
                | Instruction::Fadd(_, _, var)
                | Instruction::Fsub(_, _, var)
                | Instruction::Fmul(_, _, var)
                | Instruction::Fdiv(_, _, var)
                | Instruction::Frem(_, _, var)
                | Instruction::Fcmp(_, _, _, var)
                | Instruction::Icmp(_, _, _, var)
                | Instruction::LogicalNot(_, var)
                | Instruction::LogicalAnd(_, _, var)
                | Instruction::LogicalOr(_, _, var)
                | Instruction::BitwiseNot(_, var)
                | Instruction::BitwiseAnd(_, _, var)
                | Instruction::BitwiseOr(_, _, var)
                | Instruction::BitwiseXor(_, _, var)
                | Instruction::Phi(_, var) => {
                    assert!(
                        !assignments.contains_key(var.variable_id),
                        "Duplicate assignment to {:?} in {block_id:?}, instruction {idx}",
                        var.variable_id
                    );
                    has_phi |= matches!(instr, Instruction::Phi(_, _));
                    assignments.insert(var.variable_id, (block_id, idx));
                }
                Instruction::Store(_, var)
                | Instruction::StoreArray(_, var)
                | Instruction::Alloca(var)
                | Instruction::Load(_, var)
                | Instruction::Index(_, _, var) => {
                    has_store = true;
                    assignments.insert(var.variable_id, (block_id, idx));
                }

                Instruction::Call(_, _, None, _)
                | Instruction::Jump(..)
                | Instruction::Branch(..)
                | Instruction::Return(..) => {}
            }
        }
    }
    assert!(
        !(has_store && has_phi),
        "Program has both store and phi instructions."
    );
    assignments
}

// Propagates stored variables through a block, tracking the latest stored value and replacing
// usage of the variable with the stored value.
pub(crate) fn map_variable_use_in_block(
    block: &mut Block,
    var_map: &mut FxHashMap<VariableId, OperandMapping>,
    var_stor_to_keep: &FxHashSet<VariableId>,
    used_vars: Option<&FxHashSet<VariableId>>,
    next_var_id: &mut VariableId,
) {
    // Variables that already received a point-in-time copy through a load in this block.
    let mut copied_vars = FxHashSet::default();
    let mut reverse_deep_map = populate_reverse_deep_map(var_map);

    let instrs = std::mem::take(&mut block.0);

    for mut instr in instrs {
        match &mut instr {
            Instruction::Store(operand, var) => {
                if !used_vars.is_none_or(|uv| uv.contains(&var.variable_id)) {
                    // We were given a set of used variables that is missing the variable being stored, so this store is unnecessary.
                    // Continue to drop it from the block.
                    continue;
                }
                if var_stor_to_keep.contains(&var.variable_id) {
                    // The variable we are storing into is in the set of stored variables to keep,
                    // so we must remove any prior mapping that might exist and keep the store.
                    // We also update the operand being read for the store instruction with its current mapped value.
                    *operand = operand.mapped(var_map);
                    var_map.remove(&var.variable_id);
                } else if let Operand::Variable(mapped_var) = operand.mapped(var_map)
                    && var_stor_to_keep.contains(&mapped_var.variable_id)
                {
                    // ...otherwise, if the variable we are are reading from in this store instruction is tracked as a variable whose stores must be kept,
                    // meaning its value may change over time, and the variable written to by this store instruction is used later in the program,
                    // then this store instruction represents a copy of the target value at this point in the program.
                    // However, if we preserve the current store instruction then the variable we are storing into needs a backing allocation that will
                    // be inserted by later (along with corresponding load instructions) by later passes, causing unnecessary memory operations.
                    // Instead, we replace the store instruction with a direct load from the mapped variable to create a copy without needing additional
                    // allocated memory. This is safe at this point in compilation because RIR does not track the difference between a pointer
                    // and a non-pointer variable, so `Store i64 %v1, i64 %v2` can be safely replaced with `%v2 = Load i64 %v1`, then further optimized by later passes.
                    if copied_vars.insert(var.variable_id) {
                        block.0.push(Instruction::Load(mapped_var, *var));
                        var_map.remove(&var.variable_id);
                    } else {
                        // Earlier reads of this variable, including aliases of it, still refer to the previous copy,
                        // so load into a new variable and map this one to it instead of redefining it.
                        let copy = Variable {
                            variable_id: *next_var_id,
                            ty: var.ty,
                        };
                        *next_var_id = next_var_id.successor();
                        block.0.push(Instruction::Load(mapped_var, copy));
                        update_variable_mapping(
                            var_map,
                            &mut reverse_deep_map,
                            &Operand::Variable(copy),
                            var,
                        );
                    }
                    continue;
                } else {
                    // Otherwise, update the variable mappings and skip this store instruction, propagating the known
                    // mapped value into the later instructions.
                    update_variable_mapping(var_map, &mut reverse_deep_map, operand, var);
                    continue;
                }
            }
            Instruction::Load(src, dst) => {
                update_variable_mapping(
                    var_map,
                    &mut reverse_deep_map,
                    &Operand::Variable(*src),
                    dst,
                );
                continue;
            }
            Instruction::StoreArray(operand, var) => {
                if var_stor_to_keep.contains(&var.variable_id) {
                    // Only keep stores to variables that are in the set to keep.
                    *operand = operand.iter().map(|op| op.mapped(var_map)).collect();
                } else {
                    // Otherwise drop the store array by continuing the loop.
                    continue;
                }
            }

            // Replace any arguments with the new values of stored variables.
            Instruction::Call(_, args, _, _) => {
                *args = args.iter().map(|arg| arg.mapped(var_map)).collect();
            }

            // Replace the branch condition with the new value of the variable.
            Instruction::Branch(var, _, _, _) => {
                *var = var.map_to_variable(var_map);
            }

            Instruction::Convert(operand, var) => {
                *operand = operand.mapped(var_map);
                *var = var.map_to_variable(var_map);
            }

            // Two variable instructions, replace left and right operands with new values.
            Instruction::Add(lhs, rhs, _)
            | Instruction::Sub(lhs, rhs, _)
            | Instruction::Mul(lhs, rhs, _)
            | Instruction::Sdiv(lhs, rhs, _)
            | Instruction::Srem(lhs, rhs, _)
            | Instruction::Shl(lhs, rhs, _)
            | Instruction::Ashr(lhs, rhs, _)
            | Instruction::Fadd(lhs, rhs, _)
            | Instruction::Fsub(lhs, rhs, _)
            | Instruction::Fmul(lhs, rhs, _)
            | Instruction::Fdiv(lhs, rhs, _)
            | Instruction::Frem(lhs, rhs, _)
            | Instruction::Fcmp(_, lhs, rhs, _)
            | Instruction::Icmp(_, lhs, rhs, _)
            | Instruction::LogicalAnd(lhs, rhs, _)
            | Instruction::LogicalOr(lhs, rhs, _)
            | Instruction::BitwiseAnd(lhs, rhs, _)
            | Instruction::BitwiseOr(lhs, rhs, _)
            | Instruction::BitwiseXor(lhs, rhs, _)
            | Instruction::Index(lhs, rhs, _) => {
                *lhs = lhs.mapped(var_map);
                *rhs = rhs.mapped(var_map);
            }

            // Single variable instructions, replace operand with new value.
            Instruction::BitwiseNot(operand, _)
            | Instruction::LogicalNot(operand, _)
            | Instruction::Return(Some(operand)) => {
                *operand = operand.mapped(var_map);
            }

            // Phi nodes are handled separately in the SSA transformation, but need to be passed through
            // like the unconditional terminators.
            Instruction::Phi(..) | Instruction::Jump(..) | Instruction::Return(None) => {}

            Instruction::Alloca(..) => {
                panic!("alloca not supported in variable mapping pass")
            }
        }
        block.0.push(instr);
    }
}

fn populate_reverse_deep_map(
    var_map: &FxHashMap<VariableId, OperandMapping>,
) -> FxHashMap<VariableId, FxHashSet<VariableId>> {
    let mut reverse_deep_map: FxHashMap<VariableId, FxHashSet<VariableId>> = FxHashMap::default();
    for (key, value) in var_map {
        if let OperandMapping::Deep(Operand::Variable(mapped_var)) = value {
            reverse_deep_map
                .entry(mapped_var.variable_id)
                .or_default()
                .insert(*key);
        }
    }
    reverse_deep_map
}

fn update_variable_mapping(
    var_map: &mut FxHashMap<VariableId, OperandMapping>,
    reverse_deep_map: &mut FxHashMap<VariableId, FxHashSet<VariableId>>,
    operand: &Operand,
    var: &Variable,
) {
    // Note this uses the mapped operand to make sure this variable points to whatever root literal or variable
    // this operand corresponds to at this point in the block. This makes the new variable respect a point-in-time
    // copy of the operand. However, it will create a mapping that matches the last mapping of the operand, ensuring
    // that a shallow mapping is not incorrectly treated as a deep mapping.
    let new_mapping = operand.terminal_mapping(var_map);
    let old_mapping = var_map.insert(var.variable_id, new_mapping);
    if let Some(OperandMapping::Deep(Operand::Variable(prior_var))) = old_mapping {
        reverse_deep_map
            .entry(prior_var.variable_id)
            .or_default()
            .remove(&var.variable_id);
    }
    if let OperandMapping::Deep(Operand::Variable(mapped_var)) = new_mapping {
        reverse_deep_map
            .entry(mapped_var.variable_id)
            .or_default()
            .insert(var.variable_id);
    }

    // For all existing deep mappings to this variable, downgrade them to shallow mappings.
    // This ensures those previous mappings represent the value at the time they were created, rather than the new value being stored.
    if let Some(deep_mappings) = reverse_deep_map.remove(&var.variable_id) {
        for mapped_var_id in deep_mappings {
            if let Some(mapping) = var_map.get_mut(&mapped_var_id)
                && let OperandMapping::Deep(Operand::Variable(existing)) = mapping
                && existing.variable_id == var.variable_id
            {
                *mapping = OperandMapping::Shallow(Operand::Variable(*existing));
            }
        }
    }
}

impl Operand {
    #[must_use]
    pub(crate) fn mapped(&self, var_map: &FxHashMap<VariableId, OperandMapping>) -> Operand {
        match self {
            Operand::Literal(_) => *self,
            Operand::Variable(var) => var.map_to_operand(var_map),
        }
    }

    /// Returns the terminal mapping for this operand, following the chain of variable mappings until a
    /// literal value, a terminal deep mapping, or a shallow mapping is reached.
    #[must_use]
    pub(crate) fn terminal_mapping(
        &self,
        var_map: &FxHashMap<VariableId, OperandMapping>,
    ) -> OperandMapping {
        match self {
            Operand::Literal(_) => OperandMapping::Deep(*self),
            Operand::Variable(var) => {
                let mut var = *var;
                while let Some(mapping) = var_map.get(&var.variable_id) {
                    if let Operand::Variable(new_var) = mapping.into() {
                        if new_var.variable_id == var.variable_id {
                            break;
                        }
                        var = new_var;
                        if mapping.is_shallow() {
                            return *mapping;
                        }
                    } else {
                        return *mapping;
                    }
                }
                OperandMapping::Deep(Operand::Variable(var))
            }
        }
    }
}

impl Variable {
    #[must_use]
    pub(crate) fn map_to_operand(self, var_map: &FxHashMap<VariableId, OperandMapping>) -> Operand {
        let mut var = self;
        while let Some(mapping) = var_map.get(&var.variable_id) {
            if let Operand::Variable(new_var) = mapping.into() {
                if new_var.variable_id == var.variable_id {
                    // The variable maps to itself, as happens when a live-in parameter is seeded as
                    // its own definition. It is already at its root, so stop following the chain.
                    break;
                }
                var = new_var;
                if mapping.is_shallow() {
                    // Stop following the chain for shallow mappings and use the current mapping as is.
                    break;
                }
            } else {
                return mapping.into();
            }
        }
        Operand::Variable(var)
    }

    #[must_use]
    pub(crate) fn map_to_variable(
        self,
        var_map: &FxHashMap<VariableId, OperandMapping>,
    ) -> Variable {
        let mut var = self;
        while let Some(mapping) = var_map.get(&var.variable_id) {
            let Operand::Variable(new_var) = mapping.into() else {
                panic!("literal not supported in this context");
            };
            if new_var.variable_id == var.variable_id {
                // The variable maps to itself, as happens when a live-in parameter is seeded as its
                // own definition. It is already at its root, so stop following the chain.
                break;
            }
            var = new_var;
            if mapping.is_shallow() {
                // Stop following the chain for shallow mappings and use the current mapping as is.
                break;
            }
        }
        var
    }
}
