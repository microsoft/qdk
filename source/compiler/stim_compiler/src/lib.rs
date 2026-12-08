// Copyright (c) Microsoft Corporation.
// Licensed under the MIT License.

use std::sync::Arc;

use crate::error::Error;
use crate::parser::parse;
use miette::Report;
use qdk_simulators::noise_config::NoiseConfig;
use qsc::ast::Package;
use qsc::compile::package_store_with_stdlib;
use qsc::hir::PackageId;
use qsc::target::Profile;
use qsc::{SourceMap, TargetCapabilityFlags};

mod ast_builder;
pub mod compiler;
mod error;
pub mod lex;
pub mod parser;
pub mod semantic;

/// Compiles a Stim circuit to a Q# AST whose `Main` returns the measurement records. The noise
/// channels it uses are added to `noise` as intrinsics.
///
/// A repeat that neither appends results nor restarts a SELECT can become a Q# `for` loop;
/// a `rec[-k]` read in that loop refers to the same preceding measurement on every iteration.
/// A sufficiently large straight-line measured repeat with only round-local feedback can
/// call the round directly in a fixed-count loop and append its results in order. Only the
/// loop's local accumulator is mutable; later lookbacks index the immutable flat chunk.
/// Repeats with cross-round feedback, loss peeks, or SELECT
/// retries keep their scalar record bindings. Both paths can share gate sequences via
/// a `Unit => Unit` operation capturing individual qubits. For long immutable repeats with
/// overlapping gate operands at both ends, one shared call applies a round's trailing gates
/// followed by the next round's leading gates. The first prefix and last suffix run separately.
/// Repeated runs of measurement-controlled Pauli corrections can share a helper too: each
/// call passes the actual `Result` for each distinct `rec[-k]`, rather than capturing the
/// first round's measurements. This keeps correction order and loss handling unchanged.
/// Reused composite gates may share a named operation with scalar qubit arguments. Its body
/// contains the original primitive gates in order; identities and direct mappings stay inline.
/// Repeated `MPP` measurements can likewise share an adjointable basis change for the same
/// ordered Pauli axes. The existing `within`/`apply` still handles inversion and uncomputation;
/// each site produces its own result and applies readout noise after uncomputation.
/// The target profile determines whether loops and calls survive in QIR. `Main` always returns
/// the full measurement record in order, not just results referenced by detectors or feedback.
pub fn compile_to_qsharp_ast(
    src: &str,
    noise: &mut NoiseConfig<f64, f64>,
) -> Result<Package, Vec<Report>> {
    // Create an Arc of `source` so that each error can reference
    // the source without making copies of a potentially large string.
    let src_ref = Arc::new(src.to_string());
    let (ast, parser_errors) = parse(src);
    if !parser_errors.is_empty() {
        return Err(parser_errors
            .into_iter()
            .map(Error::from)
            .map(|e| Report::new(e).with_source_code(src_ref.clone()))
            .collect());
    }
    let (semantic_ast, semantic_errors) = semantic::lower(ast);
    if !semantic_errors.is_empty() {
        return Err(semantic_errors
            .into_iter()
            .map(Error::from)
            .map(|e| Report::new(e).with_source_code(src_ref.clone()))
            .collect());
    }
    compiler::compile(&semantic_ast, noise).map_err(|errors| {
        errors
            .into_iter()
            .map(Error::from)
            .map(|e| Report::new(e).with_source_code(src_ref.clone()))
            .collect()
    })
}

/// Compiles a Stim circuit to Q# source code. See [`compile_to_qsharp_ast`].
pub fn compile_to_qsharp(
    src: &str,
    noise: &mut NoiseConfig<f64, f64>,
) -> Result<String, Vec<Report>> {
    let package = compile_to_qsharp_ast(src, noise)?;
    Ok(qsc::codegen::qsharp::write_package_string(&package))
}

/// Compiles a Stim circuit to QIR for the Adaptive profile. See [`compile_to_qsharp_ast`].
pub fn compile_to_qir(src: &str, noise: &mut NoiseConfig<f64, f64>) -> Result<String, Vec<Report>> {
    let package = compile_to_qsharp_ast(src, noise)?;
    let capabilities = TargetCapabilityFlags::from(Profile::Adaptive);
    let (std_id, mut store) = package_store_with_stdlib(capabilities);
    let dependencies = [(PackageId::CORE, None), (std_id, None)];
    let sources = SourceMap::new([("".into(), src.into())], None);
    qsc::codegen::qir::get_qir_from_ast(&mut store, &dependencies, package, sources, capabilities)
        // Warnings are dropped.
        .map(|generated| generated.qir)
        .map_err(|errors| errors.into_iter().map(Report::new).collect())
}

/// Formats a list of Stim errors into a single string.
pub fn format_stim_errors(errors: Vec<miette::Report>) -> String {
    errors
        .iter()
        .map(|e| format!("{e:?}"))
        .collect::<Vec<_>>()
        .join("\n")
}
