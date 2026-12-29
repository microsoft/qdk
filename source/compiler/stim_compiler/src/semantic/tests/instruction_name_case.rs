// Copyright (c) Microsoft Corporation.
// Licensed under the MIT License.

use super::check;
use crate::{parser, semantic};
use expect_test::expect;
use indoc::indoc;

/// Lowers `source` and renders the result, or the errors if there are any.
fn lower_to_string(source: &str) -> String {
    let (parsed, parser_errors) = parser::parse(source);
    assert!(
        parser_errors.is_empty(),
        "`{source}` failed to parse: {parser_errors:#?}"
    );
    let (circuit, errors) = semantic::lower(parsed);
    if errors.is_empty() {
        circuit.to_string()
    } else {
        format!("{errors:?}")
    }
}

/// Each pair has the same length, so the spans in the two lowered circuits match too.
fn assert_same_lowering(uppercase: &str, other_case: &str) {
    assert_eq!(
        lower_to_string(uppercase),
        lower_to_string(other_case),
        "`{other_case}` should lower like `{uppercase}`"
    );
}

#[test]
fn gates_with_lowercase_and_mixed_case_names_lower_like_uppercase() {
    for (uppercase, other_case) in [
        ("H 0", "h 0"),
        ("H_XZ 0", "h_xz 0"),
        ("SQRT_X_DAG 0", "Sqrt_X_Dag 0"),
        ("CX 0 1", "cx 0 1"),
        ("CNOT 0 1", "cnot 0 1"),
        ("ZCX 0 1", "zcx 0 1"),
        ("CCX 0 1 2", "ccx 0 1 2"),
        ("SPP X0*Z1", "spp X0*Z1"),
        ("R_X(0.5) 0", "r_x(0.5) 0"),
    ] {
        assert_same_lowering(uppercase, other_case);
    }
}

#[test]
fn measurements_resets_and_noise_with_lowercase_names_lower_like_uppercase() {
    for (uppercase, other_case) in [
        ("M 0", "m 0"),
        ("MRX 0", "mrx 0"),
        ("MXX 0 1", "Mxx 0 1"),
        ("MPP Z0", "Mpp Z0"),
        ("R 0", "r 0"),
        ("X_ERROR(0.1) 0", "x_error(0.1) 0"),
        ("DEPOLARIZE2(0.1) 0 1", "depolarize2(0.1) 0 1"),
        ("E(0.1) X0", "e(0.1) X0"),
        ("CORRELATED_ERROR(0.1) X0", "correlated_error(0.1) X0"),
    ] {
        assert_same_lowering(uppercase, other_case);
    }
}

#[test]
fn lowercase_pauli_targets_lower_like_uppercase() {
    for (uppercase, other_case) in [
        ("MPP X0 Y1 Z2", "MPP x0 y1 z2"),
        ("MPP X0*Z1", "MPP X0*z1"),
        ("SPP Z0", "SPP z0"),
        ("SPP_DAG !X0*Y1", "SPP_DAG !x0*Y1"),
        ("E(0.1) X0 Z1", "E(0.1) x0 z1"),
        (
            "CORRELATED_ERROR(0.1) X0\nELSE_CORRELATED_ERROR(0.2) Y1",
            "CORRELATED_ERROR(0.1) x0\nELSE_CORRELATED_ERROR(0.2) y1",
        ),
    ] {
        assert_same_lowering(uppercase, other_case);
    }
}

#[test]
fn annotations_and_blocks_with_lowercase_names_lower_like_uppercase() {
    for (uppercase, other_case) in [
        ("M 0\nDETECTOR rec[-1]", "m 0\ndetector rec[-1]"),
        (
            "M 0\nOBSERVABLE_INCLUDE(0) rec[-1]",
            "m 0\nobservable_include(0) rec[-1]",
        ),
        ("QUBIT_COORDS(1, 2) 0\nTICK", "qubit_coords(1, 2) 0\ntick"),
        ("REPEAT 2 {\n  H 0\n}", "repeat 2 {\n  h 0\n}"),
        ("REPEAT 2 {\n  H 0\n}", "Repeat 2 {\n  H 0\n}"),
    ] {
        assert_same_lowering(uppercase, other_case);
    }
}

#[test]
fn lowercase_mpp_of_an_identity_product_is_rejected_like_mpp() {
    let source = indoc! {"
        mpp X0*X0
    "};
    check(
        source,
        &expect![[r#"
        Qdk.Stim.Semantic.UnsupportedTarget

          x unsupported target in instruction: mpp
           ,----
         1 | mpp X0*X0
           :     ^^^^^
           `----
    "#]],
    );
}

#[test]
fn errors_name_the_instruction_as_written() {
    let source = indoc! {"
        x_error 0
    "};
    check(
        source,
        &expect![[r#"
        Qdk.Stim.Semantic.MissingArg

          x missing argument in instruction: x_error
           ,----
         1 | x_error 0
           : ^^^^^^^^^
           `----
    "#]],
    );
}

#[test]
fn unknown_lowercase_instruction_is_still_reported() {
    let source = indoc! {"
        hadamard 0
    "};
    check(
        source,
        &expect![[r#"
        Qdk.Stim.Semantic.UnknownInstruction

          x unknown instruction: hadamard
           ,----
         1 | hadamard 0
           : ^^^^^^^^^^
           `----
    "#]],
    );
}
