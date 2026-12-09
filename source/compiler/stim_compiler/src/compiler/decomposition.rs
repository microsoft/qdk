// Copyright (c) Microsoft Corporation.
// Licensed under the MIT License.

use super::{
    Compiler, GENERATED_SPAN, QSharpOp, SectionKind, can_loop_without_records, repeat_sections,
    section_kind, worth_outlining,
};
use crate::{
    ast_builder::{build_intrinsic_call_stmt, build_qsharp_op_call_expr},
    parser::Pauli,
    semantic::{
        Block, InstructionKind, InstructionSpans, Item, PauliFactor, Qubit, SingleQubitGateKind,
        ThreeQubitGateKind, TwoQubitGateKind,
    },
};
use qsc::ast::{
    self,
    builder::{
        build_adj_functor, build_arg_pat, build_operation_with_stmts, build_path_ident_expr,
        build_path_ident_ty, build_stmt_semi_from_expr,
    },
};
use rustc_hash::FxHashMap;
use std::iter::once;

#[derive(PartialEq, Eq, Hash)]
pub(super) enum Gate {
    Single(SingleQubitGateKind),
    Two(TwoQubitGateKind),
    Three(ThreeQubitGateKind),
    /// Ordered axes after semantic canonicalization; neither wire IDs nor the product sign
    /// change the reversible basis circuit.
    MppBasis(Box<[Pauli]>),
}

impl Gate {
    fn mpp_basis(factors: &[PauliFactor]) -> Self {
        Self::MppBasis(factors.iter().map(|f| f.pauli).collect())
    }

    fn helper_name(&self) -> String {
        match self {
            Self::Single(kind) => format!("Stim_{kind:?}"),
            Self::Two(kind) => format!("Stim_{kind:?}"),
            Self::Three(kind) => format!("Stim_{kind:?}"),
            Self::MppBasis(axes) => format!(
                "Stim_MppBasis_{}",
                axes.iter().map(|axis| axis.as_str()).collect::<String>()
            ),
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
                let gate = match &inst.kind {
                    InstructionKind::SingleQubitGate { gate, .. } => Gate::Single(*gate),
                    InstructionKind::TwoQubitGate { gate, .. } => Gate::Two(*gate),
                    InstructionKind::ThreeQubitGate { gate, .. } => Gate::Three(*gate),
                    InstructionKind::PauliProductMeasurement { product, .. } => {
                        Gate::mpp_basis(&product.factors)
                    }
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
fn primitive_calls<Positions: IntoIterator<Item = usize>>(
    recipe: impl Iterator<Item = (QSharpOp, Positions)>,
    mut operand: impl FnMut(usize) -> ast::Expr,
    spans: InstructionSpans,
) -> Vec<ast::Stmt> {
    recipe
        .map(|(op, positions)| {
            let args = positions.into_iter().map(&mut operand).collect();
            build_stmt_semi_from_expr(build_qsharp_op_call_expr(
                op,
                args,
                spans.name_span,
                spans.instruction_span,
            ))
        })
        .collect()
}

pub(super) fn rotation_to_z(axis: Pauli) -> &'static [QSharpOp] {
    match axis {
        Pauli::X => &[QSharpOp::H],
        Pauli::Y => &[QSharpOp::SAdj, QSharpOp::H],
        Pauli::Z => &[],
    }
}

/// Rotate each factor to Z, then accumulate parity on factor 0, in canonical factor order.
fn pauli_basis_recipe(
    factors: &[PauliFactor],
) -> impl Iterator<Item = (QSharpOp, impl Iterator<Item = usize>)> + Clone {
    let rotations = factors.iter().enumerate().flat_map(|(i, f)| {
        rotation_to_z(f.pauli)
            .iter()
            .map(move |&op| (op, once(i).chain(None)))
    });
    rotations.chain((1..factors.len()).map(|i| (QSharpOp::CNOT, once(i).chain(Some(0)))))
}

impl Compiler<'_> {
    /// Inline basis rotations followed by `CNOT(q_i, q_0)` for each remaining factor.
    pub(super) fn map_pauli_product_to_z(
        &mut self,
        factors: &[PauliFactor],
        spans: InstructionSpans,
    ) -> Vec<ast::Stmt> {
        primitive_calls(
            pauli_basis_recipe(factors),
            |i| self.qubit_arg(factors[i].q),
            spans,
        )
    }

    /// Emit the same basis gates inline, or `Stim_MppBasis_AXES(q_0, ...);` inside `within`.
    /// The helper supports `Adj` so the existing conjugation uncomputes it after `M(q_0)`.
    pub(super) fn compile_mpp_basis(
        &mut self,
        factors: &[PauliFactor],
        spans: InstructionSpans,
    ) -> Vec<ast::Stmt> {
        let recipe = pauli_basis_recipe(factors);
        self.compile_recipe(
            Gate::mpp_basis(factors),
            factors.len(),
            |i| factors[i].q,
            recipe.clone().count(),
            recipe,
            spans,
        )
    }

    /// Inline the recipe or declare `operation Stim_GATE(arg0 : Qubit, ...) : Unit { ... }`
    /// once and emit `Stim_GATE(qs[a], ...);` at each source occurrence.
    pub(super) fn compile_gate_recipe<'a, const N: usize>(
        &mut self,
        gate: Gate,
        qubits: [Qubit; N],
        recipe: impl ExactSizeIterator<Item = (QSharpOp, &'a [usize])> + Clone,
        spans: InstructionSpans,
    ) -> Vec<ast::Stmt> {
        self.compile_recipe(
            gate,
            N,
            |i| qubits[i],
            recipe.len(),
            recipe.map(|(op, positions)| (op, positions.iter().copied())),
            spans,
        )
    }

    fn compile_recipe<Positions: IntoIterator<Item = usize>>(
        &mut self,
        gate: Gate,
        arity: usize,
        qubit: impl Fn(usize) -> Qubit,
        cost: usize,
        recipe: impl Iterator<Item = (QSharpOp, Positions)> + Clone,
        spans: InstructionSpans,
    ) -> Vec<ast::Stmt> {
        // Each additional copy replaces `cost` primitive calls with one call. An MPP helper
        // pays for two definitions (body and adjoint) and passes all its scalar operands twice.
        let margin = if matches!(gate, Gate::MppBasis(_)) {
            32.max((arity as u64).saturating_mul(8))
        } else {
            16
        };
        if cost < 2
            || u64::from(self.decomposition_uses[&gate] - 1).saturating_mul((cost - 1) as u64)
                < margin
        {
            return primitive_calls(recipe, |i| self.qubit_arg(qubit(i)), spans);
        }

        let name = gate.helper_name();
        self.symbols
            .declarations
            .entry(name.clone())
            .or_insert_with(|| {
                let params = (0..arity)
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
                let mut item = build_operation_with_stmts(
                    &name,
                    params,
                    build_path_ident_ty("Unit"),
                    body,
                    GENERATED_SPAN,
                    false,
                );
                if matches!(gate, Gate::MppBasis(_)) {
                    let ast::ItemKind::Callable(decl) = item.kind.as_mut() else {
                        unreachable!("operation builder returns a callable")
                    };
                    decl.functors = Some(Box::new(build_adj_functor()));
                }
                item
            });

        // Some recipes touch the target before the controls. Bind in the original first-use
        // order, but pass arguments in canonical STIM order, independent of physical IDs.
        let mut args = vec![None; arity];
        for (_, positions) in recipe {
            for i in positions {
                args[i].get_or_insert_with(|| self.qubit_arg(qubit(i)));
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
