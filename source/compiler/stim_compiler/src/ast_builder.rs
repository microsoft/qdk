// Copyright (c) Microsoft Corporation.
// Licensed under the MIT License.

//! Helpers for building the Q# AST of a compiled Stim circuit.

use qsc::ast;
use qsc::ast::builder::{
    build_arg_pat, build_assignment_statement, build_attr, build_binary_expr, build_block,
    build_call_args_expr, build_call_expr, build_call_with_params, build_conjugate_expr,
    build_continue_stmt, build_expr_array_expr, build_if_expr_then_block,
    build_implicit_return_stmt, build_index_expr, build_lit_bool_expr, build_lit_int_expr,
    build_lit_result_expr, build_local_decl, build_operation_with_stmts, build_path_ident_expr,
    build_path_ident_ty, build_range_expr, build_stmt_semi_from_expr, build_unary_op_expr,
    build_wrapped_block_expr, create_unit_expr, wrap_ty_in_array,
};
use qsc_data_structures::span::Span;
use std::ops::Range;

use crate::compiler::{QSharpOp, QUBIT_REGISTER, QubitId, ResultId};

/// `@EntryPoint() operation Main() : Result[] { stmts }`
pub(crate) fn build_main(stmts: Vec<ast::Stmt>, circuit_span: Span) -> ast::Item {
    let result_array_ty = wrap_ty_in_array(build_path_ident_ty("Result"));
    build_operation_with_stmts("Main", vec![], result_array_ty, stmts, circuit_span, true)
}

/// `for _ in 1..count { stmts };`. The range is inclusive; the STIM body has no iteration index.
pub(crate) fn build_counted_repeat(count: u32, stmts: Vec<ast::Stmt>, span: Span) -> ast::Stmt {
    let iter = build_range_expr(
        Some(build_lit_int_expr(1, span)),
        None,
        Some(build_lit_int_expr(i64::from(count), span)),
        span,
    );
    build_stmt_semi_from_expr(ast::Expr {
        span,
        kind: Box::new(ast::ExprKind::For(
            Box::new(ast::Pat {
                span,
                kind: Box::new(ast::PatKind::Discard(None)),
                ..Default::default()
            }),
            Box::new(iter),
            Box::new(build_block(stmts, span)),
        )),
        ..Default::default()
    })
}

/// `() => { stmts }`. A gate sequence returns `Unit`; a measurement round ends in `[r_i, ...]`
/// and returns `Result[]`. The latter intentionally inlines when compiled to QIR.
pub(crate) fn build_operation_lambda(stmts: Vec<ast::Stmt>, span: Span) -> ast::Expr {
    build_operation_lambda_with_params(std::iter::empty(), stmts, span)
}

/// `() => { stmts }`, `param => { stmts }`, or `(param1, param2, ...) => { stmts }`.
/// A single `Result` input is a scalar, not a one-element tuple.
pub(crate) fn build_operation_lambda_with_params(
    names: impl Iterator<Item = String>,
    stmts: Vec<ast::Stmt>,
    span: Span,
) -> ast::Expr {
    let mut params: Vec<_> = names
        .map(|name| {
            Box::new(ast::Pat {
                kind: Box::new(ast::PatKind::Bind(
                    Box::new(ast::Ident {
                        name: name.into(),
                        span,
                        ..Default::default()
                    }),
                    None,
                )),
                span,
                ..Default::default()
            })
        })
        .collect();
    let input = if params.len() == 1 {
        params.pop().expect("one parameter")
    } else {
        Box::new(ast::Pat {
            span,
            kind: Box::new(ast::PatKind::Tuple(params.into_boxed_slice())),
            ..Default::default()
        })
    };
    let body = ast::Expr {
        span,
        kind: Box::new(ast::ExprKind::Block(Box::new(build_block(stmts, span)))),
        ..Default::default()
    };
    ast::Expr {
        span,
        kind: Box::new(ast::ExprKind::Lambda(
            ast::CallableKind::Operation,
            input,
            Box::new(body),
        )),
        ..Default::default()
    }
}

pub(crate) fn qubit_alias(id: QubitId) -> String {
    format!("q_{id}")
}

/// `operation name(q_a : Qubit, q_b : Qubit, ...) : Unit { gates }` and
/// `name(q_a, q_b, ...);`. Explicit scalar inputs let a caller share overlapping operands
/// across two gate runs without capturing two independent closure environments.
pub(crate) fn build_named_gate_run(
    name: &str,
    qubits: impl Iterator<Item = QubitId>,
    gates: Vec<ast::Stmt>,
    span: Span,
) -> (ast::Stmt, ast::Stmt) {
    let (params, args) = qubits
        .map(|id| {
            let alias = qubit_alias(id);
            let arg = build_path_ident_expr(&alias, span, span);
            (
                build_arg_pat(alias, span, build_path_ident_ty("Qubit")),
                arg,
            )
        })
        .unzip();
    let operation = build_operation_with_stmts(
        name,
        params,
        build_path_ident_ty("Unit"),
        gates,
        span,
        false,
    );
    let declaration = ast::Stmt {
        kind: Box::new(ast::StmtKind::Item(Box::new(operation))),
        span,
        ..Default::default()
    };
    (
        declaration,
        build_intrinsic_call_stmt(name, args, span, span),
    )
}

/// `@{attr}() operation {name}(arg0 : {param_tys[0]}, …) : {output} { body intrinsic; }`
pub(crate) fn build_intrinsic_decl(
    name: &str,
    attr: &str,
    param_tys: &[&str],
    output: &str,
    span: Span,
) -> ast::Item {
    let mut params: Vec<Box<ast::Pat>> = param_tys
        .iter()
        .enumerate()
        .map(|(i, ty)| {
            Box::new(build_arg_pat(
                format!("arg{i}"),
                span,
                build_path_ident_ty(ty),
            ))
        })
        .collect();
    let input_kind = if params.len() == 1 {
        ast::PatKind::Paren(params.remove(0))
    } else {
        ast::PatKind::Tuple(params.into_boxed_slice())
    };
    let input = ast::Pat {
        kind: Box::new(input_kind),
        span,
        ..Default::default()
    };
    let body = ast::CallableBody::Specs(Box::new([Box::new(ast::SpecDecl {
        id: ast::NodeId::default(),
        span,
        spec: ast::Spec::Body,
        body: ast::SpecBody::Gen(ast::SpecGen::Intrinsic),
    })]));
    let decl = ast::CallableDecl {
        id: ast::NodeId::default(),
        span,
        kind: ast::CallableKind::Operation,
        name: Box::new(ast::Ident {
            span,
            name: name.into(),
            ..Default::default()
        }),
        generics: Box::new([]),
        input: Box::new(input),
        output: Box::new(build_path_ident_ty(output)),
        functors: None,
        body: Box::new(body),
    };
    ast::Item {
        span,
        kind: Box::new(ast::ItemKind::Callable(Box::new(decl))),
        attrs: Box::new([Box::new(build_attr(attr, None::<&str>, span))]),
        ..Default::default()
    }
}

/// `qs[k]`
pub(crate) fn build_qubit_expr(qubit: QubitId, qubit_span: Span) -> ast::Expr {
    build_index_expr(
        build_path_ident_expr(QUBIT_REGISTER, qubit_span, qubit_span),
        build_lit_int_expr(i64::from(qubit), qubit_span),
        qubit_span,
    )
}

fn record_name(result_id: ResultId) -> String {
    format!("r_{result_id}")
}

/// `r_k`
pub(crate) fn build_record_expr(result_id: ResultId, record_span: Span) -> ast::Expr {
    build_path_ident_expr(record_name(result_id), record_span, record_span)
}

/// `mutable r_k = Zero;`
pub(crate) fn build_record_mutable_decl_stmt(result_id: ResultId, span: Span) -> ast::Stmt {
    let zero = build_lit_result_expr(ast::Result::Zero, span);
    build_local_decl(
        record_name(result_id),
        ast::Mutability::Mutable,
        zero,
        span,
        span,
    )
}

/// `let r_k = value;`
pub(crate) fn build_record_let_stmt(
    result_id: ResultId,
    value: ast::Expr,
    span: Span,
) -> ast::Stmt {
    build_local_decl(
        record_name(result_id),
        ast::Mutability::Immutable,
        value,
        span,
        span,
    )
}

/// `r_k = value;`, for a record declared with [`build_record_mutable_decl_stmt`].
pub(crate) fn build_record_assign_stmt(
    result_id: ResultId,
    value: ast::Expr,
    span: Span,
) -> ast::Stmt {
    build_assignment_statement(build_record_expr(result_id, span), value, span)
}

/// `[r_start, ..., r_{end-1}]` for a contiguous run of individually bound results.
pub(crate) fn build_scalar_records(ids: Range<ResultId>, span: Span) -> ast::Expr {
    build_expr_array_expr(ids.map(|id| build_record_expr(id, span)).collect(), span)
}

fn chunk_name(start: ResultId) -> String {
    format!("records_{start}")
}

/// ```qsharp
/// let records_start = {
///     mutable collected = [];
///     for _ in 1..count { set collected += round(); }
///     collected
/// };
/// ```
/// For a fused boundary, initialize `collected` with the first round's results and run
/// `between();` before each remaining `round()`. Calling the round directly avoids a
/// separate higher-order `ForEach` specialization per collection site.
pub(crate) fn build_round_results(
    start: ResultId,
    boundary: Option<(ast::Expr, ast::Stmt)>,
    round: ast::Expr,
    count: u32,
    span: Span,
) -> ast::Stmt {
    let (initial, mut body) = match boundary {
        Some((first, between)) => (first, vec![between]),
        None => (build_expr_array_expr(vec![], span), vec![]),
    };
    let collected = build_path_ident_expr("collected", span, span);
    body.push(build_stmt_semi_from_expr(build_binary_expr(
        true,
        ast::BinOp::Add,
        collected.clone(),
        build_call_expr(round, create_unit_expr(span), span),
        span,
    )));
    let block = build_block(
        vec![
            build_local_decl("collected", ast::Mutability::Mutable, initial, span, span),
            build_counted_repeat(count, body, span),
            build_implicit_return_stmt(collected),
        ],
        span,
    );
    build_local_decl(
        chunk_name(start),
        ast::Mutability::Immutable,
        build_wrapped_block_expr(block),
        span,
        span,
    )
}

/// `Std.Arrays.Flattened(arrays)`.
fn build_flattened(arrays: ast::Expr, span: Span) -> ast::Expr {
    build_call_with_params("Flattened", &["Std", "Arrays"], vec![arrays], span, span)
}

/// `records_start[id - start]` (literal index) if the record is in a chunk, otherwise `r_id`.
pub(crate) fn build_record_read(id: ResultId, chunks: &[Range<ResultId>], span: Span) -> ast::Expr {
    let next = chunks.partition_point(|chunk| chunk.end <= id);
    if let Some(chunk) = chunks.get(next).filter(|chunk| chunk.start <= id) {
        build_index_expr(
            build_path_ident_expr(chunk_name(chunk.start), span, span),
            build_lit_int_expr(i64::from(id - chunk.start), span),
            span,
        )
    } else {
        build_record_expr(id, span)
    }
}

/// Return the flat chronological record, e.g. `Std.Arrays.Flattened([[r_0], records_1, [r_9]])`.
/// A single segment is returned directly, including the scalar-only `[r_0, ...]` case.
pub(crate) fn build_records_return_stmt(
    count: ResultId,
    chunks: &[Range<ResultId>],
    span: Span,
) -> ast::Stmt {
    if chunks.is_empty() {
        return build_implicit_return_stmt(build_scalar_records(0..count, span));
    }
    let mut segments = Vec::new();
    let mut next = 0;
    for chunk in chunks {
        if next < chunk.start {
            segments.push(build_scalar_records(next..chunk.start, span));
        }
        segments.push(build_path_ident_expr(chunk_name(chunk.start), span, span));
        next = chunk.end;
    }
    if next < count {
        segments.push(build_scalar_records(next..count, span));
    }
    let value = if segments.len() == 1 {
        segments.pop().expect("one segment")
    } else {
        build_flattened(build_expr_array_expr(segments, span), span)
    };
    build_implicit_return_stmt(value)
}

/// `r_k == value`
pub(crate) fn build_record_equals_expr(
    record: ast::Expr,
    value: ast::Result,
    span: Span,
) -> ast::Expr {
    build_binary_expr(
        false,
        ast::BinOp::Eq,
        record,
        build_lit_result_expr(value, span),
        span,
    )
}

/// `IsLossResult(r_a) or IsLossResult(r_b) or …`
pub(crate) fn build_any_loss_expr(
    records: Vec<ast::Expr>,
    callee_span: Span,
    instruction_span: Span,
) -> ast::Expr {
    let losses = records
        .into_iter()
        .map(|record| {
            build_qsharp_op_call_expr(
                QSharpOp::IsLossResult,
                vec![record],
                callee_span,
                instruction_span,
            )
        })
        .collect();
    fold_exprs_with_op(ast::BinOp::OrL, losses, instruction_span)
}

/// `{op}`, or `Adjoint {op}` for the adjoint variants such as `SAdj`.
fn build_qsharp_op_callee(op: QSharpOp, span: Span) -> ast::Expr {
    let callee = build_path_ident_expr(op.name(), span, span);
    if op.is_adjoint() {
        build_unary_op_expr(ast::UnOp::Functor(ast::Functor::Adj), callee, span)
    } else {
        callee
    }
}

/// `[Adjoint] {op}(args…)`
pub(crate) fn build_qsharp_op_call_expr(
    op: QSharpOp,
    args: Vec<ast::Expr>,
    callee_span: Span,
    instruction_span: Span,
) -> ast::Expr {
    let callee = build_qsharp_op_callee(op, callee_span);
    build_call_expr(callee, build_call_args_expr(args), instruction_span)
}

/// `Controlled [Adjoint] {op}(controls, target);`
pub(crate) fn build_controlled_qsharp_op_call_stmt(
    op: QSharpOp,
    controls: ast::Expr,
    target: ast::Expr,
    callee_span: Span,
    instruction_span: Span,
) -> ast::Stmt {
    let callee = build_unary_op_expr(
        ast::UnOp::Functor(ast::Functor::Ctl),
        build_qsharp_op_callee(op, callee_span),
        callee_span,
    );
    let args = build_call_args_expr(vec![controls, target]);
    build_stmt_semi_from_expr(build_call_expr(callee, args, instruction_span))
}

/// `{name}(args…)`
pub(crate) fn build_intrinsic_call_expr(
    name: &str,
    args: Vec<ast::Expr>,
    callee_span: Span,
    instruction_span: Span,
) -> ast::Expr {
    let callee = build_path_ident_expr(name, callee_span, callee_span);
    build_call_expr(callee, build_call_args_expr(args), instruction_span)
}

/// `{name}(args…);`
pub(crate) fn build_intrinsic_call_stmt(
    name: &str,
    args: Vec<ast::Expr>,
    callee_span: Span,
    instruction_span: Span,
) -> ast::Stmt {
    build_stmt_semi_from_expr(build_intrinsic_call_expr(
        name,
        args,
        callee_span,
        instruction_span,
    ))
}

/// `within { within } apply { apply };`, or just the `apply` statements if `within` is empty.
pub(crate) fn build_within_apply_stmts(
    within: Vec<ast::Stmt>,
    apply: Vec<ast::Stmt>,
    span: Span,
) -> Vec<ast::Stmt> {
    if within.is_empty() {
        return apply;
    }
    let expr = build_conjugate_expr(build_block(within, span), build_block(apply, span), span);
    vec![build_stmt_semi_from_expr(expr)]
}

/// `within { within } apply { apply; value }`, whose value is `value`'s.
pub(crate) fn build_within_apply_expr(
    within: Vec<ast::Stmt>,
    apply: Vec<ast::Stmt>,
    value: ast::Expr,
    span: Span,
) -> ast::Expr {
    let value_stmt = ast::Stmt {
        span: value.span,
        kind: Box::new(ast::StmtKind::Expr(Box::new(value))),
        ..Default::default()
    };
    let mut apply_stmts = apply;
    apply_stmts.push(value_stmt);
    build_conjugate_expr(
        build_block(within, span),
        build_block(apply_stmts, span),
        span,
    )
}

/// `if condition { continue; }`
pub(crate) fn build_continue_if_stmt(condition: ast::Expr, span: Span) -> ast::Stmt {
    let then_block = build_block(vec![build_continue_stmt(span)], span);
    build_stmt_semi_from_expr(build_if_expr_then_block(condition, then_block, span))
}

/// Combines the expressions left to right with `op`: `a op b op c …`. `op` must be `or` or
/// `!=`, whose identity is `false`, so an empty list folds to `false`.
pub(crate) fn fold_exprs_with_op(op: ast::BinOp, exprs: Vec<ast::Expr>, span: Span) -> ast::Expr {
    let mut exprs = exprs.into_iter();
    let first = exprs
        .next()
        .unwrap_or_else(|| build_lit_bool_expr(false, span));
    exprs.fold(first, |acc, expr| {
        build_binary_expr(false, op, acc, expr, span)
    })
}
