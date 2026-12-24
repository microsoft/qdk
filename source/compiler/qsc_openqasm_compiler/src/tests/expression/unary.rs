// Copyright (c) Microsoft Corporation.
// Licensed under the MIT License.

use expect_test::expect;
use miette::Report;

use crate::tests::compile_qasm_to_qsharp;

#[test]
fn bitwise_not_int_fails() {
    let source = "
        int x = 5;
        int y = ~x;
    ";

    let Err(errors) = compile_qasm_to_qsharp(source) else {
        panic!("Expected error");
    };

    expect![[r#"
        [Qdk.Qasm.Lowerer.TypeDoesNotSupportedUnaryNegation

          x unary negation is not allowed for instances of int
           ,-[Test.qasm:3:18]
         2 |         int x = 5;
         3 |         int y = ~x;
           :                  ^
         4 |     
           `----
        ]"#]]
    .assert_eq(&format!("{errors:?}"));
}

#[test]
fn not_bool() -> miette::Result<(), Vec<Report>> {
    let source = "
        bool x = true;
        bool y = !x;
    ";

    let qsharp = compile_qasm_to_qsharp(source)?;
    expect![[r#"
        import Std.OpenQASM.Intrinsic.*;
        mutable x = true;
        mutable y = not x;
    "#]]
    .assert_eq(&qsharp);
    Ok(())
}

#[test]
fn not_result() -> miette::Result<(), Vec<Report>> {
    let source = "
        bit x = 1;
        bit y = !x;
    ";

    let qsharp = compile_qasm_to_qsharp(source)?;
    expect![[r#"
        import Std.OpenQASM.Intrinsic.*;
        mutable x = One;
        mutable y = Std.OpenQASM.Convert.BoolAsResult(not Std.OpenQASM.Convert.ResultAsBool(x));
    "#]]
    .assert_eq(&qsharp);
    Ok(())
}

#[test]
fn logical_not_int() -> miette::Result<(), Vec<Report>> {
    let source = "
        int x = 159;
        bool y = !x;
    ";

    let qsharp = compile_qasm_to_qsharp(source)?;
    expect![[r#"
        import Std.OpenQASM.Intrinsic.*;
        mutable x = 159;
        mutable y = not if x == 0 {
            false
        } else {
            true
        };
    "#]]
    .assert_eq(&qsharp);
    Ok(())
}

#[test]
fn bitwise_not_result() -> miette::Result<(), Vec<Report>> {
    let source = "
        bit[1] x;
        bool success = ~x[0];
    ";

    let qsharp = compile_qasm_to_qsharp(source)?;
    expect![[r#"
        import Std.OpenQASM.Intrinsic.*;
        mutable x = [Zero];
        mutable success = Std.OpenQASM.Convert.ResultAsBool(Std.OpenQASM.Convert.BoolAsResult(not Std.OpenQASM.Convert.ResultAsBool(x[0])));
    "#]]
    .assert_eq(&qsharp);
    Ok(())
}

#[test]
fn bitwise_not_bit() -> miette::Result<(), Vec<Report>> {
    let source = "
        bit x = 1;
        bit y = ~x;
    ";

    let qsharp = compile_qasm_to_qsharp(source)?;
    expect![[r#"
        import Std.OpenQASM.Intrinsic.*;
        mutable x = One;
        mutable y = Std.OpenQASM.Convert.BoolAsResult(not Std.OpenQASM.Convert.ResultAsBool(x));
    "#]]
    .assert_eq(&qsharp);
    Ok(())
}

#[test]
fn bitwise_not_bit_array() -> miette::Result<(), Vec<Report>> {
    let source = "
        bit[4] x = \"0011\";
        bit[4] y = ~x;
    ";

    let qsharp = compile_qasm_to_qsharp(source)?;
    expect![[r#"
        import Std.OpenQASM.Intrinsic.*;
        mutable x = [Zero, Zero, One, One];
        mutable y = Std.OpenQASM.Convert.IntAsResultArrayBE(~~~Std.OpenQASM.Convert.ResultArrayAsIntBE(x), 4);
    "#]]
    .assert_eq(&qsharp);
    Ok(())
}

#[test]
fn bitwise_not_uint_keeps_its_width() -> miette::Result<(), Vec<Report>> {
    let source = "
        uint[8] x = 5;
        uint[8] y = ~x;
        uint[8] z = ~x + 1;
    ";

    let qsharp = compile_qasm_to_qsharp(source)?;
    expect![[r#"
        import Std.OpenQASM.Intrinsic.*;
        mutable x = 5;
        mutable y = (~~~x &&& 255);
        mutable z = (~~~x &&& 255) + 1;
    "#]]
    .assert_eq(&qsharp);
    Ok(())
}

#[test]
fn bitwise_not_uint_64() -> miette::Result<(), Vec<Report>> {
    let source = "
        uint[64] x = 5;
        uint[64] y = ~x;
    ";

    let qsharp = compile_qasm_to_qsharp(source)?;
    expect![[r#"
        import Std.OpenQASM.Intrinsic.*;
        mutable x = 5;
        mutable y = ~~~x;
    "#]]
    .assert_eq(&qsharp);
    Ok(())
}

#[test]
fn bitwise_not_uint_without_width() -> miette::Result<(), Vec<Report>> {
    let source = "
        uint x = 5;
        uint y = ~x;
    ";

    let qsharp = compile_qasm_to_qsharp(source)?;
    expect![[r#"
        import Std.OpenQASM.Intrinsic.*;
        mutable x = 5;
        mutable y = ~~~x;
    "#]]
    .assert_eq(&qsharp);
    Ok(())
}

#[test]
fn logical_not_indexed_bit_array_in_if_cond() -> miette::Result<(), Vec<Report>> {
    let source = "
        bit[10] Classical;
        if (!Classical[1]) {
            Classical[0] = 1;
        }
    ";

    let qsharp = compile_qasm_to_qsharp(source)?;
    expect![[r#"
        import Std.OpenQASM.Intrinsic.*;
        mutable Classical = [Zero, Zero, Zero, Zero, Zero, Zero, Zero, Zero, Zero, Zero];
        if not Std.OpenQASM.Convert.ResultAsBool(Classical[1]) {
            set Classical[0] = One;
        };
    "#]]
    .assert_eq(&qsharp);
    Ok(())
}

#[test]
fn neg_angle() -> miette::Result<(), Vec<Report>> {
    let source = "
        angle[4] x = 1.0;
        angle[4] y = -x;
    ";

    let qsharp = compile_qasm_to_qsharp(source)?;
    expect![[r#"
        import Std.OpenQASM.Intrinsic.*;
        mutable x = new Std.OpenQASM.Angle.Angle {
            Value = 3,
            Size = 4
        };
        mutable y = Std.OpenQASM.Angle.NegAngle(x);
    "#]]
    .assert_eq(&qsharp);
    Ok(())
}

#[test]
fn notb_angle() -> miette::Result<(), Vec<Report>> {
    let source = "
        angle[4] x = 1.0;
        angle[4] y = ~x;
    ";

    let qsharp = compile_qasm_to_qsharp(source)?;
    expect![[r#"
        import Std.OpenQASM.Intrinsic.*;
        mutable x = new Std.OpenQASM.Angle.Angle {
            Value = 3,
            Size = 4
        };
        mutable y = Std.OpenQASM.Angle.AngleNotB(x);
    "#]]
    .assert_eq(&qsharp);
    Ok(())
}
