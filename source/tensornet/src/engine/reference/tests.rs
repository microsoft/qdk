// Copyright (c) Microsoft Corporation.
// Licensed under the MIT License.

//! The exact reference's promises, each pinned by a test: its layout of
//! basis states and operators, its refusals and failures, its exact reads
//! (probabilities, conditionals, expectations, projections) down to the
//! precision its rustdoc states, and its chain, whose bonds are the
//! Schmidt ranks with the threshold its rustdoc states.
//!
//! Every other engine is checked against the reference, so a fault here
//! would pass a wrong engine or fail a right one. Hence its Schmidt ranks
//! are also checked against an independent singular value decomposition,
//! nalgebra's, on random circuits.

use crate::reference::{ExactReference, ReferenceError, ReferenceState};
use crate::sampling::SplitMix64;
use crate::test_utils::{c, cx, hadamard};
use crate::{MpsEngine, MpsEngineError, MpsShape, Pauli, PauliSum, PauliTerm, Refusal};
use nalgebra::DMatrix;
use num_complex::Complex64;
use std::f64::consts::{FRAC_1_SQRT_2, FRAC_PI_4};

const ENGINE: ExactReference = ExactReference;

fn prepared(sites: usize) -> ReferenceState {
    let capacity = MpsShape::qubit_chain(sites, usize::MAX).expect("the test's sites form a chain");
    ENGINE
        .prepare(&capacity)
        .expect("the test's sites are held")
}

fn apply(state: &mut ReferenceState, sites: &[usize], matrix: &[Complex64]) {
    ENGINE
        .apply(state, sites, matrix)
        .expect("the test's gates are unitary, on sites the state has");
}

/// (|00⟩ + |11⟩)/√2 on sites 0 and 1, the others |0⟩.
fn bell(sites: usize) -> ReferenceState {
    let mut state = prepared(sites);
    apply(&mut state, &[0], &hadamard());
    apply(&mut state, &[0, 1], &cx());
    state
}

fn observable(
    identity_coefficient: Complex64,
    terms: &[(Complex64, &[(usize, Pauli)])],
) -> PauliSum {
    let terms = terms
        .iter()
        .map(|(coefficient, factors)| {
            PauliTerm::new(*coefficient, factors.to_vec()).expect("a term on distinct sites")
        })
        .collect();
    PauliSum::new(identity_coefficient, terms).expect("finite coefficients")
}

fn expectation(state: &ReferenceState, observable: &PauliSum) -> Complex64 {
    ENGINE
        .expectation(state, observable)
        .expect("the observable is on the state's sites")
}

#[test]
fn a_prepared_state_is_all_zeros() {
    let state = prepared(3);
    let amplitudes: Vec<Complex64> = (0..8).map(|i| state.amplitude(i)).collect();
    assert_eq!(amplitudes[0], c(1.0, 0.0));
    assert!(amplitudes[1..].iter().all(|&a| a == c(0.0, 0.0)));
}

/// A prepared state is a product state, so its chain has every bond 1: on
/// three sites, and on the one site of a one-qubit program's state.
#[test]
fn a_prepared_state_is_a_product_chain() {
    let rows = [
        (
            3,
            MpsShape::qubit_chain(3, 1).expect("three sites form a chain"),
        ),
        (
            1,
            MpsShape::new(vec![vec![2]]).expect("a lone qubit is a chain"),
        ),
    ];
    for (sites, expected) in rows {
        let shape = ENGINE
            .shape(&prepared(sites))
            .expect("the reference reports its chain");
        assert_eq!(shape, expected, "{sites} sites");
    }
}

#[test]
fn basis_state_i_has_site_k_as_bit_k() {
    let mut state = prepared(3);
    apply(&mut state, &[1], &Pauli::X.matrix());
    assert_eq!(state.amplitude(0b010), c(1.0, 0.0));
}

/// CX on [a, b] flips site b when site a is set; on [b, a], the reverse:
/// on neighbours, and on distant sites, the site between them untouched.
#[test]
fn the_first_site_of_an_operator_is_its_most_significant_bit() {
    // (sites, [a, b], the basis state after CX on [a, b], then on [b, a])
    let rows = [(2, [0, 1], 0b11, 0b10), (3, [0, 2], 0b101, 0b100)];
    for (sites, [a, b], after, after_reversed) in rows {
        let mut state = prepared(sites);
        apply(&mut state, &[a], &Pauli::X.matrix());
        apply(&mut state, &[a, b], &cx());
        assert_eq!(state.amplitude(after), c(1.0, 0.0), "CX on [{a}, {b}]");
        apply(&mut state, &[b, a], &cx());
        assert_eq!(
            state.amplitude(after_reversed),
            c(1.0, 0.0),
            "CX on [{b}, {a}]"
        );
    }
}

#[test]
fn the_reference_holds_its_largest_number_of_sites() {
    let state = prepared(ExactReference::MAX_SITES);
    assert_eq!(state.site_count(), ExactReference::MAX_SITES);
}

/// Another engine holds such a state, so the reference fails rather than
/// refuses.
#[test]
fn more_sites_than_the_reference_holds_is_a_failure_not_a_refusal() {
    let sites = ExactReference::MAX_SITES + 1;
    let capacity = MpsShape::qubit_chain(sites, 2).expect("the sites form a chain");
    let error = ENGINE
        .prepare(&capacity)
        .expect_err("the reference holds at most MAX_SITES sites");
    assert_eq!(
        error,
        ReferenceError::ChainTooLong {
            requested: sites,
            max: ExactReference::MAX_SITES
        }
    );
    assert_eq!(error.refusal(), None);
}

/// A capacity no engine takes is refused, whatever its size.
#[test]
fn a_refused_capacity_is_refused_before_its_size_is_checked() {
    let mut sites = vec![vec![2, 1]];
    sites.extend((0..ExactReference::MAX_SITES - 1).map(|_| vec![1, 2, 1]));
    sites.push(vec![1, 3]);
    let capacity = MpsShape::new(sites).expect("a chain of bond one");
    assert_eq!(
        ENGINE.prepare(&capacity).map_err(|e| e.refusal().cloned()),
        Err(Some(Refusal::NotTwoLevel {
            site: ExactReference::MAX_SITES,
            levels: 3
        }))
    );
}

#[test]
fn an_error_holding_a_refusal_displays_as_the_refusal() {
    let error = ReferenceError::from(Refusal::NoSites);
    assert_eq!(error.to_string(), Refusal::NoSites.to_string());
}

/// A refused apply leaves the state as it was: a measurement's projector
/// passed as a gate, refused only once its deviation from unitary is
/// measured, the last of the contract's checks.
#[test]
fn a_refused_apply_leaves_the_state_unchanged() {
    let projector = [c(1.0, 0.0), c(0.0, 0.0), c(0.0, 0.0), c(0.0, 0.0)];
    let mut state = bell(2);
    let before = state.clone();
    let refused = ENGINE.apply(&mut state, &[1], &projector);
    assert_eq!(
        refused.map_err(|e| e.refusal().cloned()),
        Err(Some(Refusal::NotUnitary { deviation: 1.0 }))
    );
    assert_eq!(state, before, "the state changed");
}

/// On (|00⟩ + |11⟩)/√2, site 1 is One only on |11⟩, half the weight.
#[test]
fn the_probability_of_one_is_the_weight_of_the_states_where_the_site_is_one() {
    let p1 = ENGINE
        .probability_of_one(&bell(2), 1)
        .expect("site 1 exists");
    assert!((p1 - 0.5).abs() < 1e-12, "{p1}");
}

/// On (|00⟩ + |11⟩)/√2 projected on site 0's value, site 1 takes that
/// value.
#[test]
fn a_conditional_probability_is_that_of_the_state_projected_on_the_condition() {
    let state = bell(3);
    assert_eq!(
        ENGINE.conditional_probability_of_one(&state, 1, &[(0, true)]),
        Ok(1.0)
    );
    assert_eq!(
        ENGINE.conditional_probability_of_one(&state, 1, &[(0, false)]),
        Ok(0.0)
    );
}

/// The basis states a condition visits are exactly those that agree with
/// it, in increasing order: against a filter of all 2⁴ indices, for no
/// condition, a condition on every site, and ones on contiguous and
/// non-contiguous sites.
#[test]
fn a_condition_visits_exactly_the_basis_states_that_agree_with_it() {
    let state = prepared(4);
    for (mask, want) in [
        (0b0000, 0b0000),
        (0b1111, 0b1010),
        (0b0011, 0b0001),
        (0b1001, 0b1000),
        (0b0100, 0b0100),
    ] {
        let visited: Vec<usize> = state.matching_indices(mask, want).collect();
        let agreeing: Vec<usize> = (0..16).filter(|i| i & mask == want).collect();
        assert_eq!(visited, agreeing, "mask {mask:04b}, want {want:04b}");
    }
}

/// A read keeps ⟨ψ|ψ⟩ for the reads after it, so gates that then change
/// ⟨ψ|ψ⟩ must drop what it kept. Site 0 rotated by 0.35 has P(One) =
/// s² = sin²(0.35); sixteen gates diag(1, 1 + 4e-10), each within the
/// unitarity tolerance, then scale its |1⟩ weight by g² = (1 + 4e-10)³²,
/// so P(One) becomes s²g² / (c² + s²g²). Dividing by the ⟨ψ|ψ⟩ = 1 kept
/// before the gates would give s²g², about 1.8e-10 off.
#[test]
fn a_read_after_gates_that_change_the_norm_divides_by_the_new_norm() {
    let (s, k) = 0.35f64.sin_cos();
    let mut state = prepared(1);
    apply(
        &mut state,
        &[0],
        &[c(k, 0.0), c(-s, 0.0), c(s, 0.0), c(k, 0.0)],
    );
    let before = ENGINE.probability_of_one(&state, 0).expect("site 0 exists");
    assert!((before - s * s).abs() < 1e-12, "{before}");
    let grows = [c(1.0, 0.0), c(0.0, 0.0), c(0.0, 0.0), c(1.0 + 4e-10, 0.0)];
    for _ in 0..16 {
        apply(&mut state, &[0], &grows);
    }
    let after = ENGINE.probability_of_one(&state, 0).expect("site 0 exists");
    let ones = s * s * (1.0 + 4e-10f64).powi(32);
    let expected = ones / (k * k + ones);
    assert!((after - expected).abs() < 1e-12, "{after}, not {expected}");
}

/// On a Bell pair ⟨XX⟩ = ⟨ZZ⟩ = 1, ⟨YY⟩ = −1 and ⟨Z₀⟩ = 0; the identity's
/// coefficient adds, and each term's multiplies.
#[test]
fn an_expectation_adds_the_identity_and_weights_each_term() {
    let state = bell(2);
    let (x, y, z) = (Pauli::X, Pauli::Y, Pauli::Z);
    let sum = observable(
        c(0.5, 0.0),
        &[
            (c(1.0, 0.0), &[(0, x), (1, x)]),
            (c(2.0, 0.0), &[(1, z), (0, z)]),
            (c(4.0, 0.0), &[(0, y), (1, y)]),
            (c(8.0, 0.0), &[(0, z)]),
        ],
    );
    let value = expectation(&state, &sum);
    assert!(
        (value - c(0.5 + 1.0 + 2.0 - 4.0, 0.0)).norm() < 1e-12,
        "{value}"
    );
}

/// σ⁺ = (X + iY)/2 on (|0⟩ + i|1⟩)/√2, where ⟨X⟩ = 0 and ⟨Y⟩ = 1: a
/// non-Hermitian observable has a complex expectation.
#[test]
fn a_complex_coefficient_gives_a_complex_expectation() {
    let mut state = prepared(1);
    apply(&mut state, &[0], &hadamard());
    let s = [c(1.0, 0.0), c(0.0, 0.0), c(0.0, 0.0), c(0.0, 1.0)];
    apply(&mut state, &[0], &s);
    let raising = observable(
        c(0.0, 0.0),
        &[
            (c(0.5, 0.0), &[(0, Pauli::X)]),
            (c(0.0, 0.5), &[(0, Pauli::Y)]),
        ],
    );
    let value = expectation(&state, &raising);
    assert!((value - c(0.0, 0.5)).norm() < 1e-12, "{value}");
}

/// On (|000⟩ + i|111⟩)/√2, ⟨YYY⟩ = −1: YYY maps |000⟩ to −i|111⟩, so the
/// expectation is the imaginary part of the amplitudes' product, with the
/// sign three Y factors give.
#[test]
fn each_y_factor_of_a_term_contributes_its_phase() {
    let mut state = prepared(3);
    apply(&mut state, &[0], &hadamard());
    let s = [c(1.0, 0.0), c(0.0, 0.0), c(0.0, 0.0), c(0.0, 1.0)];
    apply(&mut state, &[0], &s);
    apply(&mut state, &[0, 1], &cx());
    apply(&mut state, &[1, 2], &cx());
    let y = Pauli::Y;
    let yyy = observable(c(0.0, 0.0), &[(c(1.0, 0.0), &[(0, y), (1, y), (2, y)])]);
    let value = expectation(&state, &yyy);
    assert!((value - c(-1.0, 0.0)).norm() < 1e-12, "{value}");
}

/// Terms of an observable on one site: Z₀ and X₀, each with the given
/// coefficient.
fn z0(coefficient: f64) -> (Complex64, &'static [(usize, Pauli)]) {
    (c(coefficient, 0.0), &[(0, Pauli::Z)])
}

fn x0(coefficient: f64) -> (Complex64, &'static [(usize, Pauli)]) {
    (c(coefficient, 0.0), &[(0, Pauli::X)])
}

/// A site with amplitudes 1 and ±5·10⁻²¹ (the sign is the layout's): its
/// norm and ⟨Z₀⟩ round to 1, and ⟨X₀⟩ is ±10⁻²⁰, small but not 0.
fn tilted() -> ReferenceState {
    let mut state = prepared(1);
    let (cos, sin) = (1.0, 5e-21);
    apply(
        &mut state,
        &[0],
        &[c(cos, 0.0), c(-sin, 0.0), c(sin, 0.0), c(cos, 0.0)],
    );
    state
}

/// On |0⟩, ⟨Z₀⟩ = 1, so an observable of Z₀ terms is the sum of its
/// coefficients. Coefficients near [`f64::MAX`] that cancel give their
/// finite sum, though added in order a partial sum, MAX + MAX, is past
/// MAX, and a small identity beside them is kept. The rows:
///
/// - MAX, MAX, −MAX, −MAX: 0;
/// - the same and an identity of 10⁻³⁰⁰: 10⁻³⁰⁰;
/// - MAX, MAX, −MAX: MAX exactly, the large sum scaled back;
/// - an identity of i·MAX and terms i·MAX, −i·MAX: i·MAX, the identity
///   and the imaginary parts summed apart too;
/// - an identity of 1 and terms ±1.5·2⁹⁵⁹, large on a 64-bit target: 1,
///   where a plain sum, 1 + 1.5·2⁹⁵⁹ − 1.5·2⁹⁵⁹, loses the 1;
/// - an identity of 2⁹⁵⁰ and a term 2⁹⁷⁰, large on a 64-bit target:
///   2⁹⁷⁰ + 2⁹⁵⁰ exactly, the small sum kept when the two sums are joined;
/// - MAX, MAX: past MAX, so infinite;
/// - an identity of MAX and a term MAX: past MAX, so infinite too.
#[test]
fn an_expectation_with_large_terms_keeps_its_small_ones_and_overflows_only_when_its_value_does() {
    const MAX: f64 = f64::MAX;
    let state = prepared(1);
    let none = c(0.0, 0.0);
    let z0_im = |coefficient: f64| (c(0.0, coefficient), &[(0, Pauli::Z)][..]);
    let mut rows = vec![
        (
            "cancelling to zero",
            none,
            vec![z0(MAX), z0(MAX), z0(-MAX), z0(-MAX)],
            none,
        ),
        (
            "cancelling beside a small identity",
            c(1e-300, 0.0),
            vec![z0(MAX), z0(MAX), z0(-MAX), z0(-MAX)],
            c(1e-300, 0.0),
        ),
        (
            "cancelling to MAX",
            none,
            vec![z0(MAX), z0(MAX), z0(-MAX)],
            c(MAX, 0.0),
        ),
        (
            "imaginary, with the identity",
            c(0.0, MAX),
            vec![z0_im(MAX), z0_im(-MAX)],
            c(0.0, MAX),
        ),
        (
            "past MAX",
            none,
            vec![z0(MAX), z0(MAX)],
            c(f64::INFINITY, 0.0),
        ),
        (
            "past MAX, with the identity",
            c(MAX, 0.0),
            vec![z0(MAX)],
            c(f64::INFINITY, 0.0),
        ),
    ];
    if cfg!(target_pointer_width = "64") {
        let just_large = 1.5 * 2f64.powi(959);
        rows.push((
            "just large, beside a small identity",
            c(1.0, 0.0),
            vec![z0(just_large), z0(-just_large)],
            c(1.0, 0.0),
        ));
        let (small, large) = (2f64.powi(950), 2f64.powi(970));
        rows.push((
            "large beside small, joined",
            c(small, 0.0),
            vec![z0(large)],
            c(large + small, 0.0),
        ));
    }
    for (scenario, identity, terms, expected) in rows {
        let value = expectation(&state, &observable(identity, &terms));
        assert_eq!(value, expected, "{scenario}");
    }
}

/// While no term of an observable is large (above 2⁹⁵⁹ on a 64-bit
/// target), the expectation is the plain left-to-right sum of the
/// identity's coefficient and the terms, bit for bit, its rounding
/// included. The rows:
///
/// - on |0⟩, an identity of 10⁻³⁰⁰ and 2¹⁰⁰·X₀, whose ⟨X₀⟩ is 0:
///   10⁻³⁰⁰, which a sum scaled to its largest coefficient loses;
/// - on |0⟩, 0.1 + 0.2·Z₀ + 0.3·Z₀: (0.1 + 0.2) + 0.3, which is not
///   0.1 + (0.2 + 0.3);
/// - on |0⟩, 1 ± 2⁹⁵⁹·Z₀, at the bound of large but not above it: 0, the
///   1 lost as the plain sum loses it;
/// - on the tilted site, 1 ± 2¹⁰⁰⁰·X₀: each term about 2⁹³³, not large
///   though its coefficient is: 0, the plain sum again;
/// - an identity of −0 and no term: −0, its sign kept.
///
/// "Bit for bit", so the rows compare bits: −0 equals 0 as an `f64`.
#[test]
fn an_expectation_without_a_large_term_is_its_plain_sum() {
    let (zero, tilted) = (prepared(1), tilted());
    let one = c(1.0, 0.0);
    let mut rows = vec![
        (
            "a small identity beside a zero term",
            &zero,
            c(1e-300, 0.0),
            vec![x0(2f64.powi(100))],
            c(1e-300, 0.0),
        ),
        (
            "added left to right",
            &zero,
            c(0.1, 0.0),
            vec![z0(0.2), z0(0.3)],
            c(0.1 + 0.2 + 0.3, 0.0),
        ),
        (
            "a negative zero alone",
            &zero,
            c(-0.0, -0.0),
            vec![],
            c(-0.0, -0.0),
        ),
    ];
    if cfg!(target_pointer_width = "64") {
        let at_large = 2f64.powi(959);
        let large_coefficient = 2f64.powi(1000);
        rows.extend([
            (
                "at the bound of large",
                &zero,
                one,
                vec![z0(at_large), z0(-at_large)],
                c(0.0, 0.0),
            ),
            (
                "a large coefficient of a small term",
                &tilted,
                one,
                vec![x0(large_coefficient), x0(-large_coefficient)],
                c(0.0, 0.0),
            ),
        ]);
    }
    for (scenario, state, identity, terms, expected) in rows {
        let value = expectation(state, &observable(identity, &terms));
        let bits = |z: Complex64| (z.re.to_bits(), z.im.to_bits());
        assert_eq!(bits(value), bits(expected), "{scenario}: {value}");
    }
}

/// The value's amplitudes are kept, divided by the square root of its
/// probability: the state is normalized again.
#[test]
fn a_projection_keeps_the_value_and_divides_by_the_root_of_its_probability() {
    let mut state = bell(2);
    ENGINE
        .project(&mut state, 0, true)
        .expect("One has probability 1/2");
    assert!((state.amplitude(0b11) - c(1.0, 0.0)).norm() < 1e-12);
    assert_eq!(state.amplitude(0b00), c(0.0, 0.0));
}

/// `Ry(0.7)` gives One the probability sin²(0.35), and Zero the rest.
#[test]
fn a_projection_returns_the_probability_of_its_value() {
    let (s, k) = 0.35f64.sin_cos();
    let ry = [c(k, 0.0), c(-s, 0.0), c(s, 0.0), c(k, 0.0)];
    for (one, expected) in [(true, s * s), (false, k * k)] {
        let mut state = prepared(2);
        apply(&mut state, &[1], &ry);
        let p = ENGINE
            .project(&mut state, 1, one)
            .expect("both values have probability above zero");
        assert!((p - expected).abs() < 1e-12, "{one}: {p}, not {expected}");
    }
}

/// A row of the next test's table: its scene, the state, the site, the
/// condition, and the answer, or `None` for a refusal.
type ConditionRow = (
    &'static str,
    ReferenceState,
    usize,
    &'static [(usize, bool)],
    Option<f64>,
);

/// A condition is refused when no nonzero amplitude agrees with it
/// (probability zero), or when the state's norm is NaN or infinite, and
/// answered otherwise, however small its probability, even one that rounds
/// to 0 as an `f64`. A NaN makes the norm NaN wherever it is, so it is
/// refused on a state the condition selects and on one it does not. An
/// infinite amplitude makes the norm infinite, and is refused too. (Finite
/// amplitudes whose squares overflow their sum have a norm far above 1,
/// which no state reaches: `from_amplitudes` refuses to build them.)
///
/// The rows answered:
/// - site 0 One of probability 10⁻¹⁸, where site 1 follows it (a CNOT);
/// - site 0 One with the two amplitudes 2⁻⁵⁴⁰, nonzero, one with site 1
///   One: its probability, 2·2⁻¹⁰⁸⁰, is below the smallest `f64`, and
///   the answer is 1/2. The trait's default refuses it: its projection on
///   site 0 One reads a probability that rounds to 0;
/// - one site with the amplitudes 2⁻⁵⁴⁰ and 2⁻⁵⁴⁰ and no condition: the
///   state's norm, a plain sum, reads 0, and the answer is 1/2;
/// - three sites, each of sites 0 and 1 One with probability 2⁻⁶⁰⁰ and
///   site 2 One with probability 1/2: the condition that sites 0 and 1
///   are One has probability 2⁻¹²⁰⁰, which rounds to 0, though each of
///   its amplitudes, about 2⁻⁶⁰⁰/√2, is a normal `f64`; the answer is 1/2,
///   as the trait's default, projecting on one site at a time, answers;
/// - site 0 One of amplitude 2⁻¹⁰⁷⁴ with site 1 Zero, and one site of
///   amplitudes 2⁻¹⁰⁷⁴ and 0 with no condition: the answer is 0, though
///   the condition's sum, or ⟨ψ|ψ⟩, is scaled by 2⁻¹⁰⁷⁴, whose inverse
///   overflows (0 times it would be NaN).
#[test]
fn a_condition_is_refused_exactly_when_no_amplitude_agrees_with_it_or_the_norm_is_not_finite() {
    for (scene, state, site, given, answer) in condition_rows() {
        let result = ENGINE.conditional_probability_of_one(&state, site, given);
        match answer {
            None => assert_eq!(
                result,
                Err(ReferenceError::Refused(Refusal::ZeroProbabilityOutcome)),
                "{scene}"
            ),
            Some(expected) => {
                let p1 = result.unwrap_or_else(|e| panic!("{scene}: refused, {e:?}"));
                assert!((p1 - expected).abs() < 1e-9, "{scene}: {p1}");
            }
        }
    }
}

/// The rows of the test above, derived in its doc.
fn condition_rows() -> [ConditionRow; 11] {
    let (zero, one, nan) = (c(0.0, 0.0), c(1.0, 0.0), c(f64::NAN, 0.0));
    let infinite = c(f64::INFINITY, 0.0);
    let (s, k) = 1e-9f64.sin_cos();
    let mut tiny = prepared(2);
    apply(
        &mut tiny,
        &[0],
        &[c(k, 0.0), c(-s, 0.0), c(s, 0.0), c(k, 0.0)],
    );
    apply(&mut tiny, &[0, 1], &cx());
    let from = ReferenceState::from_amplitudes;
    let rounds_to_zero = c(2f64.powi(-540), 0.0);
    let joint_rounds_to_zero = rotated(
        3,
        &[
            (0, 2f64.powi(-300)),
            (1, 2f64.powi(-300)),
            (2, FRAC_1_SQRT_2),
        ],
    );
    let smallest = c(SMALLEST_POSITIVE, 0.0);
    // Site 1 Zero selects basis states 0 and 1.
    [
        ("probability zero", bell(3), 0, &[(2, true)], None),
        ("a NaN, no condition", from(&[nan, one]), 0, &[], None),
        (
            "a NaN on a state the condition selects",
            from(&[nan, one, zero, zero]),
            0,
            &[(1, false)],
            None,
        ),
        (
            "a NaN on a state the condition does not select",
            from(&[one, zero, nan, zero]),
            0,
            &[(1, false)],
            None,
        ),
        (
            "an infinite amplitude",
            from(&[one, infinite]),
            0,
            &[],
            None,
        ),
        ("probability 1e-18", tiny, 1, &[(0, true)], Some(1.0)),
        (
            "a probability that rounds to 0",
            from(&[one, rounds_to_zero, zero, rounds_to_zero]),
            1,
            &[(0, true)],
            Some(0.5),
        ),
        (
            "a norm that rounds to 0",
            from(&[rounds_to_zero, rounds_to_zero]),
            0,
            &[],
            Some(0.5),
        ),
        (
            "a joint probability that rounds to 0",
            joint_rounds_to_zero,
            2,
            &[(0, true), (1, true)],
            Some(0.5),
        ),
        (
            "an answer of 0 beside the smallest amplitude",
            from(&[one, smallest, zero, zero]),
            1,
            &[(0, true)],
            Some(0.0),
        ),
        (
            "an answer of 0 beside the smallest amplitude, no condition",
            from(&[smallest, zero]),
            0,
            &[],
            Some(0.0),
        ),
    ]
}

/// Whether two states hold the same amplitudes, bit for bit, NaN included.
fn same_amplitudes(a: &ReferenceState, b: &ReferenceState) -> bool {
    let bits = |z: Complex64| (z.re.to_bits(), z.im.to_bits());
    a.site_count() == b.site_count()
        && (0..1 << a.site_count()).all(|i| bits(a.amplitude(i)) == bits(b.amplitude(i)))
}

/// The probability of the value, over the state's norm, decides a
/// projection: zero (One on |0⟩) or NaN is refused, leaving the state
/// unchanged; anything that does not round to 0 is projected on, such as
/// the 1e-18 that `Ry(2·10⁻⁹)` leaves One. A probability that rounds to 0
/// is zero: One of amplitude 2⁻⁵⁴⁰i, nonzero, has probability 2⁻¹⁰⁸⁰,
/// below the smallest `f64`. So is One of amplitude 0 beside a Zero of
/// the smallest `f64`, 2⁻¹⁰⁷⁴, whose squared norm is kept in the scale
/// 2⁻¹⁰⁷⁴: the ratio of the scales overflows, and 0 times it is NaN.
#[test]
fn a_projection_is_refused_exactly_when_its_probability_is_zero_or_nan() {
    let (s, k) = 1e-9f64.sin_cos();
    let mut tiny = prepared(2);
    apply(
        &mut tiny,
        &[0],
        &[c(k, 0.0), c(-s, 0.0), c(s, 0.0), c(k, 0.0)],
    );
    let nan = ReferenceState::from_amplitudes(&[c(f64::NAN, 0.0), c(1.0, 0.0)]);
    let rounds_to_zero = ReferenceState::from_amplitudes(&[c(1.0, 0.0), c(0.0, 2f64.powi(-540))]);
    let beside_the_smallest =
        ReferenceState::from_amplitudes(&[c(SMALLEST_POSITIVE, 0.0), c(0.0, 0.0)]);
    // (scene, state, site, value, `None` for a refusal, or the probability
    // returned and the basis state the projection leaves of amplitude 1)
    let rows = [
        ("probability zero", prepared(2), 1, true, None),
        ("a NaN", nan, 0, true, None),
        (
            "a probability that rounds to 0",
            rounds_to_zero,
            0,
            true,
            None,
        ),
        (
            "probability zero beside the smallest amplitude",
            beside_the_smallest,
            0,
            true,
            None,
        ),
        ("probability 1e-18", tiny, 0, true, Some((s * s, 0b01))),
    ];
    for (scene, mut state, site, one, projected) in rows {
        let before = state.clone();
        let result = ENGINE.project(&mut state, site, one);
        match projected {
            None => {
                assert_eq!(
                    result,
                    Err(ReferenceError::Refused(Refusal::ZeroProbabilityOutcome)),
                    "{scene}"
                );
                assert!(
                    same_amplitudes(&state, &before),
                    "{scene}: the state changed"
                );
            }
            Some((expected, kept)) => {
                let p = result.unwrap_or_else(|e| panic!("{scene}: refused, {e:?}"));
                assert!((p - expected).abs() < 1e-30, "{scene}: {p}");
                assert!(
                    (state.amplitude(kept) - c(1.0, 0.0)).norm() < 1e-12,
                    "{scene}"
                );
            }
        }
    }
}

/// The state of `sites` sites with each site of `rotations` turned by
/// the real rotation [[cos, −sin], [sin, cos]], cos = √(1 − sin²): that
/// site One with probability sin², independently of the others.
fn rotated(sites: usize, rotations: &[(usize, f64)]) -> ReferenceState {
    let mut state = prepared(sites);
    for &(site, sin) in rotations {
        let cos = (1.0 - sin * sin).sqrt();
        apply(
            &mut state,
            &[site],
            &[c(cos, 0.0), c(-sin, 0.0), c(sin, 0.0), c(cos, 0.0)],
        );
    }
    state
}

/// The smallest positive `f64`, 2⁻¹⁰⁷⁴, a subnormal: the absolute
/// accuracy of a probability that small.
const SMALLEST_POSITIVE: f64 = f64::from_bits(1);

/// 1.2247…·2⁻⁵³⁷, an amplitude whose square, about 1.5·2⁻¹⁰⁷⁴, is below
/// [`f64::MIN_POSITIVE`], where it keeps no bit past the first: it rounds
/// to 2⁻¹⁰⁷⁴, a third too small.
fn amplitude_of_subnormal_square() -> f64 {
    1.224_744_871_391_589 * 2f64.powi(-537)
}

/// A condition of small probability gives the other site's conditional
/// probability to the accuracy of a plain sum of its squares, however far
/// below [`f64::MIN_POSITIVE`] its squares fall (site 0 One is the
/// condition; site 1 is One with the probability answered):
/// - sin²(10⁻¹⁵⁰), about 10⁻³⁰⁰, a normal `f64`;
/// - about 1.5·2⁻¹⁰⁷⁴, below [`f64::MIN_POSITIVE`]: site 0 One has the
///   amplitude s of [`amplitude_of_subnormal_square`] and site 1 One
///   probability 0.36, so the amplitudes of the condition, 0.8·s and
///   0.6·s, square to about 0.96·2⁻¹⁰⁷⁴ and 0.54·2⁻¹⁰⁷⁴, and each rounds
///   to 2⁻¹⁰⁷⁴: their plain ratio would be 1/2, not 0.36;
/// - 0.8·2⁻¹⁰⁷⁴, whose two amplitudes square to 0.4·2⁻¹⁰⁷⁴ each and round
///   to 0: their plain sum would be 0, a condition refused, where the
///   answer is 1/2;
/// - 2⁻⁶⁰⁰, a normal `f64`, with site 1 One of amplitude 2³⁰⁰·s, s of
///   [`amplitude_of_subnormal_square`]: the answer's basis state has the
///   amplitude 2⁻³⁰⁰·2³⁰⁰·s = s, whose square rounds to 2⁻¹⁰⁷⁴, while the
///   condition's sum is 2⁻⁶⁰⁰, far above any threshold. So the answer,
///   (2³⁰⁰·s)², about 2.9·10⁻¹⁴³, needs its own sum scaled: in the
///   condition's scale, it was a third too small.
#[test]
fn a_condition_of_small_probability_is_answered_to_rounding() {
    let small_normal = rotated(2, &[(0, 1e-150), (1, 0.35f64.sin())]);
    let below_min_positive = rotated(2, &[(0, amplitude_of_subnormal_square()), (1, 0.6)]);
    let squares_round_to_zero = rotated(
        2,
        &[(0, 0.8f64.sqrt() * 2f64.powi(-537)), (1, 0.5f64.sqrt())],
    );
    let small_answer = amplitude_of_subnormal_square() * 2f64.powi(300);
    let answer_below_min_positive = rotated(2, &[(0, 2f64.powi(-300)), (1, small_answer)]);
    // (scene, state, the answer)
    let rows = [
        ("about 1e-300", small_normal, 0.35f64.sin().powi(2)),
        ("below MIN_POSITIVE", below_min_positive, 0.36),
        ("squares that round to 0", squares_round_to_zero, 0.5),
        (
            "an answer below MIN_POSITIVE",
            answer_below_min_positive,
            small_answer * small_answer,
        ),
    ];
    for (scene, state, expected) in rows {
        let p1 = ENGINE
            .conditional_probability_of_one(&state, 1, &[(0, true)])
            .unwrap_or_else(|e| panic!("{scene}: refused, {e:?}"));
        assert!(
            (p1 - expected).abs() <= 1e-12 * expected,
            "{scene}: {p1}, not {expected}"
        );
    }
}

/// The largest state, of [`ExactReference::MAX_SITES`] sites: amplitude 1
/// on |0…0⟩, then √1.49·2⁻⁵³⁷ on each odd basis state but the last, and
/// 2⁻⁵¹¹ on the last; with the count of the small amplitudes, 2¹⁹ − 1.
fn many_subnormal_squares_beside_a_normal_one() -> (ReferenceState, f64) {
    let count = 1 << ExactReference::MAX_SITES;
    let mut amplitudes = vec![c(0.0, 0.0); count];
    amplitudes[0] = c(1.0, 0.0);
    let small = 1.49f64.sqrt() * 2f64.powi(-537);
    let mut small_count = 0.0;
    for amplitude in amplitudes.iter_mut().take(count - 1).skip(1).step_by(2) {
        *amplitude = c(small, 0.0);
        small_count += 1.0;
    }
    amplitudes[count - 1] = c(2f64.powi(-511), 0.0);
    (ReferenceState::from_amplitudes(&amplitudes), small_count)
}

/// A row of the next test: its scene, the state, the probability of site
/// 0 One, the amplitudes that projecting on it leaves, by basis state,
/// and the weight read then, if it is to be checked.
type SmallOutcomeRow = (
    &'static str,
    ReferenceState,
    f64,
    Vec<(usize, Complex64)>,
    Option<f64>,
);

/// A projection on an outcome of small probability returns that
/// probability to its absolute accuracy, leaves the kept amplitudes with
/// their relative weights and keeps a weight of 1, for probabilities
/// below [`f64::MIN_POSITIVE`] too (site 0 One is the outcome):
/// - sin²(10⁻¹⁵⁰), about 10⁻³⁰⁰, a normal `f64`, beside site 1 One with
///   probability sin²(0.35): the kept amplitudes become cos(0.35) and
///   sin(0.35);
/// - one site with the amplitude s of [`amplitude_of_subnormal_square`]
///   for One: p is s², and the kept amplitude becomes 1. Squared plainly,
///   p read 2⁻¹⁰⁷⁴ and the amplitude became 1.2247…, leaving ⟨ψ|ψ⟩ at
///   1.5;
/// - two sites, site 0 One with amplitude s = 1.4141·2⁻⁵³⁷ and site 1 One
///   with probability 1/4: the kept amplitudes, √0.75·s and 0.5·s, square
///   to about 1.5·2⁻¹⁰⁷⁴ and 0.5·2⁻¹⁰⁷⁴, which round to 2⁻¹⁰⁷⁴ and 0; they
///   become √0.75 and 0.5 (squared plainly, ⟨ψ|ψ⟩ became 2);
/// - a state of weight 25·2⁻¹⁰⁸⁰, amplitudes 3i·2⁻⁵⁴⁰ and 4i·2⁻⁵⁴⁰,
///   below the weight of any state an engine holds (a truncation that
///   would leave less than [`f64::MIN_POSITIVE`] fails), kept because it
///   pins a scale taken from both parts (the amplitudes are imaginary) and
///   a whole that is scaled too: One has probability 16/25 = 0.64, and its
///   amplitude becomes 4i·2⁻⁵⁴⁰/0.8 = 5i·2⁻⁵⁴⁰. No weight is promised on
///   a state of subnormal norm, so the weight read is not checked;
/// - one site with the amplitude √(1 + 3·2⁻¹⁶)·2⁻⁵³⁰ for One: p is about
///   (1 + 3·2⁻¹⁶)·2⁻¹⁰⁶⁰, a subnormal of 15 bits, which a plain square
///   rounds to (1 + 2⁻¹⁴)·2⁻¹⁰⁶⁰, 1.5·10⁻⁵ too large; the kept amplitude
///   becomes 1. So a sum is scaled well above the last bits of the
///   subnormals (a threshold of 2⁻¹⁰⁶⁰ or less fails it);
/// - twenty sites, the largest state, with One of site 0 (the odd basis
///   states) holding 2¹⁹ − 1 amplitudes s = √1.49·2⁻⁵³⁷ and, last, one
///   amplitude 2⁻⁵¹¹, beside amplitude 1 on |0…0⟩: p is 2⁻¹⁰²²·(1 + e),
///   e = (2¹⁹ − 1)·1.49·2⁻⁵², above [`f64::MIN_POSITIVE`], yet each s²
///   rounds to 2⁻¹⁰⁷⁴, so the plain sum is 2⁻¹⁰²²·(1 + e/1.49), off by
///   about 6·10⁻¹¹. So the threshold of scaling counts every amplitude of
///   the state, not one alone (a threshold of `MIN_POSITIVE` fails it).
///   The kept 2⁻⁵¹¹ becomes 1/√(1 + e). It comes last, so the scaled sum
///   adds the small squares first and rounds below 10⁻¹⁵.
#[test]
fn a_projection_on_an_outcome_of_small_probability_returns_it_and_keeps_the_weight() {
    let (sin, cos) = 0.35f64.sin_cos();
    let one_site = amplitude_of_subnormal_square();
    let two_sites = 1.4141 * 2f64.powi(-537);
    let tiny = 2f64.powi(-540);
    let near_2_pow_minus_1060 = (1.0 + 3.0 * 2f64.powi(-16)).sqrt() * 2f64.powi(-530);
    let (many, many_small) = many_subnormal_squares_beside_a_normal_one();
    let many_excess = many_small * 1.49 * 2f64.powi(-52);
    let rows: [SmallOutcomeRow; 6] = [
        (
            "about 1e-300",
            rotated(2, &[(0, 1e-150), (1, sin)]),
            1e-300,
            vec![(0b01, c(cos, 0.0)), (0b11, c(sin, 0.0))],
            Some(1.0),
        ),
        (
            "below MIN_POSITIVE, one site",
            rotated(1, &[(0, one_site)]),
            one_site * one_site,
            vec![(0b1, c(1.0, 0.0))],
            Some(1.0),
        ),
        (
            "below MIN_POSITIVE, two sites",
            rotated(2, &[(0, two_sites), (1, 0.5)]),
            two_sites * two_sites,
            vec![(0b01, c(0.75f64.sqrt(), 0.0)), (0b11, c(0.5, 0.0))],
            Some(1.0),
        ),
        (
            "a weight below MIN_POSITIVE",
            ReferenceState::from_amplitudes(&[c(0.0, 3.0 * tiny), c(0.0, 4.0 * tiny)]),
            0.64,
            vec![(0b1, c(0.0, 5.0 * tiny))],
            None,
        ),
        (
            "a weight near 2^-1060",
            rotated(1, &[(0, near_2_pow_minus_1060)]),
            near_2_pow_minus_1060 * near_2_pow_minus_1060,
            vec![(0b1, c(1.0, 0.0))],
            Some(1.0),
        ),
        (
            "many subnormal squares beside a normal one",
            many,
            2f64.powi(-1022) * (1.0 + many_excess),
            vec![(
                (1 << ExactReference::MAX_SITES) - 1,
                c(1.0 / (1.0 + many_excess).sqrt(), 0.0),
            )],
            Some(1.0),
        ),
    ];
    for (scene, mut state, expected, kept, weight) in rows {
        let p = ENGINE
            .project(&mut state, 0, true)
            .unwrap_or_else(|e| panic!("{scene}: refused, {e:?}"));
        assert!(
            (p - expected).abs() <= 1e-12 * expected + 2.0 * SMALLEST_POSITIVE,
            "{scene}: the probability returned is {p}, not {expected}"
        );
        for (i, amplitude) in kept {
            let after = state.amplitude(i);
            assert!(
                (after - amplitude).norm() <= 1e-12 * amplitude.norm(),
                "{scene}: basis state {i} is {after}, not {amplitude}"
            );
        }
        if let Some(weight) = weight {
            let kept = ENGINE.retained_weight(&state).expect("a read");
            assert!(
                (kept - weight).abs() <= 1e-12 * weight,
                "{scene}: the weight kept is {kept}, not {weight}"
            );
        }
    }
}

/// A projection keeps the state's weight, as `project`'s doc bounds it: 1
/// on a state that gates and an earlier projection left normalized; and
/// 0.64, a normal weight below 1, on a state such as a truncation leaves,
/// where One has probability 0.4096 / 0.64 = 0.64 in the normalized state.
#[test]
fn a_projection_keeps_the_retained_weight() {
    let mut normalized = bell(3);
    apply(&mut normalized, &[2], &hadamard());
    apply(&mut normalized, &[2, 0], &cx());
    ENGINE
        .project(&mut normalized, 1, true)
        .expect("One has probability above zero");
    let not_normalized = ReferenceState::from_amplitudes(&[c(0.48, 0.0), c(0.64, 0.0)]);
    // (scene, state, site, its P(One), the weight)
    let rows = [
        ("normalized", normalized, 2, 0.5, 1.0),
        ("of weight 0.64", not_normalized, 0, 0.64, 0.64),
    ];
    for (scene, mut state, site, p1, weight) in rows {
        let p = ENGINE
            .project(&mut state, site, true)
            .expect("One has probability above zero");
        assert!((p - p1).abs() < 1e-12, "{scene}: {p}");
        let kept = ENGINE.retained_weight(&state).expect("a read");
        assert!((kept - weight).abs() < 1e-12, "{scene}: {kept}");
    }
}

/// The controlled Hadamard, its first site the control.
fn controlled_hadamard() -> [Complex64; 16] {
    let (o, l, h) = (c(0.0, 0.0), c(1.0, 0.0), c(FRAC_1_SQRT_2, 0.0));
    let m = c(-FRAC_1_SQRT_2, 0.0);
    [l, o, o, o, o, l, o, o, o, o, h, h, o, o, h, m]
}

/// 2⁻¹⁰²³, half a unit in the last place of a sum in [2⁻⁹⁷⁰, 2⁻⁹⁶⁹),
/// itself below [`f64::MIN_POSITIVE`]: a square rounded onto it is a tie
/// when added to such a sum.
const TIE: f64 = f64::from_bits(1 << 51);

/// 10 sites, by gates alone: site 0 turned by [`rotated`] with
/// sin θ = 1.1·2⁻⁴⁸⁵, site 1 with sin φ ≈ 1.53·10⁻⁷, then a controlled
/// Hadamard from site 1 to each of sites 2 to 9. Site 0 One then holds
/// a = sin θ cos φ on basis state 1, a² ≈ 1.21·2⁻⁹⁷⁰, and
/// b = sin θ sin φ / 2⁴ on each of the 2⁸ basis states where site 1 is One
/// too, after it. φ is chosen so b² rounds onto [`TIE`], half a unit of a²,
/// where the exact b² is just above it; the fixture checks both, the
/// second on b·2⁵⁰⁰, whose square is normal. Each plain addition of b² is
/// a tie, broken to even, which leaves the sum where it was, so the plain
/// sum ends 2⁸ halves, 2⁷ units of its last place, below the exact one.
/// It is the public path of a state whose plain sum loses its ties.
fn gates_that_leave_squares_on_ties() -> ReferenceState {
    let sin_theta = 1.1 * 2f64.powi(-485);
    let mut state = rotated(10, &[(0, sin_theta), (1, 1.532_612_673_123_418_4e-7)]);
    for target in 2..10 {
        apply(&mut state, &[1, target], &controlled_hadamard());
    }
    let (a, b) = (state.amplitude(0b01).re, state.amplitude(0b11).re);
    assert!(
        (2f64.powi(-970)..2f64.powi(-969)).contains(&(a * a)),
        "a² is in [2^-970, 2^-969), not {a:e}²"
    );
    let lifted_b = b * 2f64.powi(500);
    assert!(
        b * b == TIE && lifted_b * lifted_b > TIE * 2f64.powi(1000),
        "b² rounds onto the tie from above, not {b:e}²"
    );
    state
}

/// 20 sites, the largest state: 1 on |0…0⟩; on the odd basis states, where
/// site 0 is One, a = 1.1011457023506927·10⁻¹⁴⁶ first (a² ≈ 1.21·2⁻⁹⁷⁰),
/// then b = √2·2⁻⁵¹² (√2 rounded up) on each but the last, and
/// g = √1.5·2⁻⁴⁸⁰ last. b² is 2⁻¹⁰²³·(1 + 2⁻⁵²), less a little: its excess
/// over [`TIE`], nearly 2⁻¹⁰⁷⁵, is under half the smallest `f64`, so it
/// rounds onto the tie. So the 2¹⁹ − 2 plain additions of b² leave the sum
/// where it was, while the exact sum gains (2¹⁹ − 2)·2⁻¹⁰²³, about
/// 2⁻¹⁰⁰⁴. Then g² ≈ 1.5·2⁻⁹⁶⁰ lifts the sum above 2⁻⁹⁶⁰, where that loss
/// is still 2⁸ units of its last place.
fn largest_state_with_squares_on_ties_under_a_larger_square() -> ReferenceState {
    let mut amplitudes = vec![c(0.0, 0.0); 1 << ExactReference::MAX_SITES];
    amplitudes[0] = c(1.0, 0.0);
    amplitudes[1] = c(1.101_145_702_350_692_7e-146, 0.0);
    let last = amplitudes.len() - 1;
    let tie = c(std::f64::consts::SQRT_2 * 2f64.powi(-512), 0.0);
    for amplitude in amplitudes.iter_mut().take(last).skip(3).step_by(2) {
        *amplitude = tie;
    }
    amplitudes[last] = c(1.5f64.sqrt() * 2f64.powi(-480), 0.0);
    ReferenceState::from_amplitudes(&amplitudes)
}

/// 10 sites, the two levels of round-offs a plain sum of squares makes
/// below [`f64::MIN_POSITIVE`]: 1 on |0…0⟩, g = 1.5·2⁻⁴⁷⁴ on basis state
/// 1, and (re, im) on every other odd basis state, where site 0 is One.
/// re² is 2⁻¹⁰⁰⁰ − 2⁻¹⁰²⁹, and im² rounds, as a subnormal, to
/// 2⁻¹⁰²⁹ + 2⁻¹⁰⁵³, a tie of re² + im² onto 2⁻¹⁰⁰⁰, where the exact im² is
/// just above it. 2⁻¹⁰⁰⁰ is in turn half a unit in the last place of
/// g² = 1.125·2⁻⁹⁴⁷, so each addition of it to the running sum of site 0
/// One is a tie too. The fixture checks the first level.
fn squares_on_ties_at_two_levels() -> ReferenceState {
    let re = 2f64.powi(-500) * (1.0 - 2f64.powi(-30));
    // 2⁻¹⁰²⁹ + 2⁻¹⁰⁵³, subnormal: `powi` would take 1 / 2¹⁰²⁹ = 0.
    let im_square = f64::from_bits(1 << 45 | 1 << 21);
    let lift = 2f64.powi(500);
    let mut im = im_square.sqrt();
    while !((im * im).to_bits() == im_square.to_bits()
        && (im * lift) * (im * lift) > im_square * lift * lift)
    {
        im = im.next_up();
    }
    assert_eq!(
        re * re + im * im,
        2f64.powi(-1000),
        "re² + im² ties to even"
    );
    let mut amplitudes = vec![c(re, im); 1 << 10];
    for even in amplitudes.iter_mut().step_by(2) {
        *even = c(0.0, 0.0);
    }
    amplitudes[0] = c(1.0, 0.0);
    amplitudes[1] = c(1.5 * 2f64.powi(-474), 0.0);
    ReferenceState::from_amplitudes(&amplitudes)
}

/// 12 sites, by gates alone, where given site 11 One, the condition's sum
/// of squares is plain and site 0 One's within it scaled: [`rotated`]
/// turns site 11 with sin² = 1.5·2⁻¹⁰⁰¹, `Ry(0.4 + 0.13·k)` each site k
/// from 1 to 10, and a Hadamard site 0. The condition's plain sum is about
/// 1.5·2⁻¹⁰⁰¹, at least 2⁻¹⁰⁰¹, the plain sum below which the reference
/// scales a sum, and the half of it where site 0 is One about
/// 0.75·2⁻¹⁰⁰¹, below: margins far wider than any rounding. Every square
/// is normal. The fixture checks both plain sums.
fn gates_whose_condition_is_plain_and_outcome_scaled() -> ReferenceState {
    let mut state = rotated(12, &[(11, 3f64.sqrt() * 2f64.powi(-501))]);
    for site in 1..=10u32 {
        apply(
            &mut state,
            &[site as usize],
            &ry(0.4 + 0.13 * f64::from(site)),
        );
    }
    apply(&mut state, &[0], &hadamard());
    let plain_sum = |bits: usize| {
        (0..state.re.len())
            .filter(|i| i & bits == bits)
            .map(|i| state.amplitude(i).norm_sqr())
            .sum::<f64>()
    };
    let threshold = 2f64.powi(-1001);
    assert!(plain_sum(1 << 11) >= threshold, "the condition is plain");
    assert!(plain_sum(1 << 11 | 1) < threshold, "site 0 One is scaled");
    state
}

/// The rotation `Ry(angle)`, [[cos, −sin], [sin, cos]] of `angle / 2`.
fn ry(angle: f64) -> [Complex64; 4] {
    let (sin, cos) = (angle / 2.0).sin_cos();
    [c(cos, 0.0), c(-sin, 0.0), c(sin, 0.0), c(cos, 0.0)]
}

/// 16 sites, by 16 gates, where the plain sum of the squares where site
/// 0 is One rounds up by nearly half a unit in the last place at each of
/// its last 2¹⁴ additions, the worst case of a plain sum: it ends more
/// than 4·10³ units above the exact sum, within the accuracy of a plain
/// sum of 2¹⁵ squares, yet far from exact. [`rotated`] turns site 0 One with
/// probability 0.375 and site 15 One with a tiny one, and a Hadamard on
/// each of sites 1 to 14 spreads each basis state over 2¹⁴. In the sum's
/// order, the squares where site 15 is Zero come first and bring it to
/// about 0.375, whose units are 2⁻⁵⁴; then each square where site 15 is
/// One is 1.01 half-units, and each addition rounds it up to a whole
/// unit. The fixture checks the drift. It simplifies a case found by
/// `prepare(20)` and 141 gates: a faithful port ran 57 s in debug and
/// drifted only 983 units, while one binade of rounding up shows the same
/// mechanism in a fraction of that time, with a larger drift.
fn gates_whose_plain_sum_rounds_up_at_every_step() -> ReferenceState {
    let (sites, spread) = (16, f64::from(1u32 << 14));
    let one = 0.375f64;
    let step = 1.01 * 2f64.powi(-55);
    let mut state = rotated(
        sites,
        &[(0, one.sqrt()), (15, (step * spread / one).sqrt())],
    );
    for site in 1..=14 {
        apply(&mut state, &[site], &hadamard());
    }
    let ones = (0..state.re.len()).filter(|i| i & 1 == 1);
    let plain: f64 = ones.clone().map(|i| state.amplitude(i).norm_sqr()).sum();
    let (hi, lo) = double_double_squared_norm(ones.map(|i| state.amplitude(i)));
    let drift = units_apart(plain, hi + lo);
    assert!(
        plain > hi + lo && drift > 4000,
        "the plain sum drifts up by {drift} units"
    );
    state
}

/// `state` with every amplitude times `factor`.
fn times(state: &ReferenceState, factor: f64) -> ReferenceState {
    let amplitudes: Vec<_> = (0..state.re.len())
        .map(|i| state.amplitude(i) * factor)
        .collect();
    ReferenceState::from_amplitudes(&amplitudes)
}

/// The reads of a state that the accuracy tests compare: P(One) of a
/// site, its probability given other sites' values, the projection of a
/// site on One, with the probability it returns and the state it keeps,
/// and ⟨X₀⟩ and ⟨Z₀⟩.
struct Reads {
    probability_of_one: f64,
    conditional: f64,
    projection: f64,
    kept: ReferenceState,
    x0: Complex64,
    z0: Complex64,
}

impl Reads {
    /// The reads that are numbers, each named for a failure's message.
    fn answers(&self) -> [(&'static str, f64); 7] {
        [
            ("P(One)", self.probability_of_one),
            ("the conditional", self.conditional),
            ("the projection's probability", self.projection),
            ("⟨X₀⟩", self.x0.re),
            ("⟨X₀⟩'s imaginary part", self.x0.im),
            ("⟨Z₀⟩", self.z0.re),
            ("⟨Z₀⟩'s imaginary part", self.z0.im),
        ]
    }
}

/// The [`Reads`] of `state`: P(One) and the conditional of `site` given
/// `given`, the projection of a fork of `state` on `projected` One, and
/// ⟨X₀⟩ and ⟨Z₀⟩.
fn reads_of(
    scene: &str,
    state: &ReferenceState,
    site: usize,
    given: &[(usize, bool)],
    projected: usize,
) -> Reads {
    let mut kept = ENGINE.fork(state).expect("a small state fits in memory");
    Reads {
        probability_of_one: ENGINE
            .probability_of_one(state, site)
            .unwrap_or_else(|e| panic!("{scene}: P(One) refused, {e:?}")),
        conditional: ENGINE
            .conditional_probability_of_one(state, site, given)
            .unwrap_or_else(|e| panic!("{scene}: the conditional refused, {e:?}")),
        projection: ENGINE
            .project(&mut kept, projected, true)
            .unwrap_or_else(|e| panic!("{scene}: the projection refused, {e:?}")),
        kept,
        x0: expectation(state, &observable(c(0.0, 0.0), &[x0(1.0)])),
        z0: expectation(state, &observable(c(0.0, 0.0), &[z0(1.0)])),
    }
}

/// How many `f64`s apart two answers of the same sign are.
fn units_apart(a: f64, b: f64) -> u64 {
    a.to_bits().abs_diff(b.to_bits())
}

/// Where every sum of squares is scaled, the reference sums the squares
/// of the amplitudes divided by a power of two, exactly, so its answers
/// are, bit for bit, those of the state times a power of two whose sums
/// are plain: P(One), the conditional, a projection's probability, and
/// the amplitudes it keeps, divided back by that power, except that a
/// kept amplitude below [`f64::MIN_POSITIVE`] is rounded to the subnormal
/// grid, within its smallest unit; and ⟨X₀⟩ and ⟨Z₀⟩, whose ⟨ψ|P|ψ⟩ is
/// read from the amplitudes divided by the same power of two as ⟨ψ|ψ⟩.
/// That holds while no square, nor for the expectation any product of two
/// amplitudes, is subnormal in the lifted state or in the state divided
/// by its scale, true of these rows; a product more than about 2⁵¹¹ below
/// the largest part loses bits, as on a state of norm 1.
/// Each row is a state whose every sum is below 2⁻¹⁰⁰¹, the plain sum
/// below which the reference scales a sum, compared with that state
/// lifted back, exactly: random circuits' states of 6 sites times 2⁻⁶⁰⁰,
/// of 10 sites times 2⁻¹⁰²⁰, where all but at most 16 of the 2¹⁰
/// amplitudes, those below ¼, become subnormal, and of 10 sites times
/// 2⁻⁵²⁰ and 2⁻⁵⁴⁰, whose plain squares are subnormal or round to 0, so
/// that a plain expectation's ⟨ψ|ψ⟩ and ⟨ψ|P|ψ⟩ lose bits; and
/// `[2⁻⁵⁴⁰, 2⁻⁵⁴⁰]`, whose plain squares round to 0, so that a plain
/// P(One) or ⟨Z₀⟩ would read 0/0, lifted by 2⁵³⁹ to [½, ½]; and
/// `[√1.4·2⁻⁵³⁷, √0.4·2⁻⁵³⁷]`, lifted by 2⁵³⁶, whose ⟨X₀⟩ is
/// 2√0.56/1.8 ≈ 0.8315, where plain sums read 2.0. A lifted state's
/// ⟨ψ|ψ⟩ is at most about 1, so no plain sum of the lifted state
/// overflows. Divided by its largest part itself, a scaled square is
/// rounded again, and the answers drift apart.
#[test]
fn answers_from_scaled_sums_are_those_of_the_state_times_a_power_of_two() {
    struct Row {
        scene: &'static str,
        /// The state whose every sum is scaled.
        small: ReferenceState,
        /// The power of two it was lowered by.
        lowered: i32,
        /// The site of P(One) and of the conditional, and its `given`.
        site: usize,
        given: &'static [(usize, bool)],
        /// The site projected on One.
        projected: usize,
    }
    let mut stream = Stream(SplitMix64::new(0x005C_A1ED));
    let mut random_state = |sites: usize, lowered: i32| {
        let circuit = random_circuit(&mut stream, sites, 4 * sites, 2 * sites);
        times(&reference_of(sites, &circuit), 2f64.powi(lowered))
    };
    let rows = [
        Row {
            scene: "6 sites times 2⁻⁶⁰⁰",
            small: random_state(6, -600),
            lowered: -600,
            site: 3,
            given: &[(0, true), (5, false)],
            projected: 2,
        },
        Row {
            scene: "10 sites times 2⁻¹⁰²⁰",
            small: random_state(10, -1020),
            lowered: -1020,
            site: 7,
            given: &[(1, false), (4, true)],
            projected: 9,
        },
        Row {
            scene: "10 sites times 2⁻⁵²⁰",
            small: random_state(10, -520),
            lowered: -520,
            site: 0,
            given: &[(3, true)],
            projected: 6,
        },
        Row {
            scene: "10 sites times 2⁻⁵⁴⁰",
            small: random_state(10, -540),
            lowered: -540,
            site: 2,
            given: &[(0, false), (9, true)],
            projected: 0,
        },
        Row {
            scene: "[2⁻⁵⁴⁰, 2⁻⁵⁴⁰]",
            small: ReferenceState::from_amplitudes(&[c(2f64.powi(-540), 0.0); 2]),
            lowered: -539,
            site: 0,
            given: &[],
            projected: 0,
        },
        Row {
            scene: "[√1.4·2⁻⁵³⁷, √0.4·2⁻⁵³⁷]",
            small: ReferenceState::from_amplitudes(&[
                c(1.4f64.sqrt() * 2f64.powi(-537), 0.0),
                c(0.4f64.sqrt() * 2f64.powi(-537), 0.0),
            ]),
            lowered: -536,
            site: 0,
            given: &[],
            projected: 0,
        },
    ];
    for Row {
        scene,
        small,
        lowered,
        site,
        given,
        projected,
    } in rows
    {
        assert!(
            small.norm() < 2f64.powi(-1001),
            "{scene}: every sum is scaled"
        );
        let lifted = times(&small, 2f64.powi(-lowered));
        let reads = reads_of(scene, &small, site, given, projected);
        let lifted_reads = reads_of(scene, &lifted, site, given, projected);
        for ((what, answer), (_, lifted_answer)) in
            reads.answers().into_iter().zip(lifted_reads.answers())
        {
            assert_eq!(
                answer.to_bits(),
                lifted_answer.to_bits(),
                "{scene}: {what}, {answer:e} against {lifted_answer:e}, {} units apart",
                units_apart(answer, lifted_answer)
            );
        }
        assert_kept_is_lifted_kept_lowered(scene, &reads.kept, &lifted_reads.kept, lowered);
    }
}

/// Asserts that `kept` is `lifted_kept` times 2^`lowered`, bit for bit,
/// except that a part below [`f64::MIN_POSITIVE`] may be rounded to the
/// subnormal grid, within its smallest unit.
fn assert_kept_is_lifted_kept_lowered(
    scene: &str,
    kept: &ReferenceState,
    lifted_kept: &ReferenceState,
    lowered: i32,
) {
    let lowered_back = 2f64.powi(lowered);
    for i in 0..kept.re.len() {
        let (amplitude, lifted_amplitude) = (kept.amplitude(i), lifted_kept.amplitude(i));
        for (part, lifted_part) in [
            (amplitude.re, lifted_amplitude.re),
            (amplitude.im, lifted_amplitude.im),
        ] {
            let lowered_part = lifted_part * lowered_back;
            let same = if part.abs() >= f64::MIN_POSITIVE {
                part.to_bits() == lowered_part.to_bits()
            } else {
                (part - lowered_part).abs() <= SMALLEST_POSITIVE
            };
            assert!(
                same,
                "{scene}: kept amplitude {i}, {amplitude} against {lifted_amplitude} lowered"
            );
        }
    }
}

/// Σ |a|² over `amplitudes`, as an unevaluated sum `hi + lo` of about
/// twice an `f64`'s precision: each square split exactly into its rounded
/// value and its error by a fused multiply-add, and each addition's error
/// kept by Knuth's two-sum. Exact to a relative 2⁻¹⁰⁰ or so for the sums
/// the tests take, whose squares are all normal.
fn double_double_squared_norm(amplitudes: impl Iterator<Item = Complex64>) -> (f64, f64) {
    let (mut hi, mut lo) = (0.0f64, 0.0f64);
    for a in amplitudes {
        for x in [a.re, a.im] {
            let square = x * x;
            let error = x.mul_add(x, -square);
            let sum = hi + square;
            let back = sum - hi;
            lo += (hi - (sum - back)) + (square - back) + error;
            hi = sum;
        }
    }
    (hi, lo)
}

/// `part / whole` of two [`double_double_squared_norm`]s: their exact
/// ratio to about three roundings.
fn double_double_ratio(part: (f64, f64), whole: (f64, f64)) -> f64 {
    (part.0 + part.1) / (whole.0 + whole.1)
}

/// Each sum of squares the reference takes, plain or scaled, has the
/// accuracy of a plain sum: for n amplitudes, n − 1 additions, each
/// rounded by at most u = 2⁻⁵³ relative, after squares rounded by u and
/// re² + im² by u more, so within (n + 1)·u (Higham, "Accuracy and
/// Stability of Numerical Algorithms", §4.2, to first order), plus one
/// rounding where squares fall below [`f64::MIN_POSITIVE`]: (n + 2)·u. A
/// ratio of a part, at most n/2 amplitudes, over its whole is then within
/// (n/2 + 2)·u + (n + 2)·u + u, below (2n + 8)·u, and so is the weight a
/// projection keeps, whose root adds a rounding and each kept amplitude
/// two. The reference values are ratios of [`double_double_squared_norm`]s
/// on the state times 2⁵⁰⁰, whose squares are all normal, within 3u. So
/// each answer is within (2n + 8)·u of the exact one, relative. The rows,
/// each of probability at least `MIN_POSITIVE`, read by P(One), the
/// conditional and the projection:
/// - `[2⁻⁵⁰¹, 2⁻⁵⁰¹]`: site 0 One, given nothing, is scaled under its
///   plain whole of 2⁻¹⁰⁰¹;
/// - `[√1.5·2⁻⁵³⁷, √1.4·2⁻⁵³⁷]`: site 0 One, given nothing, whose plain
///   squares both round to 2⁻¹⁰⁷⁴, so plain sums would read ½;
/// - [`gates_whose_condition_is_plain_and_outcome_scaled`]: site 0 One
///   given site 11 One, scaled under a plain condition, and a projection
///   of site 11, about 1.5·2⁻¹⁰⁰¹;
/// - [`gates_that_leave_squares_on_ties`],
///   [`largest_state_with_squares_on_ties_under_a_larger_square`] and
///   [`squares_on_ties_at_two_levels`]: site 0, given nothing and
///   projected on One, whose plain sums round squares below
///   `MIN_POSITIVE` onto ties;
/// - [`gates_whose_plain_sum_rounds_up_at_every_step`]: site 0, given
///   nothing and projected on One, whose plain sum ends thousands of units
///   from the exact one, as the bound allows.
#[test]
fn conditionals_and_projections_are_accurate_to_the_rounding_of_their_sums() {
    struct Row {
        scene: &'static str,
        state: ReferenceState,
        /// The conditional's site and `given`.
        site: usize,
        given: &'static [(usize, bool)],
        /// The site projected on One.
        projected: usize,
    }
    // Site 0 alone, given nothing and projected on One.
    let site_0 = |scene, state| Row {
        scene,
        state,
        site: 0,
        given: &[],
        projected: 0,
    };
    let half = 2f64.powi(-501);
    let rows = [
        site_0(
            "[2⁻⁵⁰¹, 2⁻⁵⁰¹]",
            ReferenceState::from_amplitudes(&[c(half, 0.0), c(half, 0.0)]),
        ),
        site_0(
            "[√1.5·2⁻⁵³⁷, √1.4·2⁻⁵³⁷]",
            ReferenceState::from_amplitudes(&[
                c(1.5f64.sqrt() * 2f64.powi(-537), 0.0),
                c(1.4f64.sqrt() * 2f64.powi(-537), 0.0),
            ]),
        ),
        Row {
            scene: "gates with a plain condition and a scaled outcome",
            state: gates_whose_condition_is_plain_and_outcome_scaled(),
            site: 0,
            given: &[(11, true)],
            projected: 11,
        },
        site_0(
            "2⁸ squares on ties, by gates",
            gates_that_leave_squares_on_ties(),
        ),
        site_0(
            "2¹⁹ − 2 squares on ties under a larger square",
            largest_state_with_squares_on_ties_under_a_larger_square(),
        ),
        site_0(
            "squares on ties at two levels",
            squares_on_ties_at_two_levels(),
        ),
        site_0(
            "a plain sum that rounds up at every step, by gates",
            gates_whose_plain_sum_rounds_up_at_every_step(),
        ),
    ];
    let lift = 2f64.powi(500);
    for Row {
        scene,
        state,
        site,
        given,
        projected,
    } in rows
    {
        let n = f64::from(u32::try_from(state.re.len()).expect("at most 2²⁰ amplitudes"));
        let tolerance = (2.0 * n + 8.0) * f64::EPSILON / 2.0;
        let lifted_sum = |state: &ReferenceState, bits: usize, values: usize| {
            double_double_squared_norm(
                (0..state.re.len())
                    .filter(|i| i & bits == values)
                    .map(|i| state.amplitude(i) * lift),
            )
        };
        let within = |what: &str, answer: f64, exact: f64| {
            assert!(
                (answer - exact).abs() <= tolerance * exact,
                "{scene}: {what}, {answer:e} against {exact:e}, {} units apart",
                units_apart(answer, exact)
            );
        };
        let (bits, values) = given.iter().fold((0, 0), |(bits, values), &(s, one)| {
            (bits | 1 << s, values | usize::from(one) << s)
        });
        let exact_conditional = double_double_ratio(
            lifted_sum(&state, bits | 1 << site, values | 1 << site),
            lifted_sum(&state, bits, values),
        );
        let whole = lifted_sum(&state, 0, 0);
        let exact_one = double_double_ratio(lifted_sum(&state, 1 << site, 1 << site), whole);
        let exact_p =
            double_double_ratio(lifted_sum(&state, 1 << projected, 1 << projected), whole);
        let reads = reads_of(scene, &state, site, given, projected);
        within("P(One)", reads.probability_of_one, exact_one);
        within("the conditional", reads.conditional, exact_conditional);
        within("the projection's probability", reads.projection, exact_p);
        let weight_kept = double_double_ratio(lifted_sum(&reads.kept, 0, 0), whole);
        within("the weight the projection keeps", weight_kept, 1.0);
    }
}

/// Site 0 in `Ry(0.7)|0⟩`, site 1 in One, then `diag(1, 1 + 4e-10)`
/// sixteen times on site 1: each deviates from unitary by
/// (1 + 4e-10)² − 1 ≈ 8e-10, within the tolerance of 1e-9, so `apply`
/// accepts it, yet together they scale ⟨ψ|ψ⟩ by (1 + 4e-10)³² ≈
/// 1 + 1.3e-8, while the normalized state stays the same.
fn state_whose_norm_drifted() -> ReferenceState {
    let (s, k) = 0.35f64.sin_cos();
    let mut state = prepared(2);
    apply(
        &mut state,
        &[0],
        &[c(k, 0.0), c(-s, 0.0), c(s, 0.0), c(k, 0.0)],
    );
    apply(&mut state, &[1], &Pauli::X.matrix());
    let grows = [c(1.0, 0.0), c(0.0, 0.0), c(0.0, 0.0), c(1.0 + 4e-10, 0.0)];
    for _ in 0..16 {
        apply(&mut state, &[1], &grows);
    }
    let weight = ENGINE.retained_weight(&state).expect("a read");
    assert!(weight > 1.0 + 1e-8, "the gates raise the norm: {weight}");
    state
}

/// The reads are of the normalized state though ⟨ψ|ψ⟩ is about
/// 1 + 1.3e-8: P(One) of the site the gates grew is still 1, and that of
/// its partner still sin²(0.35); ⟨2 + Z₀ + Z₁⟩ is 2 + cos(0.7) − 1, with
/// ⟨Z₀⟩ = 1 − 2 sin²(0.35) = cos(0.7) and ⟨Z₁⟩ = −1, its Pauli terms of
/// the normalized state and the identity's coefficient added undivided.
#[test]
fn the_reads_are_of_the_normalized_state_when_gates_drift_the_norm() {
    let state = state_whose_norm_drifted();
    let probability_of_one = |site| {
        let p = ENGINE
            .probability_of_one(&state, site)
            .expect("the site is in range");
        c(p, 0.0)
    };
    let one = c(1.0, 0.0);
    let sum = observable(
        c(2.0, 0.0),
        &[(one, &[(0, Pauli::Z)]), (one, &[(1, Pauli::Z)])],
    );
    let rows = [
        (
            "probability_of_one, site 0",
            probability_of_one(0),
            c(0.35f64.sin().powi(2), 0.0),
        ),
        ("probability_of_one, site 1", probability_of_one(1), one),
        (
            "expectation",
            expectation(&state, &sum),
            c(2.0 + 0.7f64.cos() - 1.0, 0.0),
        ),
    ];
    for (read, actual, expected) in rows {
        assert!(
            (actual - expected).norm() < 1e-12,
            "{read}: {actual}, not {expected}"
        );
    }
}

#[test]
fn a_fork_is_independent_of_its_original() {
    let state = bell(2);
    let before = state.clone();
    let mut fork = ENGINE.fork(&state).expect("the reference forks");
    assert_eq!(fork, state);
    apply(&mut fork, &[1], &Pauli::X.matrix());
    assert_eq!(state, before);
}

/// A Bell pair's first qubit, of probability one half, reads One in
/// about half of 1000 shots.
#[test]
fn samples_follow_the_probabilities() {
    let values = ENGINE
        .sample(&bell(2), &[0], 1000, 7)
        .expect("a site in range");
    let ones = values.iter().filter(|&&one| one).count();
    assert!((400..=600).contains(&ones), "{ones} of 1000");
}

/// `sample` asks that every bit of a seed select the values: seeds that
/// differ in their lowest bit, or in their highest, give other values. An
/// engine that keeps only some bits of the seed (its low 32, or all but
/// the lowest) fails one of the pairs.
#[test]
fn seeds_that_differ_in_one_bit_give_other_samples() {
    let state = bell(2);
    for (seed, other) in [(0, 1), (0, 1 << 63)] {
        assert_ne!(
            ENGINE.sample(&state, &[0], 64, seed),
            ENGINE.sample(&state, &[0], 64, other),
            "seeds {seed} and {other}"
        );
    }
}

/// A sample whose values no memory holds breaks no rule of the contract,
/// so the reference reports the sampler's `TooManyValues` as its own
/// failure, which a caller does not take for a refusal.
#[test]
fn a_sample_too_large_to_hold_is_a_failure_not_a_refusal() {
    let error = ENGINE
        .sample(&bell(2), &[0, 1], usize::MAX, 7)
        .expect_err("no memory holds the values");
    assert!(
        matches!(error, ReferenceError::TooManyValues(_)),
        "{error:?}"
    );
    assert_eq!(error.refusal(), None);
}

/// The reference checks a sample's sites before it draws, so zero shots,
/// no fault themselves, do not excuse a site out of range.
#[test]
fn zero_shots_do_not_excuse_a_site_out_of_range() {
    assert_eq!(
        ENGINE.sample(&bell(2), &[0, 2], 0, 1),
        Err(ReferenceError::Refused(Refusal::SiteOutOfRange {
            site: 2,
            sites: 2
        }))
    );
}

/// Basis states past the last one, to the largest index, have amplitude
/// zero rather than a panic or a NaN.
#[test]
fn an_amplitude_past_the_last_basis_state_is_zero() {
    let state = bell(2);
    for index in [4, 5, usize::MAX] {
        assert_eq!(state.amplitude(index), c(0.0, 0.0), "index {index}");
    }
}

/// The bond at each cut is the Schmidt rank there, as a singular value
/// decomposition gives it too: on a five-site GHZ state, 2 at every cut;
/// and on √0.5|0000⟩ + i√0.3|0101⟩ + e^{0.7i}√0.2|1010⟩ (basis index `i`,
/// site `k` as bit `k`), set by its amplitudes: at the middle cut its
/// three basis states have three different halves on each side, so rank
/// 3; at the other cuts the lone site on one side takes only two values,
/// so rank 2; [2, 3, 2], a rank of three that random gates almost never
/// give.
#[test]
fn the_exact_chain_has_the_schmidt_rank_at_each_cut() {
    let mut ghz = prepared(5);
    apply(&mut ghz, &[0], &hadamard());
    for s in 0..4 {
        apply(&mut ghz, &[s, s + 1], &cx());
    }
    let mut amplitudes = vec![c(0.0, 0.0); 16];
    amplitudes[0b0000] = c(0.5f64.sqrt(), 0.0);
    amplitudes[0b0101] = c(0.0, 0.3f64.sqrt());
    amplitudes[0b1010] = Complex64::from_polar(0.2f64.sqrt(), 0.7);
    let rank_three = ReferenceState::from_amplitudes(&amplitudes);
    let rows: [(&str, ReferenceState, &[usize]); 2] = [
        ("GHZ", ghz, &[2, 2, 2, 2]),
        ("a rank of three", rank_three, &[2, 3, 2]),
    ];
    for (scene, state, ranks) in rows {
        let shape = ENGINE
            .shape(&state)
            .expect("the reference reports its chain");
        let cuts = 0..state.site_count() - 1;
        let bonds: Vec<Option<usize>> = cuts.clone().map(|cut| shape.bond_dimension(cut)).collect();
        let expected: Vec<Option<usize>> = ranks.iter().copied().map(Some).collect();
        assert_eq!(bonds, expected, "{scene}");
        let by_svd: Vec<Option<usize>> = cuts.map(|cut| Some(rank_by_svd(&state, cut))).collect();
        assert_eq!(bonds, by_svd, "{scene}: by a singular value decomposition");
    }
}

/// Two Bell pairs across the middle cut of four sites: rank 4 there,
/// reported though the capacity's bond is 2, since the reference never
/// truncates.
#[test]
fn the_reference_reports_a_chain_that_outgrows_its_capacity() {
    let capacity = MpsShape::qubit_chain(4, 2).expect("four sites form a chain");
    let mut pairs = ENGINE.prepare(&capacity).expect("four sites are held");
    for (a, b) in [(0, 2), (1, 3)] {
        apply(&mut pairs, &[a], &hadamard());
        apply(&mut pairs, &[a, b], &cx());
    }
    let shape = ENGINE
        .shape(&pairs)
        .expect("the reference reports its chain");
    assert_eq!(shape.bond_dimension(1), Some(4));
    assert!(!shape.fits_within(&capacity));
}

/// A two-site state whose smaller singular value is about `second`: the
/// product state of site 0 in 0.6|0⟩ + 0.8|1⟩ and site 1 in
/// 0.8|0⟩ + 0.6|1⟩, with `delta` added to the amplitude of |11⟩. As a
/// matrix (site 0's value the row, site 1's the column) it is
/// [[0.48, 0.36], [0.64, 0.48 + delta]]. The product of its singular
/// values is its determinant, 0.48 `delta`, and the larger is
/// 1 + O(`delta`), so the smaller is 0.48 `delta` to a relative 1e-9 for
/// the `delta` used here: `delta` = `second` / 0.48. Its amplitudes are
/// then divided by the root of their squared norm, 1 + O(`delta`), as a
/// state's must be (at most about 1), which moves the singular values by
/// a relative O(`delta`) only.
fn state_with_second_singular_value(second: f64) -> ReferenceState {
    let delta = second / 0.48;
    let (a, b) = ([0.6, 0.8], [0.8, 0.6]);
    let amplitudes: Vec<Complex64> = (0..4)
        .map(|i: usize| c(a[i & 1] * b[i >> 1] + if i == 3 { delta } else { 0.0 }, 0.0))
        .collect();
    let root: f64 = amplitudes
        .iter()
        .map(Complex64::norm_sqr)
        .sum::<f64>()
        .sqrt();
    let normalized: Vec<Complex64> = amplitudes.iter().map(|a| a / root).collect();
    ReferenceState::from_amplitudes(&normalized)
}

/// The four-site state (a cᵀ + b dᵀ)/√2 at its middle cut, with
/// a = (.36, .48, .48, .64), b = (−.8, 0, .6, 0), c = (.6, .8, 0, 0) and
/// d = (−.8t, .6t, √(1 − t²), 0), t = 1e-8: a and b are orthonormal, and
/// so are c and d, so its two singular values are both 1/√2 and its rank
/// is 2. Sites 0 and 1 index a's and b's entries, sites 2 and 3 c's and
/// d's. Elimination with partial pivoting, which the reference first used,
/// leaves pivots of about 0.27, 9.4e-9, 2.9e-9 and 0 on it, so it counted
/// a rank of 3: a pivot is not a singular value.
fn ill_conditioned_rank_two() -> ReferenceState {
    let t = 1e-8_f64;
    let (a, b) = ([0.36, 0.48, 0.48, 0.64], [-0.8, 0.0, 0.6, 0.0]);
    let (c_, d) = (
        [0.6, 0.8, 0.0, 0.0],
        [-0.8 * t, 0.6 * t, (1.0 - t * t).sqrt(), 0.0],
    );
    let amplitudes: Vec<Complex64> = (0..16)
        .map(|i: usize| {
            let (row, col) = (i & 3, i >> 2);
            c((a[row] * c_[col] + b[row] * d[col]) * FRAC_1_SQRT_2, 0.0)
        })
        .collect();
    ReferenceState::from_amplitudes(&amplitudes)
}

/// The rank at a cut counts the singular values above the threshold of
/// 1e-10. The rows:
///
/// - a controlled rotation by 1e-6 entangles its sites slightly; its
///   smaller Schmidt value, sin(0.5e-6)/2 ≈ 2.5e-7, is far above rounding,
///   so it counts;
/// - a singular value of rounding's size (about 1e-12, as gates that
///   entangle then disentangle leave) and one of 0.9e-10, just below the
///   threshold, count as zero; one of 1.1e-10, just above, counts;
/// - an ill-conditioned state of rank 2, whose elimination pivots are
///   not its singular values, has rank 2.
#[test]
fn the_rank_counts_the_singular_values_above_its_threshold() {
    let (cos, sin) = ((0.5e-6_f64).cos(), (0.5e-6_f64).sin());
    let (o, l) = (c(0.0, 0.0), c(1.0, 0.0));
    let controlled_ry = [
        l,
        o,
        o,
        o, //
        o,
        l,
        o,
        o, //
        o,
        o,
        c(cos, 0.0),
        c(-sin, 0.0), //
        o,
        o,
        c(sin, 0.0),
        c(cos, 0.0),
    ];
    let mut slightly_entangled = prepared(2);
    apply(&mut slightly_entangled, &[0], &hadamard());
    apply(&mut slightly_entangled, &[0, 1], &controlled_ry);
    let rows = [
        ("a slight entanglement", slightly_entangled, 0, 2),
        (
            "a singular value of about 1e-12",
            state_with_second_singular_value(1e-12),
            0,
            1,
        ),
        (
            "a singular value of 0.9e-10",
            state_with_second_singular_value(0.9e-10),
            0,
            1,
        ),
        (
            "a singular value of 1.1e-10",
            state_with_second_singular_value(1.1e-10),
            0,
            2,
        ),
        (
            "an ill-conditioned rank of two",
            ill_conditioned_rank_two(),
            1,
            2,
        ),
    ];
    for (scenario, state, cut, rank) in rows {
        assert_eq!(state.schmidt_rank(cut), Ok(rank), "{scenario}");
    }
}

/// A state whose amplitudes are all zero has rank 0 at its cut, and the
/// chain still has a bond of 1, the least a bond can be.
#[test]
fn a_bond_is_at_least_one_where_the_schmidt_rank_is_zero() {
    let state = ReferenceState::from_amplitudes(&[c(0.0, 0.0); 4]);
    let shape = ENGINE
        .shape(&state)
        .expect("the reference reports its chain");
    assert_eq!(shape.bond_dimension(0), Some(1));
}

/// A gate of a random circuit: one-site gates on a site, and controlled
/// gates on a control and a target.
#[derive(Clone, Copy, Debug)]
enum Gate {
    H(usize),
    S(usize),
    T(usize),
    X(usize),
    Rx(f64, usize),
    Ry(f64, usize),
    Rz(f64, usize),
    Cx(usize, usize),
    Cz(usize, usize),
}

impl Gate {
    /// The gate's sites, the control first, and its matrix, row-major with
    /// the first site the most significant bit; rotations by `θ` are
    /// `exp(−iθP/2)`.
    fn on_sites(self) -> (Vec<usize>, Vec<Complex64>) {
        let (o, l, i) = (c(0.0, 0.0), c(1.0, 0.0), c(0.0, 1.0));
        let half = |theta: f64| (theta / 2.0).sin_cos();
        match self {
            Self::H(q) => (vec![q], hadamard().to_vec()),
            Self::S(q) => (vec![q], vec![l, o, o, i]),
            Self::T(q) => (
                vec![q],
                vec![l, o, o, Complex64::from_polar(1.0, FRAC_PI_4)],
            ),
            Self::X(q) => (vec![q], vec![o, l, l, o]),
            Self::Rx(theta, q) => {
                let (sin, cos) = half(theta);
                (
                    vec![q],
                    vec![c(cos, 0.0), c(0.0, -sin), c(0.0, -sin), c(cos, 0.0)],
                )
            }
            Self::Ry(theta, q) => {
                let (sin, cos) = half(theta);
                (
                    vec![q],
                    vec![c(cos, 0.0), c(-sin, 0.0), c(sin, 0.0), c(cos, 0.0)],
                )
            }
            Self::Rz(theta, q) => {
                let phase = |sign: f64| Complex64::from_polar(1.0, sign * theta / 2.0);
                (vec![q], vec![phase(-1.0), o, o, phase(1.0)])
            }
            Self::Cx(control, target) => (vec![control, target], cx().to_vec()),
            Self::Cz(control, target) => {
                let mut cz = vec![o; 16];
                for (k, value) in [l, l, l, -l].into_iter().enumerate() {
                    cz[5 * k] = value;
                }
                (vec![control, target], cz)
            }
        }
    }
}

/// A `SplitMix64` stream, so that the random circuits are the same on
/// every run.
struct Stream(SplitMix64);

impl Stream {
    fn below(&mut self, n: usize) -> usize {
        usize::try_from(self.0.next_u64() % n as u64).expect("below a usize")
    }

    /// An angle in [0, 2π).
    fn angle(&mut self) -> f64 {
        self.0.next_uniform() * std::f64::consts::TAU
    }

    /// Two distinct sites of `sites`, in either order, neighbours or not.
    fn pair(&mut self, sites: usize) -> (usize, usize) {
        let first = self.below(sites);
        let second = (first + 1 + self.below(sites - 1)) % sites;
        (first, second)
    }
}

/// A random circuit of `one_site` one-site gates on `sites` sites, with
/// `entangling` controlled gates among them at random places.
fn random_circuit(
    stream: &mut Stream,
    sites: usize,
    one_site: usize,
    entangling: usize,
) -> Vec<Gate> {
    let mut gates: Vec<Gate> = (0..one_site)
        .map(|_| {
            let q = stream.below(sites);
            match stream.below(7) {
                0 => Gate::H(q),
                1 => Gate::S(q),
                2 => Gate::T(q),
                3 => Gate::X(q),
                4 => Gate::Rx(stream.angle(), q),
                5 => Gate::Ry(stream.angle(), q),
                _ => Gate::Rz(stream.angle(), q),
            }
        })
        .collect();
    for _ in 0..entangling {
        let (control, target) = stream.pair(sites);
        let gate = if stream.below(2) == 0 {
            Gate::Cx(control, target)
        } else {
            Gate::Cz(control, target)
        };
        let at = stream.below(gates.len() + 1);
        gates.insert(at, gate);
    }
    gates
}

fn reference_of(sites: usize, circuit: &[Gate]) -> ReferenceState {
    let mut state = prepared(sites);
    for gate in circuit {
        let (on, matrix) = gate.on_sites();
        apply(&mut state, &on, &matrix);
    }
    state
}

/// The Schmidt rank at `cut` of `state`, by a singular value decomposition
/// of its amplitudes split at the cut: the singular values above 1e-10.
/// The test that calls it checks that none lies near that threshold.
fn rank_by_svd(state: &ReferenceState, cut: usize) -> usize {
    let left = 1 << (cut + 1);
    let right = 1 << (state.site_count() - cut - 1);
    let matrix = DMatrix::from_fn(left, right, |l, r| state.amplitude(l | r << (cut + 1)));
    let values = matrix.svd(false, false).singular_values;
    assert!(
        values.iter().all(|&value| !(1e-13..1e-6).contains(&value)),
        "a singular value lies near the rank threshold: {values}"
    );
    values.iter().filter(|&&value| value > 1e-10).count()
}

/// The reference computes its bonds as Schmidt ranks by its own one-sided
/// Jacobi method. At every cut they equal the ranks an independent
/// singular value decomposition (nalgebra's) gives, on
/// random circuits of five sites with zero to four controlled gates,
/// twenty circuits of each count from fixed seeds. The ranks seen are one,
/// two and four. A rank of three needs a tuned state, which random gates
/// almost never give; `the_exact_chain_has_the_schmidt_rank_at_each_cut`
/// has one.
#[test]
fn the_schmidt_ranks_are_those_a_singular_value_decomposition_gives() {
    const SITES: usize = 5;
    let mut stream = Stream(SplitMix64::new(0x5EED_F5A1));
    let mut seen = [false; 5];
    for entangling in 0..=4 {
        for round in 0..20 {
            let circuit = random_circuit(&mut stream, SITES, 20, entangling);
            let state = reference_of(SITES, &circuit);
            let shape = ENGINE
                .shape(&state)
                .expect("the reference reports its chain");
            for cut in 0..SITES - 1 {
                let rank = rank_by_svd(&state, cut);
                seen[rank] = true;
                assert_eq!(
                    shape.bond_dimension(cut),
                    Some(rank),
                    "cut {cut} of circuit {round} of {entangling} controlled gates: {circuit:?}"
                );
            }
        }
    }
    assert!(seen[1] && seen[2] && seen[4], "the ranks seen: {seen:?}");
}
