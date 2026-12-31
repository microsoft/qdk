// Copyright (c) Microsoft Corporation.
// Licensed under the MIT License.

mod aliases;
mod argument_arity;
mod argument_values;
mod block_lowering;
mod block_validation;
mod instruction_lowering;
mod instruction_name_case;
mod measurement_record_bounds;
mod pauli_product_canonicalization;
mod repeated_qubit_targets;
mod select_scoping;
mod target_arity;
mod target_broadcasting;
mod target_types;

use expect_test::Expect;
use miette::Report;

fn check(source: &str, expect: &Expect) {
    let (parser_ast, parser_errors) = crate::parser::parse(source);
    assert!(
        parser_errors.is_empty(),
        "semantic tests require syntactically valid input"
    );

    let (semantic_ast, errors) = crate::semantic::lower(parser_ast);
    let actual = if errors.is_empty() {
        semantic_ast.to_string()
    } else {
        errors
            .into_iter()
            .map(|error| {
                format!(
                    "{:?}",
                    Report::new(error).with_source_code(source.to_string())
                )
            })
            .collect::<Vec<_>>()
            .join("\n")
    };

    expect.assert_eq(&actual);
}
