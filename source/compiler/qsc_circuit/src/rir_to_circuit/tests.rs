// Copyright (c) Microsoft Corporation.
// Licensed under the MIT License.

mod logical_stack_trace;

use super::known_gate_spec;

#[test]
fn recognizes_pauli_measurement_intrinsics() {
    let mx = known_gate_spec("__quantum__qis__mx__body")
        .expect("MX should be recognized as a measurement gate");
    let my = known_gate_spec("__quantum__qis__my__body")
        .expect("MY should be recognized as a measurement gate");

    assert_eq!(mx.name, "MX");
    assert_eq!(my.name, "MY");
}

#[test]
fn recognizes_two_qubit_measurement_intrinsics() {
    let mxx = known_gate_spec("__quantum__qis__mxx__body")
        .expect("MXX should be recognized as a two-qubit measurement gate");
    let myy = known_gate_spec("__quantum__qis__myy__body")
        .expect("MYY should be recognized as a two-qubit measurement gate");
    let mzz = known_gate_spec("__quantum__qis__mzz__body")
        .expect("MZZ should be recognized as a two-qubit measurement gate");
    let mzy = known_gate_spec("__quantum__qis__mzy__body")
        .expect("MZY should be recognized as a two-qubit measurement gate");

    assert_eq!(mxx.name, "MXX");
    assert_eq!(myy.name, "MYY");
    assert_eq!(mzz.name, "MZZ");
    assert_eq!(mzy.name, "MZY");
}
