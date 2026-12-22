// Copyright (c) Microsoft Corporation.
// Licensed under the MIT License.

use super::{test_expression_with_lib, test_expression_with_lib_and_profile};
use indoc::indoc;
use qsc::{interpret::Value, target::Profile};

// Tests for Std.TableLookup namespace

const SELECT_TEST_LIB: &str = include_str!("resources/src/select.qs");

#[test]
fn check_select_exhaustive_bitwidth_0() {
    test_expression_with_lib(
        "Test.TestSelect(0, 10)",
        SELECT_TEST_LIB,
        &Value::tuple(vec![].into(), None),
    );
}

#[test]
fn check_select_exhaustive_bitwidth_1() {
    test_expression_with_lib(
        "Test.TestSelect(1, 10)",
        SELECT_TEST_LIB,
        &Value::tuple(vec![].into(), None),
    );
}

#[test]
fn check_select_exhaustive_bitwidth_2() {
    test_expression_with_lib(
        "Test.TestSelect(2, 10)",
        SELECT_TEST_LIB,
        &Value::tuple(vec![].into(), None),
    );
}

#[test]
fn check_select_exhaustive_bitwidth_3() {
    test_expression_with_lib(
        "Test.TestSelect(3, 10)",
        SELECT_TEST_LIB,
        &Value::tuple(vec![].into(), None),
    );
}

#[test]
fn check_select_exhaustive_bitwidth_4() {
    test_expression_with_lib(
        "Test.TestSelect(4, 10)",
        SELECT_TEST_LIB,
        &Value::tuple(vec![].into(), None),
    );
}

#[test]
fn check_select_with_measured_data_in_adaptive_profile() {
    // Estimate caching in `Select` must not make its control flow depend on the data.
    test_expression_with_lib_and_profile(
        "Test.SelectMeasuredData()",
        indoc! {"
            namespace Test {
                operation SelectMeasuredData() : Result[] {
                    use (flag, address, target) = (Qubit(), Qubit[1], Qubit[1]);
                    let bit = MResetZ(flag) == One;
                    Std.TableLookup.Select([[bit], [not bit]], address, target);
                    MResetEachZ(address + target)
                }
            }
        "},
        Profile::AdaptiveRI,
        &Value::Array(vec![Value::RESULT_ZERO, Value::RESULT_ZERO].into()),
    );
}

#[test]
fn check_select_fuzz() {
    test_expression_with_lib(
        "Test.TestSelectFuzz(10)",
        SELECT_TEST_LIB,
        &Value::tuple(vec![].into(), None),
    );
}

#[test]
fn check_select_phase() {
    test_expression_with_lib(
        "Test.TestSelectPhase()",
        SELECT_TEST_LIB,
        &Value::tuple(vec![].into(), None),
    );
}

#[test]
fn check_select_longer_address() {
    test_expression_with_lib(
        "Test.TestSelectLongerAddress()",
        SELECT_TEST_LIB,
        &Value::tuple(vec![].into(), None),
    );
}
