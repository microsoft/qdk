// Copyright (c) Microsoft Corporation.
// Licensed under the MIT License.

mod decomposition;
#[cfg(test)]
mod tests;

use decomposition::{Gate, count_gate_uses};

use miette::Diagnostic;
use qdk_simulators::noise_config::{
    LossPolicy, NoiseConfig, NoiseTable, PauliAndLossString, encode_pauli,
};
use qsc::ast;
use qsc::ast::builder::{
    build_binary_expr, build_block, build_break_stmt, build_call_expr, build_expr_array_expr,
    build_if_expr_then_block, build_implicit_return_stmt, build_lit_bool_expr,
    build_lit_double_expr, build_local_decl, build_path_ident_expr, build_stmt_semi_from_expr,
    build_top_level_ns_with_items, build_while_stmt, create_unit_expr, managed_qubit_alloc_array,
    wrap_expr_in_parens,
};
use qsc_data_structures::span::Span;
use rustc_hash::{FxHashMap, FxHashSet};
use std::collections::{BTreeMap, BTreeSet};
use std::ops::Range;
use thiserror::Error;

use crate::ast_builder::{
    build_any_loss_expr, build_continue_if_stmt, build_controlled_qsharp_op_call_stmt,
    build_counted_repeat, build_intrinsic_call_expr, build_intrinsic_call_stmt,
    build_intrinsic_decl, build_main, build_named_gate_run, build_operation_lambda,
    build_operation_lambda_with_params, build_qsharp_op_call_expr, build_qubit_expr,
    build_record_assign_stmt, build_record_equals_expr, build_record_expr, build_record_let_stmt,
    build_record_mutable_decl_stmt, build_record_read, build_records_return_stmt,
    build_round_results, build_scalar_records, build_within_apply_expr, build_within_apply_stmts,
    fold_exprs_with_op, qubit_alias,
};
use crate::parser::Pauli::{self, X, Y, Z};
use crate::semantic::{self, Angle, InstructionSpans, Probability, Qubit};

type StimQubitId = u32;
pub(crate) type QubitId = u32;
pub(crate) type ResultId = u32;

pub(crate) const QUBIT_REGISTER: &str = "qs";

/// The span of Q# nodes the compiler generates, which have no counterpart in the Stim source.
pub(crate) const GENERATED_SPAN: Span = Span { lo: 0, hi: 0 };

const READOUT_NOISE_INTRINSIC: &str = "__quantum__rt__readout_noise";
const PEEK_LOSS_INTRINSIC: &str = "__quantum__qis__peek_loss__body";

/// Whether the body has a REQUIRE or NOTLEAKED, directly or in a REPEAT that runs at least once.
/// Nested SELECT blocks only restart themselves.
fn select_block_can_restart(body: &[semantic::Item]) -> bool {
    body.iter().any(|item| match item {
        semantic::Item::Instruction(instruction) => matches!(
            instruction.kind,
            semantic::InstructionKind::Require { .. } | semantic::InstructionKind::NotLeaked { .. }
        ),
        semantic::Item::Block(semantic::Block::RepeatBlock { count, body, .. }) => {
            *count > 0 && select_block_can_restart(body)
        }
        semantic::Item::Block(semantic::Block::SelectBlock { .. }) => false,
    })
}

#[allow(clippy::upper_case_acronyms)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum QSharpOp {
    X,
    Y,
    Z,
    H,
    S,
    SAdj,
    T,
    TAdj,
    SX,
    CNOT,
    CY,
    CZ,
    SWAP,
    CCNOT,
    Rx,
    Ry,
    Rz,
    Rxx,
    Ryy,
    Rzz,
    Reset,
    M,
    MResetZ,
    IsLossResult,
}

impl QSharpOp {
    pub(crate) const fn name(self) -> &'static str {
        match self {
            Self::X => "X",
            Self::Y => "Y",
            Self::Z => "Z",
            Self::H => "H",
            Self::S | Self::SAdj => "S",
            Self::T | Self::TAdj => "T",
            Self::SX => "SX",
            Self::CNOT => "CNOT",
            Self::CY => "CY",
            Self::CZ => "CZ",
            Self::SWAP => "SWAP",
            Self::CCNOT => "CCNOT",
            Self::Rx => "Rx",
            Self::Ry => "Ry",
            Self::Rz => "Rz",
            Self::Rxx => "Rxx",
            Self::Ryy => "Ryy",
            Self::Rzz => "Rzz",
            Self::Reset => "Reset",
            Self::M => "M",
            Self::MResetZ => "MResetZ",
            Self::IsLossResult => "IsLossResult",
        }
    }

    fn adjoint(self) -> Self {
        match self {
            Self::S => Self::SAdj,
            Self::SAdj => Self::S,
            Self::T => Self::TAdj,
            Self::TAdj => Self::T,
            _ => unreachable!("only S and T have adjoint variants"),
        }
    }

    pub(crate) const fn is_adjoint(self) -> bool {
        matches!(self, Self::SAdj | Self::TAdj)
    }
}

/// Each qubit takes 3 bits in a [`PauliAndLossString`].
const MAX_CORRELATED_ERROR_QUBITS: usize = PauliAndLossString::BITS as usize / 3;

/// In the argument order of Stim's `PAULI_CHANNEL_1`.
const SINGLE_QUBIT_PAULIS: [&str; 3] = ["X", "Y", "Z"];

/// In the argument order of Stim's `PAULI_CHANNEL_2`.
const TWO_QUBIT_PAULIS: [&str; 15] = [
    "IX", "IY", "IZ", "XI", "XX", "XY", "XZ", "YI", "YX", "YY", "YZ", "ZI", "ZX", "ZY", "ZZ",
];

#[derive(Clone, Debug, Error, Diagnostic)]
pub enum Error {
    #[error("the compiled circuit exceeds the maximum of 4294967295 measurement records")]
    #[diagnostic(code("Qdk.Stim.Compiler.TooManyRecords"))]
    TooManyRecords {
        #[label]
        span: Span,
    },
    #[error("unsupported instruction: {name}")]
    #[diagnostic(code("Qdk.Stim.Compiler.UnsupportedInstruction"))]
    UnsupportedInstruction {
        name: String,
        #[label]
        span: Span,
    },
    #[error("NOTLEAKED cannot reference a record produced by PEEK_LOSS")]
    #[diagnostic(code("Qdk.Stim.Compiler.NotLeakedOnPeekLoss"))]
    NotLeakedOnPeekLoss {
        #[label]
        span: Span,
    },
    #[error(
        "else_correlated_error must be preceded by a correlated_error or else_correlated_error instruction"
    )]
    #[diagnostic(code("Qdk.Stim.Compiler.OrphanedElseCorrelatedError"))]
    OrphanedElseCorrelatedError {
        #[label]
        span: Span,
    },
    #[error(
        "correlated error chain acts on {num_qubits} qubits, but at most {MAX_CORRELATED_ERROR_QUBITS} are supported"
    )]
    #[diagnostic(code("Qdk.Stim.Compiler.CorrelatedErrorTooManyQubits"))]
    CorrelatedErrorTooManyQubits {
        num_qubits: usize,
        #[label]
        span: Span,
    },
}

struct SymbolTable {
    /// Stim qubit to `qs` index, assigned in order of first use.
    qubit_map: FxHashMap<StimQubitId, QubitId>,
    name_counters: FxHashMap<&'static str, u32>,
    record_count: u32,
    /// Ordered, disjoint ranges bound as flat `Result[]` chunks instead of individual `r_k`s.
    record_chunks: Vec<Range<ResultId>>,
    /// The records produced by PEEK_LOSS, which NOTLEAKED may not reference.
    peek_loss_record_ids: FxHashSet<ResultId>,
    hoisted_record_ids: Vec<ResultId>,
    /// Whether we are inside a SELECT loop that can restart. Records measured there are declared
    /// `mutable` at the top of `Main`, since the loop may reassign them.
    hoist_records: bool,
    declarations: BTreeMap<String, ast::Item>,
}

impl SymbolTable {
    fn new() -> Self {
        Self {
            qubit_map: FxHashMap::default(),
            name_counters: FxHashMap::default(),
            record_count: 0,
            record_chunks: Vec::new(),
            peek_loss_record_ids: FxHashSet::default(),
            hoisted_record_ids: Vec::new(),
            hoist_records: false,
            declarations: BTreeMap::new(),
        }
    }

    fn fresh_name(&mut self, prefix: &'static str) -> String {
        let counter = self.name_counters.entry(prefix).or_insert(0);
        let id = *counter;
        *counter += 1;
        format!("{prefix}_{id}")
    }

    fn allocate_qubit(&mut self, stim_qubit: StimQubitId) -> QubitId {
        let next_id = self.qubit_map.len() as u32;
        *self.qubit_map.entry(stim_qubit).or_insert(next_id)
    }

    fn num_qubits(&self) -> u32 {
        self.qubit_map.len() as u32
    }
}

struct CorrelatedRow {
    faults: Vec<semantic::Fault>,
    probability: f64,
    instruction_span: Span,
}

#[derive(PartialEq, Eq, Hash)]
struct NoiseKey {
    qubits: u32,
    pauli_strings: Vec<u64>,
    probability_bits: Vec<u64>,
    on_loss: u32,
}

impl NoiseKey {
    fn from_table(table: &NoiseTable<f64>) -> Self {
        Self {
            qubits: table.qubits,
            pauli_strings: table.pauli_strings.clone(),
            probability_bits: table.probabilities.iter().map(|p| p.to_bits()).collect(),
            on_loss: table.on_loss.as_u32(),
        }
    }
}

/// Combines all faults acting on the same qubit into a single fault. Paulis are
/// multiplied (ignoring the global phase). Loss absorbs any Pauli on the same qubit.
/// Qubits whose faults cancel to the identity are omitted from the result.
/// A combined fault keeps the span of the first fault it was combined from.
fn combine_faults_per_qubit(faults: &[semantic::Fault]) -> Vec<semantic::Fault> {
    let mut combined = FxHashMap::<StimQubitId, semantic::Fault>::default();
    for fault in faults {
        let Some(existing) = combined.get_mut(&fault.q.id) else {
            combined.insert(fault.q.id, *fault);
            continue;
        };
        match multiply_fault_kinds(existing.kind, fault.kind) {
            Some(kind) => existing.kind = kind,
            None => {
                combined.remove(&fault.q.id);
            }
        }
    }
    combined.into_values().collect()
}

/// The product of two faults on the same qubit, or `None` if they cancel to the identity.
fn multiply_fault_kinds(
    a: semantic::FaultKind,
    b: semantic::FaultKind,
) -> Option<semantic::FaultKind> {
    use semantic::FaultKind::{Loss, X, Y, Z};

    match (a, b) {
        (Loss, _) | (_, Loss) => Some(Loss),
        (X, X) | (Y, Y) | (Z, Z) => None,
        (X, Y) | (Y, X) => Some(Z),
        (Y, Z) | (Z, Y) => Some(X),
        (X, Z) | (Z, X) => Some(Y),
    }
}

struct NoiseAccumulator<'noise> {
    config: &'noise mut NoiseConfig<f64, f64>,
    intrinsic_ids: FxHashMap<NoiseKey, u32>,
    current_correlated_group: Option<Vec<CorrelatedRow>>,
}

impl<'noise> NoiseAccumulator<'noise> {
    fn new(config: &'noise mut NoiseConfig<f64, f64>) -> Self {
        Self {
            config,
            intrinsic_ids: FxHashMap::default(),
            current_correlated_group: None,
        }
    }

    fn get_or_insert_intrinsic(&mut self, noise_table: NoiseTable<f64>) -> String {
        let key = NoiseKey::from_table(&noise_table);
        let Some(id) = self.intrinsic_ids.get(&key) else {
            let next_id = self.config.intrinsics.len() as u32;
            self.intrinsic_ids.insert(key, next_id);
            self.config.intrinsics.insert(next_id, noise_table);
            return format!("noise_intrinsic_{next_id}");
        };
        format!("noise_intrinsic_{id}")
    }

    fn push_correlated_row(&mut self, row: CorrelatedRow) {
        self.current_correlated_group
            .get_or_insert_with(Vec::new)
            .push(row);
    }

    fn build_noise_table(
        &self,
        num_qubits: u32,
        pauli_strings: Vec<PauliAndLossString>,
        probabilities: Vec<f64>,
    ) -> NoiseTable<f64> {
        NoiseTable {
            qubits: num_qubits,
            pauli_strings,
            probabilities,
            on_loss: LossPolicy::Skip, // required field; Skip is the default policy
        }
    }

    fn flush_correlated_group(&mut self) -> Result<(NoiseTable<f64>, Vec<Qubit>, Span), Error> {
        let rows: Vec<CorrelatedRow> = self
            .current_correlated_group
            .take()
            .expect("a correlated group must be present to flush") // this is a compiler invariant
            .into_iter()
            .map(|row| CorrelatedRow {
                faults: combine_faults_per_qubit(&row.faults),
                ..row
            })
            .collect();

        let chain_span = Span {
            lo: rows[0].instruction_span.lo,
            hi: rows[rows.len() - 1].instruction_span.hi,
        };

        let qubits = self.collect_qubits(&rows);
        let pauli_string_width = qubits.len();
        if pauli_string_width > MAX_CORRELATED_ERROR_QUBITS {
            return Err(Error::CorrelatedErrorTooManyQubits {
                num_qubits: pauli_string_width,
                span: chain_span,
            });
        }
        let column_of_qubit = self.build_column_map(&qubits);

        let mut pauli_strings = Vec::new();
        let mut probabilities = Vec::new();
        let mut outcome_indices = FxHashMap::default();
        let mut remaining_probability = 1.0;
        for row in rows {
            // Faults that cancel to the identity are a no-op outcome, but they still
            // consume probability so that later ELSE_CORRELATED_ERROR rows are not triggered.
            if row.faults.is_empty() {
                remaining_probability *= 1.0 - row.probability;
                continue;
            }
            let mut pauli_string_chars = vec!["I"; pauli_string_width];
            for fault in row.faults {
                pauli_string_chars[column_of_qubit[&fault.q.id]] = fault.kind.as_str();
            }
            let pauli_string = encode_pauli(&pauli_string_chars.concat());
            let index = *outcome_indices.entry(pauli_string).or_insert_with(|| {
                pauli_strings.push(pauli_string);
                probabilities.push(0.0);
                probabilities.len() - 1
            });
            // Merge duplicates so keyed noise tables cannot overwrite their probabilities.
            probabilities[index] += remaining_probability * row.probability;
            remaining_probability *= 1.0 - row.probability;
        }
        let noise_table =
            self.build_noise_table(pauli_string_width as u32, pauli_strings, probabilities);
        Ok((noise_table, qubits, chain_span))
    }

    fn collect_qubits(&self, rows: &[CorrelatedRow]) -> Vec<Qubit> {
        let mut qubits: Vec<Qubit> = rows
            .iter()
            .flat_map(|row| row.faults.iter().map(|fault| fault.q))
            .collect();
        // Stable, so that each qubit keeps the span of its first fault in the chain.
        qubits.sort_by_key(|qubit| qubit.id);
        qubits.dedup_by_key(|qubit| qubit.id);
        qubits
    }

    fn build_column_map(&self, qubits: &[Qubit]) -> FxHashMap<StimQubitId, usize> {
        qubits
            .iter()
            .enumerate()
            .map(|(column, qubit)| (qubit.id, column))
            .collect()
    }
}

struct GateCall {
    name: String,
    first_cursor: ResultId,
    /// One scalar input per distinct lookback, in the same order as the lambda parameters.
    lookbacks: BTreeMap<u32, Span>,
}

fn lookback_name(offset: u32) -> String {
    format!("lookback_{offset}")
}

impl GateCall {
    /// `feedback_k(r_current, records_start[i], ...);`, or `gates_k();` for a gate-only run.
    fn at(&self, cursor: ResultId, chunks: &[Range<ResultId>]) -> ast::Stmt {
        let args = self
            .lookbacks
            .iter()
            .map(|(&offset, &span)| {
                let id = cursor
                    .checked_sub(offset)
                    .expect("lookback was in bounds on the first iteration");
                build_record_read(id, chunks, span)
            })
            .collect();
        build_intrinsic_call_stmt(&self.name, args, GENERATED_SPAN, GENERATED_SPAN)
    }
}

struct GateRun {
    call: GateCall,
    gates: Vec<ast::Stmt>,
    qubits: BTreeSet<QubitId>,
}

impl GateRun {
    /// `let gates_k = () => { gates };` or `let feedback_k = (lookback_1, ...) => { gates };`.
    /// Qubits can be captured, but measurement inputs must be rebound at each call site.
    fn into_lambda(self) -> (ast::Stmt, GateCall) {
        let params = self
            .call
            .lookbacks
            .keys()
            .map(|&offset| lookback_name(offset));
        let decl = build_local_decl(
            &self.call.name,
            ast::Mutability::Immutable,
            build_operation_lambda_with_params(params, self.gates, GENERATED_SPAN),
            GENERATED_SPAN,
            GENERATED_SPAN,
        );
        (decl, self.call)
    }

    /// `operation gates_k(q_a : Qubit, ...) : Unit { gates }` and `gates_k(q_a, ...);`.
    fn into_named_operation(self) -> (ast::Stmt, ast::Stmt) {
        debug_assert!(
            self.call.lookbacks.is_empty(),
            "boundary gates have no record inputs"
        );
        build_named_gate_run(
            &self.call.name,
            self.qubits.into_iter(),
            self.gates,
            GENERATED_SPAN,
        )
    }

    fn worth_joining(&self, suffix: &Self, count: u32) -> bool {
        if !self.call.lookbacks.is_empty() || !suffix.call.lookbacks.is_empty() {
            return false;
        }
        let shared = self.qubits.intersection(&suffix.qubits).count() as u64;
        let separate = self.qubits.len() as u64 + suffix.qubits.len() as u64;
        let union = separate - shared;
        // Each interior boundary saves `shared` call operands. Charge for the bridge signature,
        // its two calls and fixed function overhead, with headroom for LLVM bitcode encoding.
        // A shorter text module is not necessarily a smaller binary for short repeats.
        u64::from(count - 1) * shared > 4 * (separate + union) + 128
    }
}

enum RepeatSection {
    Gates(GateRun),
    Inline(Vec<ast::Stmt>),
}

#[derive(PartialEq, Eq)]
enum SectionKind {
    Gates,
    Feedback,
    Inline,
}

fn feedback_control(item: &semantic::Item) -> Option<semantic::MeasurementRecord> {
    match item {
        semantic::Item::Instruction(semantic::Instruction {
            kind: semantic::InstructionKind::ClassicallyControlledPauli { control, .. },
            ..
        }) => Some(*control),
        _ => None,
    }
}

fn section_kind(item: &semantic::Item) -> SectionKind {
    if is_gate_run_item(item) {
        SectionKind::Gates
    } else if feedback_control(item).is_some() {
        SectionKind::Feedback
    } else {
        SectionKind::Inline
    }
}

fn repeat_sections(body: &[semantic::Item]) -> impl Iterator<Item = &[semantic::Item]> {
    body.chunk_by(|a, b| section_kind(a) == section_kind(b))
}

struct Compiler<'noise> {
    decomposition_uses: FxHashMap<Gate, u32>,
    errors: Vec<Error>,
    symbols: SymbolTable,
    noise_accumulator: NoiseAccumulator<'noise>,
    /// Active while outlining. Qubits used by the body are captured by alias; feedback
    /// reads refer to scalar lookback parameters instead of capturing surrounding records.
    gate_qubits: Option<BTreeSet<QubitId>>,
    captured_qubits: BTreeSet<QubitId>,
}

impl<'noise> Compiler<'noise> {
    fn new(noise: &'noise mut NoiseConfig<f64, f64>) -> Self {
        Self {
            decomposition_uses: FxHashMap::default(),
            errors: Vec::new(),
            symbols: SymbolTable::new(),
            noise_accumulator: NoiseAccumulator::new(noise),
            gate_qubits: None,
            captured_qubits: BTreeSet::new(),
        }
    }

    fn into_package(mut self, circuit: &semantic::Circuit) -> Result<ast::Package, Vec<Error>> {
        let package = self.compile_circuit(circuit);
        if self.errors.is_empty() {
            Ok(package)
        } else {
            Err(self.errors)
        }
    }

    fn compile_circuit(&mut self, circuit: &semantic::Circuit) -> ast::Package {
        count_gate_uses(&circuit.items, 1, &mut self.decomposition_uses);
        // Compiled first, because it determines the qubits and records to declare.
        let body = self.compile_block_body(&circuit.items);

        let mut stmts = Vec::new();
        stmts.extend(self.variable_declarations());
        stmts.extend(body);
        stmts.push(build_records_return_stmt(
            self.symbols.record_count,
            &self.symbols.record_chunks,
            GENERATED_SPAN,
        ));

        let mut items = vec![build_main(stmts, circuit.span)];
        items.extend(std::mem::take(&mut self.symbols.declarations).into_values());

        ast::Package {
            nodes: Box::new([build_top_level_ns_with_items(circuit.span, "Stim", items)]),
            ..Default::default()
        }
    }

    /// `use qs = Qubit[N];` when qubits are used, then `let q_k = qs[k];` for each qubit
    /// captured by a gate lambda, and `mutable r_j = Zero;` for each hoisted SELECT record.
    fn variable_declarations(&self) -> Vec<ast::Stmt> {
        let mut stmts = Vec::new();
        let num_qubits = self.symbols.num_qubits();
        if num_qubits > 0 {
            stmts.push(managed_qubit_alloc_array(
                QUBIT_REGISTER,
                num_qubits,
                GENERATED_SPAN,
                GENERATED_SPAN,
                GENERATED_SPAN,
                ast::QubitSource::Fresh,
            ));
        }
        for &id in &self.captured_qubits {
            stmts.push(build_local_decl(
                qubit_alias(id),
                ast::Mutability::Immutable,
                build_qubit_expr(id, GENERATED_SPAN),
                GENERATED_SPAN,
                GENERATED_SPAN,
            ));
        }
        for &result_id in &self.symbols.hoisted_record_ids {
            stmts.push(build_record_mutable_decl_stmt(result_id, GENERATED_SPAN));
        }
        stmts
    }

    /// Compiles the items, then ends any pending correlated error chain, since chains can't leave
    /// a block.
    fn compile_block_body(&mut self, items: &[semantic::Item]) -> Vec<ast::Stmt> {
        let mut stmts = Vec::new();
        for item in items {
            stmts.extend(self.compile_item(item));
        }
        stmts.extend(self.finish_correlated_noise());
        stmts
    }

    fn compile_item(&mut self, item: &semantic::Item) -> Vec<ast::Stmt> {
        match item {
            semantic::Item::Block(block) => self.compile_block(block),
            semantic::Item::Instruction(instruction) => self.compile_instruction(instruction),
        }
    }

    fn compile_block(&mut self, block: &semantic::Block) -> Vec<ast::Stmt> {
        let mut stmts = Vec::new();

        // Chains can't enter a block either.
        stmts.extend(self.finish_correlated_noise());
        stmts.extend(match block {
            semantic::Block::RepeatBlock { span, count, body } => {
                self.compile_repeat_block(*count, body, *span)
            }
            semantic::Block::SelectBlock {
                span: block_span,
                body,
            } => self.compile_select_block(body, *block_span),
        });
        stmts
    }

    /// Emit `for _ in 1..count { body };` when iterations neither append records nor restart
    /// a SELECT. Larger independent measured rounds return `[r_start, ...]` from a local
    /// operation, collected by `Std.Arrays.ForEach` and flattened. Gate lambdas stay outside
    /// that operation so their bodies remain shared even when the round is inlined in QIR.
    /// Other measured repeats keep scalar bindings in the enclosing scope. For example, repeating the sequence
    /// `H 0`, `S 0`, `X 0`, `M 0` twice builds:
    ///
    /// ```qsharp
    /// let gates_0 = () => { H(q_0); S(q_0); X(q_0); };
    /// gates_0();
    /// let r_0 = M(qs[0]);
    /// gates_0();
    /// let r_1 = M(qs[0]);
    /// ```
    ///
    /// The caller can thus return both results without a mutable array. A one-trip repeat
    /// emits just its body; an empty lowered body needs no loop.
    fn compile_repeat_block(
        &mut self,
        count: u32,
        body: &[semantic::Item],
        block_span: Span,
    ) -> Vec<ast::Stmt> {
        // Parsed STIM rejects zero, but callers can also supply a semantic circuit directly.
        if count == 0 {
            return vec![];
        }
        if count == 1 {
            return self.compile_block_body(body);
        }
        if body.iter().all(can_loop_without_records) {
            let stmts = self.compile_block_body(body);
            if stmts.is_empty() {
                return vec![];
            }
            return vec![build_counted_repeat(count, stmts, block_span)];
        }

        enum Part<'a> {
            Call(GateCall),
            Inline(&'a [semantic::Item]),
        }
        let start = self.symbols.record_count;
        let chunk_end = if !self.symbols.hoist_records
            && let Some(width) = independent_round_width(body)
            // Avoid adding a result lambda and two library calls to save just a few bindings.
            && u64::from(width) * u64::from(count - 1) >= 8
        {
            let Some(end) = width
                .checked_mul(count)
                .and_then(|len| start.checked_add(len))
            else {
                self.push_error(Error::TooManyRecords { span: block_span });
                return vec![];
            };
            Some(end)
        } else {
            None
        };
        let error_count_before_repeat = self.errors.len();
        let mut stmts = Vec::new();
        let mut parts = Vec::new();
        let sections = repeat_sections(body);
        if let Some(end) = chunk_end {
            let sections = sections
                .filter_map(|items| self.compile_repeat_section(items, count))
                .collect();
            debug_assert_eq!(end - start, count * (self.symbols.record_count - start));
            let code = self.collect_round_results(start, count, block_span, sections);
            self.symbols.record_chunks.push(start..end);
            self.symbols.record_count = end;
            return code;
        }
        for items in sections {
            let Some(section) = self.compile_repeat_section(items, count) else {
                continue;
            };
            match section {
                RepeatSection::Gates(run) => {
                    let (decl, call) = run.into_lambda();
                    stmts.push(decl);
                    stmts.push(call.at(call.first_cursor, &self.symbols.record_chunks));
                    parts.push(Part::Call(call));
                }
                RepeatSection::Inline(body) => {
                    stmts.extend(body);
                    parts.push(Part::Inline(items));
                }
            }
        }
        for _ in 1..count {
            if self.errors.len() > error_count_before_repeat {
                break;
            }
            for part in &parts {
                match part {
                    Part::Call(call) => {
                        stmts.push(call.at(self.symbols.record_count, &self.symbols.record_chunks))
                    }
                    Part::Inline(items) => stmts.extend(self.compile_block_body(items)),
                }
            }
        }
        stmts
    }

    /// Lower a consecutive group to inline statements or an outlineable body using `q_k`
    /// operands. Feedback runs additionally take `lookback_k` inputs. Omit an outlined gate
    /// run that lowers to no operations (e.g. identities).
    fn compile_repeat_section(
        &mut self,
        items: &[semantic::Item],
        count: u32,
    ) -> Option<RepeatSection> {
        let first_cursor = self.symbols.record_count;
        let mut lookbacks = BTreeMap::new();
        let prefix = match section_kind(&items[0]) {
            SectionKind::Gates if worth_outlining(items) => "gates",
            // Avoid a helper and argument passing for just a few duplicated branch sites.
            SectionKind::Feedback
                if u64::from(count - 1).saturating_mul(items.len() as u64) >= 16 =>
            {
                for control in items.iter().filter_map(feedback_control) {
                    if !(1..=first_cursor).contains(&control.offset) {
                        // Direct compiler callers may bypass semantic record validation.
                        return Some(RepeatSection::Inline(self.compile_block_body(items)));
                    }
                    lookbacks.entry(control.offset).or_insert(control.span);
                }
                "feedback"
            }
            _ => return Some(RepeatSection::Inline(self.compile_block_body(items))),
        };
        self.gate_qubits = Some(BTreeSet::new());
        let gates = self.compile_block_body(items);
        let qubits = self.gate_qubits.take().expect("gate run is active");
        self.captured_qubits.extend(&qubits);
        (!gates.is_empty()).then(|| {
            RepeatSection::Gates(GateRun {
                call: GateCall {
                    name: self.symbols.fresh_name(prefix),
                    first_cursor,
                    lookbacks,
                },
                gates,
                qubits,
            })
        })
    }

    /// Normally emit `round = () => { P; M; S; results }` and collect `count` invocations.
    /// For profitable gate boundaries rewrite `(P M S)^n` as `P M (S P M)^(n-1) S`.
    /// P and S are already lowered: correlated noise chains are never joined across a round.
    /// `first = round()` collects the initial M; `first + Flattened(ForEach(step, ...))`
    /// appends each subsequent M after `step` applies S then P.
    fn collect_round_results(
        &mut self,
        start: ResultId,
        count: u32,
        block_span: Span,
        sections: Vec<RepeatSection>,
    ) -> Vec<ast::Stmt> {
        let mut code = Vec::new();
        let mut middle = Vec::new();
        let mut sections = sections.into_iter();
        let (first, last, boundary) = match (sections.next(), sections.next_back()) {
            (Some(RepeatSection::Gates(prefix)), Some(RepeatSection::Gates(suffix)))
                if prefix.worth_joining(&suffix, count) =>
            {
                let (p_decl, p_call) = prefix.into_named_operation();
                let (s_decl, s_call) = suffix.into_named_operation();
                code.extend([p_decl, s_decl]);
                (None, None, Some((p_call, s_call)))
            }
            (first, last) => (first, last, None),
        };
        for section in first.into_iter().chain(sections).chain(last) {
            match section {
                RepeatSection::Inline(stmts) => middle.extend(stmts),
                RepeatSection::Gates(run) => {
                    let (decl, call) = run.into_lambda();
                    code.push(decl);
                    middle.push(call.at(call.first_cursor, &self.symbols.record_chunks));
                }
            }
        }
        middle.push(build_implicit_return_stmt(build_scalar_records(
            start..self.symbols.record_count,
            GENERATED_SPAN,
        )));
        let (round, decl) = self.bind_local("round", build_operation_lambda(middle, block_span));
        code.push(decl);
        if let Some((prefix, suffix)) = boundary {
            let call =
                |callee| build_call_expr(callee, create_unit_expr(GENERATED_SPAN), GENERATED_SPAN);
            let (between, decl) = self.bind_local(
                "between",
                build_operation_lambda(vec![suffix.clone(), prefix.clone()], GENERATED_SPAN),
            );
            code.extend([decl, prefix]);
            let (first, decl) = self.bind_local("first", call(round.clone()));
            code.push(decl);
            let step = build_operation_lambda(
                vec![
                    build_stmt_semi_from_expr(call(between)),
                    build_implicit_return_stmt(call(round)),
                ],
                GENERATED_SPAN,
            );
            code.push(build_round_results(
                start,
                Some(first),
                step,
                count - 1,
                GENERATED_SPAN,
            ));
            code.push(suffix);
        } else {
            code.push(build_round_results(
                start,
                None,
                round,
                count,
                GENERATED_SPAN,
            ));
        }
        code
    }

    /// `while true { …; break; }` if the block can restart, where REQUIRE and NOTLEAKED restart it
    /// with `continue`. Otherwise, just the body.
    fn compile_select_block(
        &mut self,
        body: &[semantic::Item],
        block_span: Span,
    ) -> Vec<ast::Stmt> {
        if !select_block_can_restart(body) {
            return self.compile_block_body(body);
        }

        // Restored, so that records after a nested loop are still hoisted.
        let hoist_outer_records = self.symbols.hoist_records;
        self.symbols.hoist_records = true;
        let mut body_stmts = self.compile_block_body(body);
        self.symbols.hoist_records = hoist_outer_records;

        body_stmts.push(build_break_stmt(GENERATED_SPAN));
        vec![build_while_stmt(
            build_lit_bool_expr(true, GENERATED_SPAN),
            build_block(body_stmts, block_span),
            block_span,
        )]
    }

    fn compile_instruction(&mut self, instruction: &semantic::Instruction) -> Vec<ast::Stmt> {
        let mut stmts = Vec::new();
        let continues_correlated_error = matches!(
            &instruction.kind,
            semantic::InstructionKind::Noise(semantic::Noise::CorrelatedError {
                kind: semantic::CorrelatedErrorKind::Else,
                ..
            })
        );
        // Any instruction other than ELSE_CORRELATED_ERROR ends the current correlated error chain.
        if !continues_correlated_error {
            stmts.extend(self.finish_correlated_noise());
        }

        let source_spans = instruction.source_spans;

        let instruction_stmts = match &instruction.kind {
            semantic::InstructionKind::Reset { q, basis } => {
                self.compile_reset(*q, *basis, source_spans)
            }
            semantic::InstructionKind::SingleQubitGate { q, gate } => {
                self.compile_single_qubit_gate(*q, *gate, source_spans)
            }
            semantic::InstructionKind::TwoQubitGate { q0, q1, gate } => {
                self.compile_two_qubit_gate([*q0, *q1], *gate, source_spans)
            }
            semantic::InstructionKind::ThreeQubitGate { q0, q1, q2, gate } => {
                self.compile_three_qubit_gate([*q0, *q1, *q2], *gate, source_spans)
            }
            semantic::InstructionKind::PauliProductGate { product, gate } => {
                self.compile_pauli_product_gate(product, *gate, source_spans)
            }
            semantic::InstructionKind::ClassicallyControlledPauli {
                control,
                target,
                pauli,
            } => self.compile_classical_control(*control, *target, *pauli, source_spans),
            semantic::InstructionKind::Noise(noise) => self.compile_noise(noise, source_spans),
            semantic::InstructionKind::SingleQubitMeasurement {
                reset,
                observable,
                readout_noise,
                negated,
                q,
            } => self.compile_single_qubit_measurement(
                *reset,
                *observable,
                *readout_noise,
                *negated,
                *q,
                source_spans,
            ),
            semantic::InstructionKind::TwoQubitMeasurement {
                readout_noise,
                observable,
                negated,
                q0,
                q1,
            } => self.compile_two_qubit_measurement(
                *readout_noise,
                *observable,
                *negated,
                *q0,
                *q1,
                source_spans,
            ),
            semantic::InstructionKind::PauliProductMeasurement {
                readout_noise,
                product,
            } => self.compile_pauli_product_measurement(*readout_noise, product, source_spans),
            semantic::InstructionKind::PeekLoss { readout_noise, q } => {
                self.compile_peek_loss(*readout_noise, *q, source_spans)
            }
            semantic::InstructionKind::Require { records } => {
                self.compile_require(records, source_spans)
            }
            semantic::InstructionKind::NotLeaked { records } => {
                self.compile_not_leaked(records, source_spans)
            }
            semantic::InstructionKind::Annotation(semantic::Annotation::MeasurementPadding {
                ..
            }) => {
                self.unsupported("MPAD", source_spans.name_span);
                vec![]
            }
            semantic::InstructionKind::Annotation(_) => vec![],
            semantic::InstructionKind::SingleQubitRotation { axis, angle, q } => {
                self.compile_single_qubit_rotation(*axis, *angle, *q, source_spans)
            }
            semantic::InstructionKind::TwoQubitRotation {
                axis,
                angle,
                q0,
                q1,
            } => self.compile_two_qubit_rotation(*axis, *angle, *q0, *q1, source_spans),
            semantic::InstructionKind::U3 {
                theta,
                phi,
                lambda,
                q,
            } => self.compile_u3(*theta, *phi, *lambda, *q, source_spans),
            semantic::InstructionKind::PauliProductRotation { angle, product } => {
                self.compile_pauli_product_rotation(*angle, product, source_spans)
            }
        };
        stmts.extend(instruction_stmts);
        stmts
    }

    fn compile_reset(
        &mut self,
        qubit: Qubit,
        basis: Pauli,
        source_spans: InstructionSpans,
    ) -> Vec<ast::Stmt> {
        use QSharpOp as Op;
        // Stim decomposition (into H, S, CX, M, R): R; then H for Z -> X; then S for X -> Y.
        let decomposition: &[Op] = match basis {
            Z => &[Op::Reset],
            X => &[Op::Reset, Op::H],
            Y => &[Op::Reset, Op::H, Op::S],
        };
        self.decomposition_stmts(decomposition, qubit, source_spans)
    }

    fn compile_single_qubit_gate(
        &mut self,
        qubit: Qubit,
        gate: semantic::SingleQubitGateKind,
        source_spans: InstructionSpans,
    ) -> Vec<ast::Stmt> {
        use QSharpOp as Op;
        use semantic::SingleQubitGateKind as G;

        // Decompositions are from Stim's (into H, S, CX, M, R), simplified using SX, X, Y, Z.
        let decomposition: &[Op] = match gate {
            G::I => &[],
            G::X => &[Op::X],
            G::Y => &[Op::Y],
            G::Z => &[Op::Z],
            G::H => &[Op::H],
            G::S => &[Op::S],
            G::S_DAG => &[Op::SAdj],
            G::T => &[Op::T],
            G::T_DAG => &[Op::TAdj],
            G::SQRT_X => &[Op::SX],
            G::SQRT_X_DAG => &[Op::S, Op::H, Op::S], // S 0; H 0; S 0
            G::SQRT_Y => &[Op::Z, Op::H],            // S 0; S 0; H 0
            G::SQRT_Y_DAG => &[Op::H, Op::Z],        // H 0; S 0; S 0
            G::C_NXYZ => &[Op::SAdj, Op::H, Op::Z],  // S 0; S 0; S 0; H 0; S 0; S 0
            G::C_NZYX => &[Op::Z, Op::H, Op::SAdj],  // S 0; S 0; H 0; S 0; S 0; S 0
            G::C_XNYZ => &[Op::S, Op::H],            // S 0; H 0
            G::C_XYNZ => &[Op::S, Op::H, Op::Z],     // S 0; H 0; S 0; S 0
            G::C_XYZ => &[Op::SAdj, Op::H],          // S 0; S 0; S 0; H 0
            G::C_ZNYX => &[Op::H, Op::SAdj],         // H 0; S 0; S 0; S 0
            G::C_ZYNX => &[Op::Z, Op::H, Op::S],     // S 0; S 0; H 0; S 0
            G::C_ZYX => &[Op::H, Op::S],             // H 0; S 0
            G::H_NXY => &[Op::S, Op::X],             // S 0; H 0; S 0; S 0; H 0
            G::H_NXZ => &[Op::Z, Op::H, Op::Z],      // S 0; S 0; H 0; S 0; S 0
            G::H_NYZ => &[Op::Z, Op::SX],            // S 0; S 0; H 0; S 0; H 0
            G::H_XY => &[Op::X, Op::S],              // H 0; S 0; S 0; H 0; S 0
            G::H_YZ => &[Op::SX, Op::Z],             // H 0; S 0; H 0; S 0; S 0
        };
        self.compile_gate_recipe(
            Gate::Single(gate),
            [qubit],
            decomposition.iter().map(|&op| (op, &[0][..])),
            source_spans,
        )
    }

    fn compile_two_qubit_gate(
        &mut self,
        qubits: [Qubit; 2],
        gate: semantic::TwoQubitGateKind,
        source_spans: InstructionSpans,
    ) -> Vec<ast::Stmt> {
        use QSharpOp as Op;
        use semantic::TwoQubitGateKind as G;

        // Operand positions in STIM order, independent of the actual wires at the call site.
        let [q0, q1] = [0, 1];
        // Decompositions are Stim's (into H, S, CX, M, R), with `S S S` written as `SAdj`.
        let decomposition: &[(Op, &[usize])] = match gate {
            G::II => &[],
            G::CX => &[(Op::CNOT, &[q0, q1])],
            G::CY => &[(Op::CY, &[q0, q1])],
            G::CZ => &[(Op::CZ, &[q0, q1])],
            G::SWAP => &[(Op::SWAP, &[q0, q1])],
            G::XCZ => &[(Op::CNOT, &[q1, q0])],
            G::CXSWAP => &[(Op::CNOT, &[q1, q0]), (Op::CNOT, &[q0, q1])],
            G::SWAPCX => &[(Op::CNOT, &[q0, q1]), (Op::CNOT, &[q1, q0])],
            G::CZSWAP => &[
                (Op::H, &[q0]),
                (Op::CNOT, &[q0, q1]),
                (Op::CNOT, &[q1, q0]),
                (Op::H, &[q1]),
            ],
            G::ISWAP => &[
                (Op::H, &[q0]),
                (Op::CNOT, &[q0, q1]),
                (Op::CNOT, &[q1, q0]),
                (Op::H, &[q1]),
                (Op::S, &[q1]),
                (Op::S, &[q0]),
            ],
            G::ISWAP_DAG => &[
                (Op::SAdj, &[q0]),
                (Op::SAdj, &[q1]),
                (Op::H, &[q1]),
                (Op::CNOT, &[q1, q0]),
                (Op::CNOT, &[q0, q1]),
                (Op::H, &[q0]),
            ],
            G::SQRT_XX => &[
                (Op::H, &[q0]),
                (Op::CNOT, &[q0, q1]),
                (Op::H, &[q1]),
                (Op::S, &[q0]),
                (Op::S, &[q1]),
                (Op::H, &[q0]),
                (Op::H, &[q1]),
            ],
            G::SQRT_XX_DAG => &[
                (Op::H, &[q0]),
                (Op::CNOT, &[q0, q1]),
                (Op::H, &[q1]),
                (Op::SAdj, &[q0]),
                (Op::SAdj, &[q1]),
                (Op::H, &[q0]),
                (Op::H, &[q1]),
            ],
            G::SQRT_YY => &[
                (Op::SAdj, &[q0]),
                (Op::SAdj, &[q1]),
                (Op::H, &[q0]),
                (Op::CNOT, &[q0, q1]),
                (Op::H, &[q1]),
                (Op::S, &[q0]),
                (Op::S, &[q1]),
                (Op::H, &[q0]),
                (Op::H, &[q1]),
                (Op::S, &[q0]),
                (Op::S, &[q1]),
            ],
            G::SQRT_YY_DAG => &[
                (Op::SAdj, &[q0]),
                (Op::S, &[q1]),
                (Op::H, &[q0]),
                (Op::CNOT, &[q0, q1]),
                (Op::H, &[q1]),
                (Op::S, &[q0]),
                (Op::S, &[q1]),
                (Op::H, &[q0]),
                (Op::H, &[q1]),
                (Op::S, &[q0]),
                (Op::SAdj, &[q1]),
            ],
            G::SQRT_ZZ => &[
                (Op::H, &[q1]),
                (Op::CNOT, &[q0, q1]),
                (Op::H, &[q1]),
                (Op::S, &[q0]),
                (Op::S, &[q1]),
            ],
            G::SQRT_ZZ_DAG => &[
                (Op::H, &[q1]),
                (Op::CNOT, &[q0, q1]),
                (Op::H, &[q1]),
                (Op::SAdj, &[q0]),
                (Op::SAdj, &[q1]),
            ],
            G::XCX => &[(Op::H, &[q0]), (Op::CNOT, &[q0, q1]), (Op::H, &[q0])],
            G::XCY => &[
                (Op::H, &[q0]),
                (Op::SAdj, &[q1]),
                (Op::CNOT, &[q0, q1]),
                (Op::H, &[q0]),
                (Op::S, &[q1]),
            ],
            G::YCX => &[
                (Op::SAdj, &[q0]),
                (Op::H, &[q1]),
                (Op::CNOT, &[q1, q0]),
                (Op::S, &[q0]),
                (Op::H, &[q1]),
            ],
            G::YCY => &[
                (Op::SAdj, &[q0]),
                (Op::SAdj, &[q1]),
                (Op::H, &[q0]),
                (Op::CNOT, &[q0, q1]),
                (Op::H, &[q0]),
                (Op::S, &[q0]),
                (Op::S, &[q1]),
            ],
            G::YCZ => &[(Op::SAdj, &[q0]), (Op::CNOT, &[q1, q0]), (Op::S, &[q0])],
            G::CH => {
                return vec![self.controlled_op_call_stmt(
                    Op::H,
                    &qubits[..1],
                    qubits[1],
                    source_spans,
                )];
            }
        };
        self.compile_gate_recipe(
            Gate::Two(gate),
            qubits,
            decomposition.iter().copied(),
            source_spans,
        )
    }

    fn compile_three_qubit_gate(
        &mut self,
        qubits: [Qubit; 3],
        gate: semantic::ThreeQubitGateKind,
        source_spans: InstructionSpans,
    ) -> Vec<ast::Stmt> {
        use QSharpOp as Op;
        use semantic::ThreeQubitGateKind as G;

        // CCZ uses Clifft's decomposition: H 2; CCX 0 1 2; H 2
        let [q0, q1, q2] = [0, 1, 2];
        let decomposition: &[(Op, &[usize])] = match gate {
            G::CCX => &[(Op::CCNOT, &[q0, q1, q2])],
            G::CCZ => &[(Op::H, &[q2]), (Op::CCNOT, &[q0, q1, q2]), (Op::H, &[q2])],
        };
        self.compile_gate_recipe(
            Gate::Three(gate),
            qubits,
            decomposition.iter().copied(),
            source_spans,
        )
    }

    fn compile_pauli_product_gate(
        &mut self,
        product: &semantic::PauliProduct,
        gate: semantic::PauliProductGateKind,
        source_spans: InstructionSpans,
    ) -> Vec<ast::Stmt> {
        use QSharpOp as Op;
        use semantic::PauliProductGateKind as G;

        if product.factors.is_empty() {
            return vec![];
        }
        let op = match gate {
            G::S => Op::S,
            G::S_DAG => Op::SAdj,
            G::T => Op::T,
            G::T_DAG => Op::TAdj,
        };

        let op = if product.negated { op.adjoint() } else { op };
        self.conjugate_gate(product, op, source_spans)
    }

    fn compile_single_qubit_rotation(
        &mut self,
        axis: Pauli,
        angle: Angle,
        qubit: Qubit,
        source_spans: InstructionSpans,
    ) -> Vec<ast::Stmt> {
        use QSharpOp as Op;

        let op = match axis {
            X => Op::Rx,
            Y => Op::Ry,
            Z => Op::Rz,
        };
        vec![self.rotation_stmt(op, angle, &[qubit], source_spans)]
    }

    fn compile_two_qubit_rotation(
        &mut self,
        axis: semantic::PauliPair,
        angle: Angle,
        q0: Qubit,
        q1: Qubit,
        source_spans: InstructionSpans,
    ) -> Vec<ast::Stmt> {
        use QSharpOp as Op;

        let op = match axis {
            semantic::PauliPair::XX => Op::Rxx,
            semantic::PauliPair::YY => Op::Ryy,
            semantic::PauliPair::ZZ => Op::Rzz,
        };
        vec![self.rotation_stmt(op, angle, &[q0, q1], source_spans)]
    }

    /// `U3(θ, φ, λ) = Rz(φ) Ry(θ) Rz(λ)`, up to a global phase.
    fn compile_u3(
        &mut self,
        theta: Angle,
        phi: Angle,
        lambda: Angle,
        qubit: Qubit,
        source_spans: InstructionSpans,
    ) -> Vec<ast::Stmt> {
        use QSharpOp as Op;

        vec![
            self.rotation_stmt(Op::Rz, lambda, &[qubit], source_spans),
            self.rotation_stmt(Op::Ry, theta, &[qubit], source_spans),
            self.rotation_stmt(Op::Rz, phi, &[qubit], source_spans),
        ]
    }

    fn compile_pauli_product_rotation(
        &mut self,
        mut angle: Angle,
        product: &semantic::PauliProduct,
        source_spans: InstructionSpans,
    ) -> Vec<ast::Stmt> {
        if product.factors.is_empty() {
            return vec![];
        }
        if product.negated {
            angle.radians = -angle.radians;
        }
        self.conjugate_rotation(product, angle, source_spans)
    }

    /// `if record == One { Pauli(target); }`. In an outlined run `record` is a
    /// `lookback_k` parameter; otherwise it is the resolved scalar or chunk element.
    fn compile_classical_control(
        &mut self,
        control: semantic::MeasurementRecord,
        target: Qubit,
        pauli: Pauli,
        source_spans: InstructionSpans,
    ) -> Vec<ast::Stmt> {
        let Some(result_id) = self.resolve_record(control) else {
            return vec![];
        };

        let record = if self.gate_qubits.is_some() {
            build_path_ident_expr(lookback_name(control.offset), control.span, control.span)
        } else {
            build_record_read(result_id, &self.symbols.record_chunks, control.span)
        };
        vec![self.conditional_pauli_stmt(pauli, record, target, source_spans)]
    }

    fn compile_noise(
        &mut self,
        noise: &semantic::Noise,
        source_spans: InstructionSpans,
    ) -> Vec<ast::Stmt> {
        match noise {
            semantic::Noise::CorrelatedError {
                kind,
                probability,
                faults,
            } => match kind {
                // The chain's noise call is emitted when the chain is flushed.
                semantic::CorrelatedErrorKind::Initial => {
                    self.accumulate_correlated_noise(
                        source_spans.instruction_span,
                        probability.value,
                        faults,
                    );
                    vec![]
                }
                semantic::CorrelatedErrorKind::Else => {
                    self.continue_correlated_noise(
                        source_spans.instruction_span,
                        probability.value,
                        faults,
                    );
                    vec![]
                }
            },
            semantic::Noise::Depolarize2 {
                probability,
                q0,
                q1,
            } => {
                let table = self.noise_accumulator.build_noise_table(
                    2,
                    TWO_QUBIT_PAULIS.map(encode_pauli).to_vec(),
                    vec![probability.value / 15.0; 15],
                );
                vec![self.noise_table_stmt(table, &[*q0, *q1], source_spans)]
            }
            semantic::Noise::HeraldedErase { .. } => {
                self.unsupported("HERALDED_ERASE", source_spans.name_span);
                vec![]
            }
            semantic::Noise::HeraldedPauliChannel1 { .. } => {
                self.unsupported("HERALDED_PAULI_CHANNEL_1", source_spans.name_span);
                vec![]
            }
            semantic::Noise::PauliChannel1 { probabilities, q } => {
                let table = self.noise_accumulator.build_noise_table(
                    1,
                    SINGLE_QUBIT_PAULIS.map(encode_pauli).to_vec(),
                    probabilities.iter().map(|p| p.value).collect(),
                );
                vec![self.noise_table_stmt(table, &[*q], source_spans)]
            }
            semantic::Noise::PauliChannel2 {
                probabilities,
                q0,
                q1,
            } => {
                let table = self.noise_accumulator.build_noise_table(
                    2,
                    TWO_QUBIT_PAULIS.map(encode_pauli).to_vec(),
                    probabilities.iter().map(|p| p.value).collect(),
                );
                vec![self.noise_table_stmt(table, &[*q0, *q1], source_spans)]
            }
            semantic::Noise::SingleQubitNoise {
                kind,
                probability,
                q,
            } => match kind {
                semantic::SingleQubitNoiseKind::Depolarize => {
                    let table = self.noise_accumulator.build_noise_table(
                        1,
                        SINGLE_QUBIT_PAULIS.map(encode_pauli).to_vec(),
                        vec![probability.value / 3.0; 3],
                    );
                    vec![self.noise_table_stmt(table, &[*q], source_spans)]
                }
                semantic::SingleQubitNoiseKind::Fault(kind) => {
                    let table = self.noise_accumulator.build_noise_table(
                        1,
                        vec![encode_pauli(kind.as_str())],
                        vec![probability.value],
                    );
                    vec![self.noise_table_stmt(table, &[*q], source_spans)]
                }
            },
        }
    }

    fn compile_single_qubit_measurement(
        &mut self,
        reset: bool,
        observable: Pauli,
        readout_noise: Probability,
        negated: bool,
        qubit: Qubit,
        source_spans: InstructionSpans,
    ) -> Vec<ast::Stmt> {
        let basis_change = self.rotate_to_z_basis(observable, qubit, source_spans);
        self.compile_measurement(
            basis_change,
            qubit,
            reset,
            negated,
            readout_noise,
            source_spans,
        )
    }

    fn compile_two_qubit_measurement(
        &mut self,
        readout_noise: Probability,
        observable: semantic::PauliPair,
        negated: bool,
        q0: Qubit,
        q1: Qubit,
        source_spans: InstructionSpans,
    ) -> Vec<ast::Stmt> {
        use QSharpOp as Op;
        use semantic::PauliPair as P;

        // Stim's decompositions (into H, S, CX, M, R).
        match observable {
            // CX 0 1; H 0; M 0; H 0; CX 0 1
            P::XX => {
                let basis_change = self.multi_qubit_decomposition_stmts(
                    &[(Op::CNOT, &[q0, q1]), (Op::H, &[q0])],
                    source_spans,
                );
                self.compile_measurement(
                    basis_change,
                    q0,
                    false,
                    negated,
                    readout_noise,
                    source_spans,
                )
            }
            // S 0; S 1; CX 0 1; H 0; M 0; S 1; S 1; H 0; CX 0 1; S 0; S 1, with `S S` written as
            // `Z`. The uncompute is not the adjoint of the compute, so it can't use `within`.
            P::YY => {
                let mut stmts = self.multi_qubit_decomposition_stmts(
                    &[
                        (Op::S, &[q0]),
                        (Op::S, &[q1]),
                        (Op::CNOT, &[q0, q1]),
                        (Op::H, &[q0]),
                    ],
                    source_spans,
                );
                stmts.extend(self.compile_measurement(
                    vec![],
                    q0,
                    false,
                    negated,
                    readout_noise,
                    source_spans,
                ));
                stmts.extend(self.multi_qubit_decomposition_stmts(
                    &[
                        (Op::Z, &[q1]),
                        (Op::H, &[q0]),
                        (Op::CNOT, &[q0, q1]),
                        (Op::S, &[q0]),
                        (Op::S, &[q1]),
                    ],
                    source_spans,
                ));
                stmts
            }
            // CX 0 1; M 1; CX 0 1
            P::ZZ => {
                let basis_change =
                    self.multi_qubit_decomposition_stmts(&[(Op::CNOT, &[q0, q1])], source_spans);
                self.compile_measurement(
                    basis_change,
                    q1,
                    false,
                    negated,
                    readout_noise,
                    source_spans,
                )
            }
        }
    }

    fn compile_pauli_product_measurement(
        &mut self,
        readout_noise: Probability,
        product: &semantic::PauliProduct,
        source_spans: InstructionSpans,
    ) -> Vec<ast::Stmt> {
        if product.factors.is_empty() {
            return vec![];
        }
        let basis_change = self.map_pauli_product_to_z(&product.factors, source_spans);
        let qubit = product.factors[0].q;
        self.compile_measurement(
            basis_change,
            qubit,
            false,
            product.negated,
            readout_noise,
            source_spans,
        )
    }

    /// Compiles a measurement of the observable that `basis_change` maps to Z on `qubit`:
    /// `r_k = within { basis_change } apply { M(q) };`, with `MResetZ` if `reset`, then optional
    /// readout noise. A negated measurement also flips `qubit` with `X`.
    fn compile_measurement(
        &mut self,
        mut basis_change: Vec<ast::Stmt>,
        qubit: Qubit,
        reset: bool,
        negated: bool,
        readout_noise: Probability,
        source_spans: InstructionSpans,
    ) -> Vec<ast::Stmt> {
        let op = if reset {
            QSharpOp::MResetZ
        } else {
            QSharpOp::M
        };
        let measure = self.op_call_expr(op, &[qubit], source_spans);

        // Flip before measuring, and undo the flip afterwards unless the qubit is reset.
        let mut flip = Vec::new();
        if negated {
            let x = self.op_call_stmt(QSharpOp::X, &[qubit], source_spans);
            if reset {
                flip.push(x);
            } else {
                basis_change.push(x);
            }
        }

        let mut stmts = Vec::new();
        let measurement = if basis_change.is_empty() {
            stmts.extend(flip);
            measure
        } else {
            build_within_apply_expr(basis_change, flip, measure, source_spans.instruction_span)
        };

        let Some((result_id, record_stmt)) =
            self.record_result(measurement, source_spans.instruction_span)
        else {
            return stmts;
        };
        stmts.push(record_stmt);
        stmts.extend(self.readout_noise_stmt(readout_noise, result_id, source_spans));
        stmts
    }

    fn compile_peek_loss(
        &mut self,
        readout_noise: Probability,
        qubit: Qubit,
        source_spans: InstructionSpans,
    ) -> Vec<ast::Stmt> {
        let mut stmts = Vec::new();
        let Some((result_id, peek_loss_call)) = self.peek_loss(qubit, source_spans) else {
            return stmts;
        };
        stmts.push(peek_loss_call);
        stmts.extend(self.readout_noise_stmt(readout_noise, result_id, source_spans));
        stmts
    }

    /// The `let` bindings get a generated span so the debugger only stops at the `if`. Their values
    /// keep source spans so errors point at the REQUIRE.
    fn compile_require(
        &mut self,
        records: &[semantic::NegatableMeasurementRecord],
        source_spans: InstructionSpans,
    ) -> Vec<ast::Stmt> {
        let Some(result_ids) = records
            .iter()
            .map(|negatable_record| self.resolve_record(negatable_record.record))
            .collect::<Option<Vec<_>>>()
        else {
            return vec![];
        };

        // loss = IsLossResult(r_a) or IsLossResult(r_b) or …
        let loss_terms = result_ids
            .iter()
            .zip(records)
            .map(|(&r, record)| {
                build_record_read(r, &self.symbols.record_chunks, record.record.span)
            })
            .collect();
        let loss_expr = build_any_loss_expr(
            loss_terms,
            source_spans.name_span,
            source_spans.instruction_span,
        );

        // parity = (r_a == One) != (r_b == One) != …, with `Zero` for `!rec[..]`
        let parity_terms: Vec<ast::Expr> = result_ids
            .iter()
            .zip(records)
            .map(|(&r, record)| {
                let expected = if record.negated {
                    ast::Result::Zero
                } else {
                    ast::Result::One
                };
                let term = build_record_equals_expr(
                    build_record_read(r, &self.symbols.record_chunks, record.record.span),
                    expected,
                    source_spans.instruction_span,
                );
                // `==` and `!=` are non-associative in Q#, so chained terms need parentheses.
                if result_ids.len() > 1 {
                    wrap_expr_in_parens(term, source_spans.instruction_span)
                } else {
                    term
                }
            })
            .collect();
        let parity_expr =
            fold_exprs_with_op(ast::BinOp::Neq, parity_terms, source_spans.instruction_span);

        let (loss, loss_stmt) = self.bind_local("loss", loss_expr);
        let (parity, parity_stmt) = self.bind_local("parity", parity_expr);
        let restart_expr = build_binary_expr(
            false,
            ast::BinOp::OrL,
            loss,
            parity,
            source_spans.instruction_span,
        );
        let (restart, restart_stmt) = self.bind_local("restart", restart_expr);

        vec![
            loss_stmt,
            parity_stmt,
            restart_stmt,
            build_continue_if_stmt(restart, source_spans.instruction_span),
        ]
    }

    /// The `let` binding gets a generated span so the debugger only stops at the `if`. Its value
    /// keeps source spans so errors point at the NOTLEAKED.
    fn compile_not_leaked(
        &mut self,
        records: &[semantic::MeasurementRecord],
        source_spans: InstructionSpans,
    ) -> Vec<ast::Stmt> {
        let Some(result_ids) = records
            .iter()
            .map(|record| self.resolve_record(*record))
            .collect::<Option<Vec<_>>>()
        else {
            return vec![];
        };

        let mut has_error = false;
        for (&result_id, record) in result_ids.iter().zip(records) {
            if self.symbols.peek_loss_record_ids.contains(&result_id) {
                self.push_error(Error::NotLeakedOnPeekLoss { span: record.span });
                has_error = true;
            }
        }
        if has_error {
            return vec![];
        }

        // loss = IsLossResult(r_a) or IsLossResult(r_b) or …
        let loss_terms = result_ids
            .iter()
            .zip(records)
            .map(|(&r, record)| build_record_read(r, &self.symbols.record_chunks, record.span))
            .collect();
        let loss_expr = build_any_loss_expr(
            loss_terms,
            source_spans.name_span,
            source_spans.instruction_span,
        );

        let (loss, loss_stmt) = self.bind_local("loss", loss_expr);
        vec![
            loss_stmt,
            build_continue_if_stmt(loss, source_spans.instruction_span),
        ]
    }

    fn accumulate_correlated_noise(
        &mut self,
        instruction_span: Span,
        probability: f64,
        faults: &[semantic::Fault],
    ) {
        self.noise_accumulator.push_correlated_row(CorrelatedRow {
            probability,
            faults: faults.to_vec(),
            instruction_span,
        });
    }

    fn continue_correlated_noise(
        &mut self,
        instruction_span: Span,
        probability: f64,
        faults: &[semantic::Fault],
    ) {
        if self.noise_accumulator.current_correlated_group.is_none() {
            self.push_error(Error::OrphanedElseCorrelatedError {
                span: instruction_span,
            });
            return;
        }
        self.accumulate_correlated_noise(instruction_span, probability, faults);
    }

    fn finish_correlated_noise(&mut self) -> Option<ast::Stmt> {
        self.noise_accumulator.current_correlated_group.as_ref()?;
        let (noise_table, qubits, chain_span) =
            match self.noise_accumulator.flush_correlated_group() {
                Ok(flushed) => flushed,
                Err(error) => {
                    self.push_error(error);
                    return None;
                }
            };
        if qubits.is_empty() {
            // Every outcome cancelled to the identity, so there is no noise to apply.
            return None;
        }
        Some(self.noise_table_stmt(
            noise_table,
            &qubits,
            InstructionSpans {
                instruction_span: chain_span,
                name_span: chain_span,
            },
        ))
    }

    fn resolve_record(&self, record: semantic::MeasurementRecord) -> Option<ResultId> {
        self.symbols.record_count.checked_sub(record.offset)
    }

    fn unsupported(&mut self, instruction_name: &str, name_span: Span) {
        if self.errors.iter().any(|error| {
            matches!(
                error,
                Error::UnsupportedInstruction {
                    name: existing_name,
                    span,
                } if existing_name == instruction_name && *span == name_span
            )
        }) {
            return;
        }

        self.push_error(Error::UnsupportedInstruction {
            name: instruction_name.to_string(),
            span: name_span,
        });
    }

    fn peek_loss(
        &mut self,
        qubit: Qubit,
        source_spans: InstructionSpans,
    ) -> Option<(ResultId, ast::Stmt)> {
        let args = self.qubit_args(&[qubit]);
        self.declare_intrinsic(PEEK_LOSS_INTRINSIC, "Measurement", &["Qubit"], "Result");
        let peek_loss_call = build_intrinsic_call_expr(
            PEEK_LOSS_INTRINSIC,
            args,
            source_spans.name_span,
            source_spans.instruction_span,
        );
        let (result_id, assignment) =
            self.record_result(peek_loss_call, source_spans.instruction_span)?;
        self.symbols.peek_loss_record_ids.insert(result_id);
        Some((result_id, assignment))
    }

    /// `within { <product to Z on its first qubit> } apply { op(q_0); }`
    fn conjugate_gate(
        &mut self,
        product: &semantic::PauliProduct,
        op: QSharpOp,
        source_spans: InstructionSpans,
    ) -> Vec<ast::Stmt> {
        let within = self.map_pauli_product_to_z(&product.factors, source_spans);
        let apply = vec![self.op_call_stmt(op, &[product.factors[0].q], source_spans)];
        build_within_apply_stmts(within, apply, source_spans.instruction_span)
    }

    /// `within { <product to Z on its first qubit> } apply { Rz(angle, q_0); }`
    fn conjugate_rotation(
        &mut self,
        product: &semantic::PauliProduct,
        angle: Angle,
        source_spans: InstructionSpans,
    ) -> Vec<ast::Stmt> {
        let within = self.map_pauli_product_to_z(&product.factors, source_spans);
        let apply =
            vec![self.rotation_stmt(QSharpOp::Rz, angle, &[product.factors[0].q], source_spans)];
        build_within_apply_stmts(within, apply, source_spans.instruction_span)
    }

    /// Rotates each factor to the Z basis, then folds their parity onto the first qubit with
    /// CNOTs, so that the product acts as Z on the first qubit.
    fn map_pauli_product_to_z(
        &mut self,
        factors: &[semantic::PauliFactor],
        source_spans: InstructionSpans,
    ) -> Vec<ast::Stmt> {
        let focus = factors[0].q;
        let mut stmts: Vec<ast::Stmt> = factors
            .iter()
            .flat_map(|factor| self.rotate_to_z_basis(factor.pauli, factor.q, source_spans))
            .collect();
        stmts.extend(
            factors[1..]
                .iter()
                .map(|factor| self.op_call_stmt(QSharpOp::CNOT, &[factor.q, focus], source_spans)),
        );
        stmts
    }

    fn rotate_to_z_basis(
        &mut self,
        pauli: Pauli,
        qubit: Qubit,
        source_spans: InstructionSpans,
    ) -> Vec<ast::Stmt> {
        use QSharpOp as Op;
        let basis_change: &[Op] = match pauli {
            X => &[Op::H],
            Y => &[Op::SAdj, Op::H],
            Z => &[],
        };
        self.decomposition_stmts(basis_change, qubit, source_spans)
    }

    /// `{op}(qs[a], qs[b], …)`
    fn op_call_expr(
        &mut self,
        op: QSharpOp,
        qubits: &[Qubit],
        source_spans: InstructionSpans,
    ) -> ast::Expr {
        let args = self.qubit_args(qubits);
        build_qsharp_op_call_expr(
            op,
            args,
            source_spans.name_span,
            source_spans.instruction_span,
        )
    }

    /// `{op}(qs[a], qs[b], …);`
    fn op_call_stmt(
        &mut self,
        op: QSharpOp,
        qubits: &[Qubit],
        source_spans: InstructionSpans,
    ) -> ast::Stmt {
        build_stmt_semi_from_expr(self.op_call_expr(op, qubits, source_spans))
    }

    /// `{op}(qs[a]);` for each `op` in `decomposition`, all applied to the same qubit.
    fn decomposition_stmts(
        &mut self,
        decomposition: &[QSharpOp],
        qubit: Qubit,
        source_spans: InstructionSpans,
    ) -> Vec<ast::Stmt> {
        let mut stmts = Vec::new();
        for &op in decomposition {
            stmts.push(self.op_call_stmt(op, &[qubit], source_spans));
        }
        stmts
    }

    /// `{op}(qs[a], …);` for each `(op, qubits)` in `decomposition`, in order.
    fn multi_qubit_decomposition_stmts(
        &mut self,
        decomposition: &[(QSharpOp, &[Qubit])],
        source_spans: InstructionSpans,
    ) -> Vec<ast::Stmt> {
        let mut stmts = Vec::new();
        for &(op, qubits) in decomposition {
            stmts.push(self.op_call_stmt(op, qubits, source_spans));
        }
        stmts
    }

    /// `Controlled {op}([controls…], target);`
    fn controlled_op_call_stmt(
        &mut self,
        op: QSharpOp,
        controls: &[Qubit],
        target: Qubit,
        source_spans: InstructionSpans,
    ) -> ast::Stmt {
        let controls =
            build_expr_array_expr(self.qubit_args(controls), source_spans.instruction_span);
        let target = self.qubit_arg(target);
        build_controlled_qsharp_op_call_stmt(
            op,
            controls,
            target,
            source_spans.name_span,
            source_spans.instruction_span,
        )
    }

    /// `if r_k == One { {pauli}(qs[a]); }`
    fn conditional_pauli_stmt(
        &mut self,
        pauli: Pauli,
        record: ast::Expr,
        target: Qubit,
        source_spans: InstructionSpans,
    ) -> ast::Stmt {
        let op = match pauli {
            X => QSharpOp::X,
            Y => QSharpOp::Y,
            Z => QSharpOp::Z,
        };
        let condition =
            build_record_equals_expr(record, ast::Result::One, source_spans.instruction_span);
        let then_block = build_block(
            vec![self.op_call_stmt(op, &[target], source_spans)],
            source_spans.instruction_span,
        );
        build_stmt_semi_from_expr(build_if_expr_then_block(
            condition,
            then_block,
            source_spans.instruction_span,
        ))
    }

    /// `{op}(angle, qs[a], …);`
    fn rotation_stmt(
        &mut self,
        op: QSharpOp,
        angle: Angle,
        qubits: &[Qubit],
        source_spans: InstructionSpans,
    ) -> ast::Stmt {
        let mut args = vec![build_lit_double_expr(angle.radians, angle.span)];
        args.extend(self.qubit_args(qubits));
        build_stmt_semi_from_expr(build_qsharp_op_call_expr(
            op,
            args,
            source_spans.name_span,
            source_spans.instruction_span,
        ))
    }

    /// `let {prefix}_n = value;` with a fresh name `{prefix}_n`. Also returns a reference to it.
    /// The statement has GENERATED_SPAN, so that the debugger doesn't stop on it.
    fn bind_local(&mut self, prefix: &'static str, value: ast::Expr) -> (ast::Expr, ast::Stmt) {
        let name = self.symbols.fresh_name(prefix);
        let stmt = build_local_decl(
            &name,
            ast::Mutability::Immutable,
            value,
            GENERATED_SPAN,
            GENERATED_SPAN,
        );
        (
            build_path_ident_expr(name, GENERATED_SPAN, GENERATED_SPAN),
            stmt,
        )
    }

    /// `let r_k = value;` for a new record `r_k`, or `r_k = value;` when records are hoisted.
    fn record_result(
        &mut self,
        value: ast::Expr,
        instruction_span: Span,
    ) -> Option<(ResultId, ast::Stmt)> {
        let result_id = self.symbols.record_count;
        let Some(next) = result_id.checked_add(1) else {
            self.push_error(Error::TooManyRecords {
                span: instruction_span,
            });
            return None;
        };
        self.symbols.record_count = next;
        let stmt = if self.symbols.hoist_records {
            self.symbols.hoisted_record_ids.push(result_id);
            build_record_assign_stmt(result_id, value, instruction_span)
        } else {
            build_record_let_stmt(result_id, value, instruction_span)
        };
        Some((result_id, stmt))
    }

    /// Declares the intrinsic `@{attr}() operation {name}(…: {param_tys}) : {output}`, once.
    fn declare_intrinsic(&mut self, name: &str, attr: &str, param_tys: &[&str], output: &str) {
        self.symbols
            .declarations
            .entry(name.to_string())
            .or_insert(build_intrinsic_decl(
                name,
                attr,
                param_tys,
                output,
                GENERATED_SPAN,
            ));
    }

    /// `__quantum__rt__readout_noise(p, p, r_k);`, or nothing when `p` is 0.
    fn readout_noise_stmt(
        &mut self,
        readout_noise: Probability,
        result_id: ResultId,
        source_spans: InstructionSpans,
    ) -> Option<ast::Stmt> {
        if readout_noise.value <= 0.0 {
            return None;
        }
        let args = vec![
            build_lit_double_expr(readout_noise.value, readout_noise.span),
            build_lit_double_expr(readout_noise.value, readout_noise.span),
            build_record_expr(result_id, source_spans.instruction_span),
        ];
        self.declare_intrinsic(
            READOUT_NOISE_INTRINSIC,
            "NoiseIntrinsic",
            &["Double", "Double", "Result"],
            "Unit",
        );
        Some(build_intrinsic_call_stmt(
            READOUT_NOISE_INTRINSIC,
            args,
            source_spans.name_span,
            source_spans.instruction_span,
        ))
    }

    /// `qs[k]`, or `q_k` inside a gate lambda. Both refer to the same first-use qubit index;
    /// requesting `q_k` also arranges for `let q_k = qs[k];` at the start of `Main`.
    fn qubit_arg(&mut self, qubit: Qubit) -> ast::Expr {
        let id = self.symbols.allocate_qubit(qubit.id);
        if let Some(qubits) = &mut self.gate_qubits {
            qubits.insert(id);
            build_path_ident_expr(qubit_alias(id), qubit.span, qubit.span)
        } else {
            build_qubit_expr(id, qubit.span)
        }
    }

    /// The operands of a call, in STIM target order: `qs[a], qs[b], ...` in the circuit
    /// or `q_a, q_b, ...` in an outlined gate run.
    fn qubit_args(&mut self, qubits: &[Qubit]) -> Vec<ast::Expr> {
        qubits.iter().map(|&q| self.qubit_arg(q)).collect()
    }

    fn noise_table_stmt(
        &mut self,
        table: NoiseTable<f64>,
        qubits: &[Qubit],
        source_spans: InstructionSpans,
    ) -> ast::Stmt {
        let name = self.noise_accumulator.get_or_insert_intrinsic(table);
        let args = self.qubit_args(qubits);
        let param_tys = vec!["Qubit"; qubits.len()];
        self.declare_intrinsic(&name, "NoiseIntrinsic", &param_tys, "Unit");
        build_intrinsic_call_stmt(
            &name,
            args,
            source_spans.name_span,
            source_spans.instruction_span,
        )
    }

    fn push_error(&mut self, error: Error) {
        self.errors.push(error);
    }
}

/// Can this item be lowered inside a shared gate lambda? Its emitted code must not read or
/// append measurement records or transfer control to an enclosing SELECT. Ignored annotations
/// stay in the run because even an annotation can terminate a correlated-error chain.
fn is_gate_run_item(item: &semantic::Item) -> bool {
    use semantic::InstructionKind as I;
    let semantic::Item::Instruction(instruction) = item else {
        return false;
    };
    match instruction.kind {
        I::Annotation(semantic::Annotation::MeasurementPadding { .. })
        | I::Noise(
            semantic::Noise::HeraldedErase { .. } | semantic::Noise::HeraldedPauliChannel1 { .. },
        ) => false,
        I::Reset { .. }
        | I::SingleQubitGate { .. }
        | I::TwoQubitGate { .. }
        | I::ThreeQubitGate { .. }
        | I::PauliProductGate { .. }
        | I::Noise(_)
        | I::Annotation(_)
        | I::SingleQubitRotation { .. }
        | I::TwoQubitRotation { .. }
        | I::U3 { .. }
        | I::PauliProductRotation { .. } => true,
        I::ClassicallyControlledPauli { .. }
        | I::SingleQubitMeasurement { .. }
        | I::TwoQubitMeasurement { .. }
        | I::PauliProductMeasurement { .. }
        | I::PeekLoss { .. }
        | I::Require { .. }
        | I::NotLeaked { .. } => false,
    }
}

/// Outline a gate run only at three or more non-annotation instructions (after broadcasting).
/// Shorter runs stay inline rather than paying for a definition and a call per iteration.
fn worth_outlining(items: &[semantic::Item]) -> bool {
    items
        .iter()
        .filter(|item| {
            !matches!(
                item,
                semantic::Item::Instruction(semantic::Instruction {
                    kind: semantic::InstructionKind::Annotation(_),
                    ..
                })
            )
        })
        .nth(2)
        .is_some()
}

/// Number of results in one straight-line round with no executable lookback before its start.
/// Annotations emit no reads. Blocks, SELECT restarts, unsupported producers and PEEK_LOSS
/// (whose provenance NOTLEAKED checks later) retain scalar lowering.
fn independent_round_width(body: &[semantic::Item]) -> Option<u32> {
    use semantic::InstructionKind as I;
    body.iter().try_fold(0_u32, |width, item| {
        let semantic::Item::Instruction(inst) = item else {
            return None;
        };
        match &inst.kind {
            I::SingleQubitMeasurement { .. } | I::TwoQubitMeasurement { .. } => {
                width.checked_add(1)
            }
            I::PauliProductMeasurement { product, .. } if !product.factors.is_empty() => {
                width.checked_add(1)
            }
            I::ClassicallyControlledPauli { control, .. }
                if (1..=width).contains(&control.offset) =>
            {
                Some(width)
            }
            _ if is_gate_run_item(item) => Some(width),
            _ => None,
        }
    })
}

/// Unlike a gate lambda, a counted loop may read an earlier result: if the whole body appends
/// no records, `rec[-k]` names the same result on every iteration. Reject restart instructions
/// even inside nested blocks so the new loop cannot become the target of a SELECT `continue`.
fn can_loop_without_records(item: &semantic::Item) -> bool {
    match item {
        semantic::Item::Block(
            semantic::Block::RepeatBlock { body, .. } | semantic::Block::SelectBlock { body, .. },
        ) => body.iter().all(can_loop_without_records),
        semantic::Item::Instruction(semantic::Instruction {
            kind: semantic::InstructionKind::ClassicallyControlledPauli { .. },
            ..
        }) => true,
        _ => is_gate_run_item(item),
    }
}

pub fn compile(
    circuit: &semantic::Circuit,
    noise: &mut NoiseConfig<f64, f64>,
) -> Result<ast::Package, Vec<Error>> {
    Compiler::new(noise).into_package(circuit)
}
