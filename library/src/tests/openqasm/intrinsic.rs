// Copyright (c) Microsoft Corporation.
// Licensed under the MIT License.

use crate::tests::test_expression;
use indoc::indoc;
use qsc::interpret::Value;

// `CheckOperationsAreEqual` ignores global phase, so gates whose phase matters
// are compared in their controlled form.

#[test]
fn check_csx_matches_controlled_sx() {
    test_expression(
        indoc! {r#"{
            import Std.OpenQASM.Intrinsic.*;
            Std.Diagnostics.CheckOperationsAreEqual(
                2,
                qs => csx(qs[0], qs[1]),
                qs => Controlled SX([qs[0]], qs[1])
            )
        }"#},
        &Value::Bool(true),
    );
}

#[test]
fn check_cu3_matches_qelib1_definition() {
    test_expression(
        indoc! {r#"{
            import Std.OpenQASM.Angle.*;
            import Std.OpenQASM.Intrinsic.*;
            // `phi + lambda` is above 2π, where wrapped `Angle` arithmetic would change the phase.
            let (theta, phi, lambda) = (0.7, 4.0, 5.0);
            let angle = value -> DoubleAsAngle(value, 53);
            Std.Diagnostics.CheckOperationsAreEqual(
                2,
                qs => cu3(angle(theta), angle(phi), angle(lambda), qs[0], qs[1]),
                qs => {
                    R1((lambda + phi) / 2.0, qs[0]);
                    R1((lambda - phi) / 2.0, qs[1]);
                    CNOT(qs[0], qs[1]);
                    Rz(-(phi + lambda) / 2.0, qs[1]);
                    Ry(-theta / 2.0, qs[1]);
                    CNOT(qs[0], qs[1]);
                    Ry(theta / 2.0, qs[1]);
                    Rz(phi, qs[1]);
                }
            )
        }"#},
        &Value::Bool(true),
    );
}

#[test]
fn check_controlled_rzx_matches_zx_rotation() {
    test_expression(
        indoc! {r#"{
            import Std.OpenQASM.Angle.*;
            import Std.OpenQASM.Intrinsic.*;
            let theta = 0.7;
            Std.Diagnostics.CheckOperationsAreEqual(
                3,
                qs => Controlled rzx([qs[0]], (DoubleAsAngle(theta, 53), qs[1], qs[2])),
                qs => Controlled Exp([qs[0]], ([PauliZ, PauliX], -theta / 2.0, qs[1..2]))
            )
        }"#},
        &Value::Bool(true),
    );
}

#[test]
fn check_controlled_ecr_matches_echoed_zx_rotations() {
    test_expression(
        indoc! {r#"{
            import Std.OpenQASM.Intrinsic.*;
            let theta = Std.Math.PI() / 4.0;
            Std.Diagnostics.CheckOperationsAreEqual(
                3,
                qs => Controlled ecr([qs[0]], (qs[1], qs[2])),
                qs => {
                    Controlled Exp([qs[0]], ([PauliZ, PauliX], -theta / 2.0, qs[1..2]));
                    Controlled X([qs[0]], qs[1]);
                    Controlled Exp([qs[0]], ([PauliZ, PauliX], theta / 2.0, qs[1..2]));
                }
            )
        }"#},
        &Value::Bool(true),
    );
}
