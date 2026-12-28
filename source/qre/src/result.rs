// Copyright (c) Microsoft Corporation.
// Licensed under the MIT License.

use std::{
    fmt::Display,
    ops::{Deref, DerefMut},
};

use rustc_hash::{FxHashMap, FxHashSet};

use crate::{Error, ISA, ParetoFrontier2D, ParetoItem2D, Property};

/// Controls how individual error contributions passed to
/// [`EstimationResult::add_error`] are composed into the total error.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum ErrorComposition {
    /// Union bound: contributions are summed (`Σ pᵢ`). This is the default and
    /// preserves the historical behavior. The resulting error can exceed 1.0.
    #[default]
    UnionBound,
    /// Product composition: contributions are combined as `1 − ∏(1 − pᵢ)`,
    /// treating each contribution as an independent error event. The resulting
    /// error is always in `[0, 1)`.
    Product,
}

#[derive(Clone, Default)]
pub struct EstimationResult {
    qubits: u64,
    runtime: u64,
    error: f64,
    error_composition: ErrorComposition,
    factories: FxHashMap<u64, FactoryResult>,
    isa: ISA,
    isa_index: Option<usize>,
    trace_index: Option<usize>,
    properties: FxHashMap<u64, Property>,
}

impl EstimationResult {
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    #[must_use]
    pub fn qubits(&self) -> u64 {
        self.qubits
    }

    #[must_use]
    pub fn runtime(&self) -> u64 {
        self.runtime
    }

    #[must_use]
    pub fn error(&self) -> f64 {
        self.error
    }

    #[must_use]
    pub fn factories(&self) -> &FxHashMap<u64, FactoryResult> {
        &self.factories
    }

    pub fn set_qubits(&mut self, qubits: u64) {
        self.qubits = qubits;
    }

    pub fn set_runtime(&mut self, runtime: u64) {
        self.runtime = runtime;
    }

    pub fn set_error(&mut self, error: f64) {
        self.error = error;
    }

    /// Returns the composition mode used by [`Self::add_error`].
    #[must_use]
    pub fn error_composition(&self) -> ErrorComposition {
        self.error_composition
    }

    /// Sets the composition mode used by [`Self::add_error`].
    pub fn set_error_composition(&mut self, composition: ErrorComposition) {
        self.error_composition = composition;
    }

    /// Adds to the current qubit count and returns the new value.
    pub fn add_qubits(&mut self, qubits: u64) -> u64 {
        self.qubits += qubits;
        self.qubits
    }

    /// Adds to the current runtime and returns the new value.
    pub fn add_runtime(&mut self, runtime: u64) -> u64 {
        self.runtime += runtime;
        self.runtime
    }

    /// Composes `count` copies of an error of rate `rate` into the current total
    /// error according to the configured [`ErrorComposition`] and returns the
    /// new total error.
    ///
    /// For [`ErrorComposition::UnionBound`] the contribution `rate * count` is
    /// summed. For [`ErrorComposition::Product`] the survival probability
    /// `1 − error` is multiplied by `(1 − rate)^count`, i.e.
    /// `error ← 1 − (1 − error) · (1 − rate)^count`.
    ///
    /// In both modes the total error is non-decreasing in `rate` and `count`.
    pub fn add_error(&mut self, rate: f64, count: f64) -> f64 {
        match self.error_composition {
            ErrorComposition::UnionBound => {
                self.error += rate * count;
            }
            ErrorComposition::Product => {
                self.error = 1.0 - (1.0 - self.error) * (1.0 - rate).powf(count);
            }
        }
        self.error
    }

    pub fn add_factory_result(&mut self, id: u64, result: FactoryResult) {
        self.factories.insert(id, result);
    }

    pub fn set_isa(&mut self, isa: ISA) {
        self.isa = isa;
    }

    #[must_use]
    pub fn isa(&self) -> &ISA {
        &self.isa
    }

    pub fn set_isa_index(&mut self, index: usize) {
        self.isa_index = Some(index);
    }

    #[must_use]
    pub fn isa_index(&self) -> Option<usize> {
        self.isa_index
    }

    pub fn set_trace_index(&mut self, index: usize) {
        self.trace_index = Some(index);
    }

    #[must_use]
    pub fn trace_index(&self) -> Option<usize> {
        self.trace_index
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

    #[must_use]
    pub fn properties(&self) -> &FxHashMap<u64, Property> {
        &self.properties
    }
}

impl Display for EstimationResult {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "Qubits: {}, Runtime: {}, Error: {}",
            self.qubits, self.runtime, self.error
        )?;

        if !self.factories.is_empty() {
            for (id, factory) in &self.factories {
                write!(
                    f,
                    ", {id}: {} runs x {} copies",
                    factory.runs(),
                    factory.copies()
                )?;
            }
        }

        Ok(())
    }
}

impl ParetoItem2D for EstimationResult {
    type Objective1 = u64; // qubits
    type Objective2 = u64; // runtime

    fn objective1(&self) -> Self::Objective1 {
        self.qubits
    }

    fn objective2(&self) -> Self::Objective2 {
        self.runtime
    }

    fn wins_tie(&self, other: &Self) -> bool {
        self.error < other.error
    }
}

/// Lightweight summary of a successful estimation, used to identify
/// post-processing candidates without storing full results.
#[derive(Clone, Copy)]
pub struct ResultSummary {
    pub trace_index: usize,
    pub isa_index: usize,
    pub qubits: u64,
    pub runtime: u64,
}

#[derive(Default)]
pub struct EstimationCollection {
    frontier: ParetoFrontier2D<EstimationResult>,
    /// Lightweight summaries of ALL successful estimates (not just Pareto).
    all_summaries: Vec<ResultSummary>,
    total_jobs: usize,
    successful_estimates: usize,
    isas: Vec<ISA>,
    /// Errors for failed estimates.
    errors: Vec<String>,
    /// Number of candidate estimates rejected for exceeding the error budget.
    maximum_error_exceeded: usize,
    /// Minimum final error among candidates that completed without an error cutoff.
    minimum_error_for_success: Option<f64>,
    /// Instruction IDs required by traces but absent from every available ISA.
    missing_instruction_ids: FxHashSet<u64>,
}

impl EstimationCollection {
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    #[must_use]
    pub fn total_jobs(&self) -> usize {
        self.total_jobs
    }

    pub fn set_total_jobs(&mut self, total_jobs: usize) {
        self.total_jobs = total_jobs;
    }

    #[must_use]
    pub fn successful_estimates(&self) -> usize {
        self.successful_estimates
    }

    pub fn set_successful_estimates(&mut self, successful_estimates: usize) {
        self.successful_estimates = successful_estimates;
    }

    pub fn record_successful_error(&mut self, error: f64) {
        self.minimum_error_for_success = Some(
            self.minimum_error_for_success
                .map_or(error, |minimum| minimum.min(error)),
        );
    }

    #[must_use]
    pub fn minimum_error_for_success(&self) -> Option<f64> {
        self.minimum_error_for_success
    }

    pub fn push_summary(&mut self, summary: ResultSummary) {
        self.all_summaries.push(summary);
    }

    #[must_use]
    pub fn all_summaries(&self) -> &[ResultSummary] {
        &self.all_summaries
    }

    pub fn push_isa(&mut self, isa: ISA) -> usize {
        self.isas.push(isa);
        self.isas.len() - 1
    }

    pub fn set_isas(&mut self, isas: Vec<ISA>) {
        self.isas = isas;
    }

    #[must_use]
    pub fn isas(&self) -> &[ISA] {
        &self.isas
    }

    pub fn push_error(&mut self, err: &Error) {
        if let Error::MaximumErrorExceeded { .. } = err {
            self.record_maximum_error_exceeded();
        }
        self.errors.push(err.to_string());
    }

    pub fn record_maximum_error_exceeded(&mut self) {
        self.maximum_error_exceeded += 1;
    }

    pub fn record_missing_instruction(&mut self, id: u64) {
        self.missing_instruction_ids.insert(id);
    }

    #[must_use]
    pub fn maximum_error_exceeded(&self) -> usize {
        self.maximum_error_exceeded
    }

    #[must_use]
    pub fn missing_instruction_ids(&self) -> &FxHashSet<u64> {
        &self.missing_instruction_ids
    }

    #[must_use]
    pub fn errors(&self) -> &[String] {
        &self.errors
    }
}

impl Deref for EstimationCollection {
    type Target = ParetoFrontier2D<EstimationResult>;

    fn deref(&self) -> &Self::Target {
        &self.frontier
    }
}

impl DerefMut for EstimationCollection {
    fn deref_mut(&mut self) -> &mut Self::Target {
        &mut self.frontier
    }
}

#[derive(Clone)]
pub struct FactoryResult {
    copies: u64,
    runs: u64,
    states: u64,
    error_rate: f64,
}

impl FactoryResult {
    #[must_use]
    pub fn new(copies: u64, runs: u64, states: u64, error_rate: f64) -> Self {
        Self {
            copies,
            runs,
            states,
            error_rate,
        }
    }

    #[must_use]
    pub fn copies(&self) -> u64 {
        self.copies
    }

    #[must_use]
    pub fn runs(&self) -> u64 {
        self.runs
    }

    #[must_use]
    pub fn states(&self) -> u64 {
        self.states
    }

    #[must_use]
    pub fn error_rate(&self) -> f64 {
        self.error_rate
    }
}
