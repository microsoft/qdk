// Copyright (c) Microsoft Corporation.
// Licensed under the MIT License.

use super::check;
use expect_test::expect;

#[test]
fn pauli_targets() {
    check(
        "X0 Y12 Z345",
        &expect![[r#"
            pauli(X0) [0-2]
            pauli(Y12) [3-6]
            pauli(Z345) [7-11]"#]],
    );
}

#[test]
fn loss_targets() {
    check(
        "L0 L12",
        &expect![[r#"
            loss(L0) [0-2]
            loss(L12) [3-6]"#]],
    );
}

#[test]
fn pauli_prefix_does_not_make_every_identifier_a_target() {
    check(
        "X Y Z X_ERROR XYZ X1foo",
        &expect![[r#"
            instruction_name(X) [0-1]
            instruction_name(Y) [2-3]
            instruction_name(Z) [4-5]
            instruction_name(X_ERROR) [6-13]
            instruction_name(XYZ) [14-17]
            instruction_name(X1foo) [18-23]"#]],
    );
}

#[test]
fn loss_prefix_does_not_make_every_identifier_a_target() {
    check(
        "L LOSS_ERROR Loss L1foo",
        &expect![[r#"
            instruction_name(L) [0-1]
            instruction_name(LOSS_ERROR) [2-12]
            instruction_name(Loss) [13-17]
            instruction_name(L1foo) [18-23]"#]],
    );
}

#[test]
fn pauli_product() {
    check(
        "X0*!Y2",
        &expect![[r#"
            pauli(X0) [0-2]
            star(*) [2-3]
            bang(!) [3-4]
            pauli(Y2) [4-6]"#]],
    );
}

#[test]
fn lowercase_pauli_targets_require_a_qubit_index() {
    check(
        "x0 y1 z2 l3 x x_error x1foo",
        &expect![[r#"
            pauli(x0) [0-2]
            pauli(y1) [3-5]
            pauli(z2) [6-8]
            instruction_name(l3) [9-11]
            instruction_name(x) [12-13]
            instruction_name(x_error) [14-21]
            instruction_name(x1foo) [22-27]"#]],
    );
}

#[test]
fn large_indices_are_still_targets() {
    check(
        "X4294967296 L4294967296",
        &expect![[r#"
            pauli(X4294967296) [0-11]
            loss(L4294967296) [12-23]"#]],
    );
}
