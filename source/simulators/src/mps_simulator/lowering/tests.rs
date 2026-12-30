// Copyright (c) Microsoft Corporation.
// Licensed under the MIT License.

//! Lowering's rules ([`lower`]): a batch's calls become steps, in order,
//! on the sites the qubit order gives their qubits; a gate's step is its
//! matrix at its angle, sign included; a measurement, joint or not, reads
//! its qubits in its basis and leaves them in the state it read; and a
//! call the MPS simulation method refuses fails, naming what it refuses.
//! Each test lowers calls with the qubits placed by [`placed`] and checks
//! the steps.

use std::convert::Infallible;
use std::f64::consts::{FRAC_1_SQRT_2, FRAC_PI_2};

use num_complex::Complex64;
use qsc_data_structures::measurement::{JointMeasurementBasis, MeasurementBasis};

use crate::mps_simulator::MpsResumerError;
use crate::mps_simulator::lowering::{SiteGate, SiteStep, lower};
use crate::mps_simulator::qubit_order::QubitOrder;
use crate::qir::{OperatorMatrix, QirCall, QirGate, QirInstruction};

/// A batch's calls become steps, in order, each on the sites the qubit
/// order gives its qubits. With qubits 0 to 3 on sites 2, 0, 3 and 1
/// ([`placed`]), each row is the calls and their steps. A two-qubit gate
/// keeps its operand order, so `cx(0, 3)` acts on sites 2 then 1, and
/// `cx(3, 0)` on sites 1 then 2; a `move` changes no state, so it has no
/// step.
#[test]
fn each_call_acts_on_the_sites_the_order_gives_its_qubits() {
    let (h, cx) = (&QirGate::H.matrix_at(None), &QirGate::Cx.matrix_at(None));
    let rows = [
        ("a gate", vec![one(QirGate::H, 1)], vec![gate_on(h, &[0])]),
        (
            "a two-qubit gate, in its operand order",
            vec![two(QirGate::Cx, 0, 3), two(QirGate::Cx, 3, 0)],
            vec![gate_on(cx, &[2, 1]), gate_on(cx, &[1, 2])],
        ),
        (
            "a measurement",
            vec![measure(MeasurementBasis::Z, 2, 5)],
            vec![SiteStep::Measure {
                site: 3,
                result: 5,
                reset: false,
            }],
        ),
        (
            "a measure-reset",
            vec![QirCall::MeasureReset {
                qubit: 3,
                result: 1,
            }],
            vec![SiteStep::Measure {
                site: 1,
                result: 1,
                reset: true,
            }],
        ),
        (
            "a reset",
            vec![QirCall::Reset { qubit: 0 }],
            vec![SiteStep::Reset { site: 2 }],
        ),
        ("a move", vec![QirCall::Move { qubit: 2 }], vec![]),
        (
            "a batch's calls, in order",
            vec![
                QirCall::Reset { qubit: 0 },
                QirCall::Move { qubit: 2 },
                one(QirGate::H, 1),
            ],
            vec![SiteStep::Reset { site: 2 }, gate_on(h, &[0])],
        ),
    ];
    for (label, calls, steps) in rows {
        assert_eq!(lowered(&calls), steps, "{label}");
    }
}

/// A gate's step is its matrix at its angle ([`QirGate::matrix_at`]): the
/// angle is passed on unchanged, sign included. Which way an angle turns
/// is QIR's rule, tested in `qir/gate/tests.rs`. Each row is `ry` on
/// qubit 0, on site 2, by π/2 or −π/2, whose matrices differ.
#[test]
fn a_gates_step_is_its_matrix_at_its_angle_sign_included() {
    for angle in [FRAC_PI_2, -FRAC_PI_2] {
        let ry = QirCall::Gate {
            gate: QirGate::Ry,
            qubits: (0, None),
            angle: Some(angle),
        };
        assert_eq!(
            lowered(&[ry]),
            [gate_on(&QirGate::Ry.matrix_at(Some(angle)), &[2])],
            "ry by {angle}"
        );
    }
}

/// A measurement reads the qubit in its basis: the gates before its draw
/// in Z turn each state of the basis into the Z state of the value it
/// reads, up to a phase. So `mx` reads |+⟩ as 0 and |−⟩ as 1, and `my`
/// reads |+i⟩ as 0 and |−i⟩ as 1. Each row is a state and the value its
/// basis's measurement reads ([`basis_states`]).
#[test]
fn a_measurement_reads_the_qubit_in_its_basis() {
    for (label, basis, state, value) in basis_states() {
        let (before, _) = around_its_draw(basis);
        assert!(
            same_up_to_phase(applied(&before, state), z_state(value)),
            "{label}"
        );
    }
}

/// A measurement leaves the qubit in the state it read: the gates after
/// its draw in Z turn the Z state the draw left back into the basis's
/// state of that value, up to a phase. So after `mx` reads 0, the qubit is
/// at |+⟩. Each row is a state and the value its basis's measurement reads
/// ([`basis_states`]).
#[test]
fn a_measurement_leaves_the_state_it_read() {
    for (label, basis, state, value) in basis_states() {
        let (_, after) = around_its_draw(basis);
        assert!(
            same_up_to_phase(applied(&after, z_state(value)), state),
            "{label}"
        );
    }
}

/// A joint measurement reads its two qubits' observable in its basis: the
/// gates before its draw in Z turn the observable its basis names (X⊗X for
/// `mxx`, Z⊗Y for `mzy`) into Z on the site drawn. So the draw reads 0 on
/// the observable's +1 eigenstates and 1 on its −1 ones. Each row is a
/// basis, measured on qubits 0 and 3, on sites 2 and 1, so the operand
/// order runs against the chain's ([`around_its_joint_draw`]).
#[test]
fn a_joint_measurement_reads_the_observable_of_its_basis() {
    for basis in JOINT_BASES {
        let (before, drawn, _) = around_its_joint_draw(basis);
        let read = pair_product(&adjoint(&before), &pair_product(&z_at(drawn), &before));
        assert!(same_operator(&read, &observable(basis)), "{basis:?}");
    }
}

/// A joint measurement leaves the state it read: the gates after its draw
/// undo those before it, up to a phase. So the draw's projection on the
/// value it read becomes the projection on the observable's eigenspace of
/// that value, as a joint measurement leaves its qubits. Each row is a
/// basis, measured as in [`around_its_joint_draw`].
#[test]
fn a_joint_measurement_leaves_the_state_it_read() {
    for basis in JOINT_BASES {
        let (before, _, after) = around_its_joint_draw(basis);
        assert!(
            is_a_global_phase(&pair_product(&after, &before)),
            "{basis:?}"
        );
    }
}

/// A call the MPS simulation method refuses fails, naming what it
/// refuses: the instruction, for a call the method does not run, and the
/// instruction and the qubit, for a gate or a joint measurement on one
/// qubit twice. Each row is the calls after an `h`, which the method runs:
/// readout noise, a loss check, `cx` on qubit 1 twice, `mzz` on qubit 2
/// twice, and readout noise then a loss check, which fails on the first.
#[test]
fn a_refused_call_fails_naming_what_it_refuses() {
    let readout_noise = QirCall::ReadoutNoise {
        zero_as_one: 0.1,
        one_as_zero: 0.1,
        result: 0,
    };
    let peek_loss = QirCall::PeekLoss {
        qubit: 0,
        result: 0,
    };
    let unsupported = |instruction| Refusal {
        instruction,
        qubit: None,
    };
    let rows = [
        (
            "readout noise",
            vec![readout_noise.clone()],
            unsupported(QirInstruction::ReadoutNoise),
        ),
        (
            "a loss check",
            vec![peek_loss.clone()],
            unsupported(QirInstruction::PeekLoss),
        ),
        (
            "a gate on one qubit twice",
            vec![two(QirGate::Cx, 1, 1)],
            Refusal {
                instruction: QirInstruction::Gate(QirGate::Cx),
                qubit: Some(1),
            },
        ),
        (
            "a joint measurement on one qubit twice",
            vec![QirCall::JointMeasure {
                basis: JointMeasurementBasis::ZZ,
                qubits: (2, 2),
                result: 0,
            }],
            Refusal {
                instruction: QirInstruction::JointMeasure(JointMeasurementBasis::ZZ),
                qubit: Some(2),
            },
        ),
        (
            "two refused calls",
            vec![readout_noise, peek_loss],
            unsupported(QirInstruction::ReadoutNoise),
        ),
    ];
    for (label, refused, refusal) in rows {
        let calls = [&[one(QirGate::H, 0)][..], &refused].concat();
        let error = lower::<Infallible>(&calls, &placed()).expect_err(label);
        assert_eq!(Refusal::of(&error), Some(refusal), "{label}: {error:?}");
    }
}

/// Qubits 0 to 3 on sites 2, 0, 3 and 1: no qubit on the site of its own
/// index, so a step on a qubit's index, not its site, shows.
fn placed() -> QubitOrder {
    QubitOrder::from_sites(vec![2, 0, 3, 1])
}

/// The steps of `calls`, with the qubits [`placed`].
fn lowered(calls: &[QirCall]) -> Vec<SiteStep> {
    lower::<Infallible>(calls, &placed()).expect("the method runs every call")
}

/// The call of the one-qubit `gate` on `qubit`.
fn one(gate: QirGate, qubit: u32) -> QirCall {
    QirCall::Gate {
        gate,
        qubits: (qubit, None),
        angle: None,
    }
}

/// The call of the two-qubit `gate` on `first` and `second`, in that
/// order.
fn two(gate: QirGate, first: u32, second: u32) -> QirCall {
    QirCall::Gate {
        gate,
        qubits: (first, Some(second)),
        angle: None,
    }
}

/// The call measuring `qubit` in `basis` into `result`.
fn measure(basis: MeasurementBasis, qubit: u32, result: u32) -> QirCall {
    QirCall::Measure {
        basis,
        qubit,
        result,
    }
}

/// The step applying `matrix` on `sites`.
fn gate_on(matrix: &OperatorMatrix, sites: &[usize]) -> SiteStep {
    SiteStep::Apply(SiteGate::new(matrix, sites))
}

/// What a lowering fails with when it reaches a refused call: the
/// instruction it names, and the qubit it names, for a gate or a joint
/// measurement on one qubit twice.
#[derive(Debug, PartialEq)]
struct Refusal {
    /// The instruction refused.
    instruction: QirInstruction,
    /// The qubit named twice; `None` for a call the method does not run.
    qubit: Option<u32>,
}

impl Refusal {
    /// The refusal `error` is; `None` when it is none.
    fn of<E>(error: &MpsResumerError<E>) -> Option<Self> {
        match *error {
            MpsResumerError::Unsupported { instruction } => Some(Self {
                instruction,
                qubit: None,
            }),
            MpsResumerError::RepeatedQubit { instruction, qubit } => Some(Self {
                instruction,
                qubit: Some(qubit),
            }),
            _ => None,
        }
    }
}

/// A qubit's state: its amplitudes on |0⟩ and |1⟩.
type State = [Complex64; 2];

/// A one-qubit operator, row-major `M[out][in]`, as
/// [`OperatorMatrix::One`] holds it.
type Operator = [Complex64; 4];

/// Each state of each basis, and the value a measurement in its basis
/// reads it as.
fn basis_states() -> [(&'static str, MeasurementBasis, State, u8); 6] {
    let r = Complex64::new(FRAC_1_SQRT_2, 0.0);
    let i_r = Complex64::new(0.0, FRAC_1_SQRT_2);
    [
        ("|0⟩ by mz", MeasurementBasis::Z, z_state(0), 0),
        ("|1⟩ by mz", MeasurementBasis::Z, z_state(1), 1),
        ("|+⟩ by mx", MeasurementBasis::X, [r, r], 0),
        ("|−⟩ by mx", MeasurementBasis::X, [r, -r], 1),
        ("|+i⟩ by my", MeasurementBasis::Y, [r, i_r], 0),
        ("|−i⟩ by my", MeasurementBasis::Y, [r, -i_r], 1),
    ]
}

/// The steps of a measurement of qubit 0, on site 2, in `basis`, around
/// its draw: the operator of the gates before it, and of those after it,
/// each in the order they run. Checks that there is one draw, a
/// measurement of site 2 into its result, and that every gate acts on
/// site 2.
fn around_its_draw(basis: MeasurementBasis) -> (Operator, Operator) {
    let (zero, one) = (Complex64::new(0.0, 0.0), Complex64::new(1.0, 0.0));
    let identity = [one, zero, zero, one];
    let (mut before, mut after, mut draws) = (identity, identity, 0);
    for step in lowered(&[measure(basis, 0, 4)]) {
        match step {
            SiteStep::Apply(gate) => {
                assert_eq!(gate.sites(), [2], "{basis:?}: a gate on the qubit's site");
                let OperatorMatrix::One(matrix) = gate.matrix else {
                    panic!("{basis:?}: a one-qubit gate");
                };
                let operator = if draws == 0 { &mut before } else { &mut after };
                *operator = product(&matrix, operator);
            }
            SiteStep::Measure {
                site: 2,
                result: 4,
                reset: false,
            } => draws += 1,
            other => panic!("{basis:?}: a step that is no draw of the qubit: {other:?}"),
        }
    }
    assert_eq!(draws, 1, "{basis:?}: one draw");
    (before, after)
}

/// The Z state of `value`: |0⟩ or |1⟩.
fn z_state(value: u8) -> State {
    let mut state = [Complex64::new(0.0, 0.0); 2];
    state[usize::from(value)] = Complex64::new(1.0, 0.0);
    state
}

/// The operator of `second` run after `first`.
fn product(second: &Operator, first: &Operator) -> Operator {
    let entry = |row: usize, column: usize| {
        second[row * 2] * first[column] + second[row * 2 + 1] * first[2 + column]
    };
    [entry(0, 0), entry(0, 1), entry(1, 0), entry(1, 1)]
}

/// `operator` applied to `state`.
fn applied(operator: &Operator, state: State) -> State {
    [
        operator[0] * state[0] + operator[1] * state[1],
        operator[2] * state[0] + operator[3] * state[1],
    ]
}

/// Whether the unit states `a` and `b` are the same state, up to a
/// global phase and to rounding: their overlap has modulus 1.
fn same_up_to_phase(a: State, b: State) -> bool {
    let overlap = a[0].conj() * b[0] + a[1].conj() * b[1];
    (overlap.norm() - 1.0).abs() < 1e-12
}

/// Every basis of a joint measurement.
const JOINT_BASES: [JointMeasurementBasis; 4] = [
    JointMeasurementBasis::XX,
    JointMeasurementBasis::YY,
    JointMeasurementBasis::ZZ,
    JointMeasurementBasis::ZY,
];

/// An operator on the two qubits of a joint measurement, row-major
/// `M[out][in]`, the first qubit the most significant: position 0 is the
/// first qubit, position 1 the second.
type PairOperator = [Complex64; 16];

/// The steps of a joint measurement of qubits 0 and 3, on sites 2 and 1,
/// in `basis`, around its draw: the operator of the gates before it, the
/// position of the qubit it draws, and the operator of the gates after
/// it. Checks that there is one draw, a measurement into its result, and
/// that every step acts on the two qubits' sites.
fn around_its_joint_draw(basis: JointMeasurementBasis) -> (PairOperator, usize, PairOperator) {
    let position = |site: usize| match site {
        2 => 0,
        1 => 1,
        other => panic!("{basis:?}: a step on site {other}, off the two qubits"),
    };
    let measured = QirCall::JointMeasure {
        basis,
        qubits: (0, 3),
        result: 4,
    };
    let identity = pair_identity();
    let (mut before, mut after, mut drawn) = (identity, identity, None);
    for step in lowered(&[measured]) {
        match step {
            SiteStep::Apply(gate) => {
                let positions: Vec<usize> = gate.sites().iter().map(|&s| position(s)).collect();
                let operator = if drawn.is_none() {
                    &mut before
                } else {
                    &mut after
                };
                *operator = pair_product(&embedded(&gate.matrix, &positions), operator);
            }
            SiteStep::Measure {
                site,
                result: 4,
                reset: false,
            } => {
                assert!(drawn.is_none(), "{basis:?}: one draw");
                drawn = Some(position(site));
            }
            other => panic!("{basis:?}: a step that is no gate or draw: {other:?}"),
        }
    }
    (before, drawn.expect("a draw"), after)
}

/// The bits of a two-qubit basis index: the first qubit's, then the
/// second's.
fn bits(index: usize) -> [usize; 2] {
    [index >> 1, index & 1]
}

/// `matrix` acting on the qubits at `positions`, in its operand order, as
/// an operator on the pair.
fn embedded(matrix: &OperatorMatrix, positions: &[usize]) -> PairOperator {
    let mut operator = [Complex64::new(0.0, 0.0); 16];
    for (out, row) in operator.as_chunks_mut::<4>().0.iter_mut().enumerate() {
        for (input, entry) in row.iter_mut().enumerate() {
            let (out_bits, in_bits) = (bits(out), bits(input));
            *entry = match (matrix, positions) {
                (OperatorMatrix::One(m), &[p]) if out_bits[1 - p] == in_bits[1 - p] => {
                    m[out_bits[p] * 2 + in_bits[p]]
                }
                (OperatorMatrix::One(_), _) => Complex64::new(0.0, 0.0),
                (OperatorMatrix::Two(m), &[p, q]) => {
                    m[(out_bits[p] * 2 + out_bits[q]) * 4 + in_bits[p] * 2 + in_bits[q]]
                }
                (OperatorMatrix::Two(_), _) => panic!("a two-qubit gate on two positions"),
            };
        }
    }
    operator
}

/// The identity on the pair.
fn pair_identity() -> PairOperator {
    let mut identity = [Complex64::new(0.0, 0.0); 16];
    for diagonal in [0, 5, 10, 15] {
        identity[diagonal] = Complex64::new(1.0, 0.0);
    }
    identity
}

/// The operator of `second` run after `first`.
fn pair_product(second: &PairOperator, first: &PairOperator) -> PairOperator {
    let mut operator = [Complex64::new(0.0, 0.0); 16];
    for (out, row) in operator.as_chunks_mut::<4>().0.iter_mut().enumerate() {
        for (input, entry) in row.iter_mut().enumerate() {
            *entry = (0..4)
                .map(|k| second[out * 4 + k] * first[k * 4 + input])
                .sum();
        }
    }
    operator
}

/// The adjoint of `operator`: its conjugate transpose.
fn adjoint(operator: &PairOperator) -> PairOperator {
    let mut adjoint = [Complex64::new(0.0, 0.0); 16];
    for (out, row) in adjoint.as_chunks_mut::<4>().0.iter_mut().enumerate() {
        for (input, entry) in row.iter_mut().enumerate() {
            *entry = operator[input * 4 + out].conj();
        }
    }
    adjoint
}

/// Z on the qubit at `position`, the identity on the other.
fn z_at(position: usize) -> PairOperator {
    let z = [1.0, 0.0, 0.0, -1.0].map(|x| Complex64::new(x, 0.0));
    embedded(&OperatorMatrix::One(z), &[position])
}

/// The observable `basis` names: the Pauli of its first letter on the
/// first qubit, times that of its second letter on the second.
fn observable(basis: JointMeasurementBasis) -> PairOperator {
    let (zero, one, i) = (
        Complex64::new(0.0, 0.0),
        Complex64::new(1.0, 0.0),
        Complex64::new(0.0, 1.0),
    );
    let x = [zero, one, one, zero];
    let y = [zero, -i, i, zero];
    let z = [one, zero, zero, -one];
    let (first, second) = match basis {
        JointMeasurementBasis::XX => (x, x),
        JointMeasurementBasis::YY => (y, y),
        JointMeasurementBasis::ZZ => (z, z),
        JointMeasurementBasis::ZY => (z, y),
    };
    pair_product(
        &embedded(&OperatorMatrix::One(first), &[0]),
        &embedded(&OperatorMatrix::One(second), &[1]),
    )
}

/// Whether `a` and `b` are the same operator, up to rounding.
fn same_operator(a: &PairOperator, b: &PairOperator) -> bool {
    a.iter().zip(b).all(|(x, y)| (x - y).norm() < 1e-12)
}

/// Whether the unitary `operator` is the identity times a phase, up to
/// rounding: its trace has modulus 4.
fn is_a_global_phase(operator: &PairOperator) -> bool {
    let trace: Complex64 = [0, 5, 10, 15].iter().map(|&d| operator[d]).sum();
    (trace.norm() - 4.0).abs() < 1e-12
}
