// Copyright (c) Microsoft Corporation.
// Licensed under the MIT License.

use crate::tests::test_expression_with_lib;
use indoc::indoc;
use qsc::interpret::Value;

// Reference circuits for Qiskit's `RCCXGate` and `RC3XGate`. They are compared
// under `Controlled` so that a global phase difference is observable.
const REFERENCE_GATES: &str = indoc! {r#"
    namespace Test {
        operation RCCX(a : Qubit, b : Qubit, t : Qubit) : Unit is Adj + Ctl {
            H(t); T(t);
            CNOT(b, t); Adjoint T(t);
            CNOT(a, t); T(t);
            CNOT(b, t); Adjoint T(t);
            H(t);
        }

        operation RC3X(a : Qubit, b : Qubit, c : Qubit, t : Qubit) : Unit is Adj + Ctl {
            H(t); T(t);
            CNOT(c, t); Adjoint T(t); H(t);
            CNOT(a, t); T(t);
            CNOT(b, t); Adjoint T(t);
            CNOT(a, t); T(t);
            CNOT(b, t); Adjoint T(t);
            H(t); T(t);
            CNOT(c, t); Adjoint T(t);
            H(t);
        }
    }
"#};

#[test]
fn check_rccx_matches_reference_under_control() {
    test_expression_with_lib(
        indoc! {r#"
            Std.Diagnostics.CheckOperationsAreEqual(
                4,
                qs => Controlled Std.OpenQASM.Intrinsic.rccx([qs[0]], (qs[1], qs[2], qs[3])),
                qs => Controlled Test.RCCX([qs[0]], (qs[1], qs[2], qs[3])))
        "#},
        REFERENCE_GATES,
        &Value::Bool(true),
    );
}

#[test]
fn check_rc3x_matches_reference_under_control() {
    test_expression_with_lib(
        indoc! {r#"
            Std.Diagnostics.CheckOperationsAreEqual(
                5,
                qs => Controlled Std.OpenQASM.Intrinsic.rc3x([qs[0]], (qs[1], qs[2], qs[3], qs[4])),
                qs => Controlled Test.RC3X([qs[0]], (qs[1], qs[2], qs[3], qs[4])))
        "#},
        REFERENCE_GATES,
        &Value::Bool(true),
    );
}
