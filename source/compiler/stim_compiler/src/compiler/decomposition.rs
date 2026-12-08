// Copyright (c) Microsoft Corporation.
// Licensed under the MIT License.

use super::{
    Compiler, GENERATED_SPAN, QSharpOp, SectionKind, can_loop_without_records, repeat_sections,
    section_kind, worth_outlining,
};
use crate::{
    ast_builder::{build_intrinsic_call_stmt, build_qsharp_op_call_expr},
    semantic::{
        Block, InstructionKind, InstructionSpans, Item, Qubit, SingleQubitGateKind,
        ThreeQubitGateKind, TwoQubitGateKind,
    },
};
use qsc::ast::{
    self,
    builder::{
        build_arg_pat, build_operation_with_stmts, build_path_ident_expr, build_path_ident_ty,
        build_stmt_semi_from_expr,
    },
};
use rustc_hash::FxHashMap;

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub(super) enum Gate {
    Single(SingleQubitGateKind),
    Two(TwoQubitGateKind),
    Three(ThreeQubitGateKind),
}

impl Gate {
    fn helper_name(self) -> String {
        match self {
            Self::Single(kind) => format!("Stim_{kind:?}"),
            Self::Two(kind) => format!("Stim_{kind:?}"),
            Self::Three(kind) => format!("Stim_{kind:?}"),
        }
    }
}

/// Estimate static copies on full Adaptive, without emitting ASTs, assigning qubits, or
/// registering noise. Count a counted loop or an outlined gate run once, but count the
/// copies in measured rounds (including result-returning lambdas, which QIR inlines).
pub(super) fn count_gate_uses(items: &[Item], copies: u32, uses: &mut FxHashMap<Gate, u32>) {
    for item in items {
        match item {
            Item::Instruction(inst) => {
                let gate = match inst.kind {
                    InstructionKind::SingleQubitGate { gate, .. } => Gate::Single(gate),
                    InstructionKind::TwoQubitGate { gate, .. } => Gate::Two(gate),
                    InstructionKind::ThreeQubitGate { gate, .. } => Gate::Three(gate),
                    _ => continue,
                };
                let total = uses.entry(gate).or_default();
                *total = total.saturating_add(copies);
            }
            Item::Block(Block::SelectBlock { body, .. }) => count_gate_uses(body, copies, uses),
            Item::Block(Block::RepeatBlock { count, body, .. }) => {
                if *count == 0 {
                    continue;
                }
                if *count == 1 || body.iter().all(can_loop_without_records) {
                    count_gate_uses(body, copies, uses);
                } else {
                    for run in repeat_sections(body) {
                        let outlined =
                            section_kind(&run[0]) == SectionKind::Gates && worth_outlining(run);
                        count_gate_uses(
                            run,
                            if outlined {
                                copies
                            } else {
                                copies.saturating_mul(*count)
                            },
                            uses,
                        );
                    }
                }
            }
        }
    }
}

/// Emit the ordered primitive calls of a recipe, substituting either caller qubits (`qs[k]`)
/// or scalar helper parameters (`arg0`, `arg1`, ...).
fn primitive_calls<'a>(
    recipe: impl Iterator<Item = (QSharpOp, &'a [usize])>,
    mut operand: impl FnMut(usize) -> ast::Expr,
    spans: InstructionSpans,
) -> Vec<ast::Stmt> {
    recipe
        .map(|(op, positions)| {
            let args = positions.iter().copied().map(&mut operand).collect();
            build_stmt_semi_from_expr(build_qsharp_op_call_expr(
                op,
                args,
                spans.name_span,
                spans.instruction_span,
            ))
        })
        .collect()
}

impl Compiler<'_> {
    /// Inline the recipe or declare `operation Stim_GATE(arg0 : Qubit, ...) : Unit { ... }`
    /// once and emit `Stim_GATE(qs[a], ...);` at each source occurrence.
    pub(super) fn compile_gate_recipe<'a, const N: usize>(
        &mut self,
        gate: Gate,
        qubits: [Qubit; N],
        recipe: impl ExactSizeIterator<Item = (QSharpOp, &'a [usize])> + Clone,
        spans: InstructionSpans,
    ) -> Vec<ast::Stmt> {
        // Each additional copy replaces `len` primitive calls with one call. Leave a margin
        // for the definition, scalar operands, and return before introducing a helper.
        if recipe.len() < 2
            || u64::from(self.decomposition_uses[&gate] - 1) * ((recipe.len() - 1) as u64) < 16
        {
            return primitive_calls(recipe, |i| self.qubit_arg(qubits[i]), spans);
        }

        let name = gate.helper_name();
        self.symbols
            .declarations
            .entry(name.clone())
            .or_insert_with(|| {
                let params = (0..N)
                    .map(|i| {
                        build_arg_pat(
                            format!("arg{i}"),
                            GENERATED_SPAN,
                            build_path_ident_ty("Qubit"),
                        )
                    })
                    .collect();
                let body = primitive_calls(
                    recipe.clone(),
                    |i| build_path_ident_expr(format!("arg{i}"), GENERATED_SPAN, GENERATED_SPAN),
                    InstructionSpans {
                        instruction_span: GENERATED_SPAN,
                        name_span: GENERATED_SPAN,
                    },
                );
                build_operation_with_stmts(
                    &name,
                    params,
                    build_path_ident_ty("Unit"),
                    body,
                    GENERATED_SPAN,
                    false,
                )
            });

        // Some recipes touch the target before the controls. Bind in the original first-use
        // order, but pass arguments in canonical STIM order, independent of physical IDs.
        let mut args: [Option<ast::Expr>; N] = std::array::from_fn(|_| None);
        for (_, positions) in recipe {
            for &i in positions {
                args[i].get_or_insert_with(|| self.qubit_arg(qubits[i]));
            }
        }
        let args = args
            .into_iter()
            .map(|arg| arg.expect("a composite gate uses all its operands"))
            .collect();
        vec![build_intrinsic_call_stmt(
            &name,
            args,
            spans.name_span,
            spans.instruction_span,
        )]
    }
}
