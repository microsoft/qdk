// Copyright (c) Microsoft Corporation.
// Licensed under the MIT License.

//! The argument checks, each refusing its faults and accepting its edges:
//! an engine calls them before it touches its state, so every engine
//! refuses a bad call with the same refusal.

use crate::test_utils::{c, cx, hadamard};
use crate::{MpsShape, Pauli, PauliSum, PauliTerm, Refusal, checks};
use num_complex::Complex64;

fn diagonal(a: f64, b: f64) -> [Complex64; 4] {
    [c(a, 0.0), c(0.0, 0.0), c(0.0, 0.0), c(b, 0.0)]
}

/// A two-site unitary built as the product of many gates, as fusion builds
/// one: unitary to rounding only.
fn fused_gates(count: usize) -> Vec<Complex64> {
    let (h, t) = (
        hadamard(),
        [
            c(1.0, 0.0),
            c(0.0, 0.0),
            c(0.0, 0.0),
            Complex64::from_polar(1.0, 0.7),
        ],
    );
    let h_t: Vec<Complex64> = (0..16)
        .map(|at| h[(at / 8) * 2 + (at % 4) / 2] * t[((at / 4) % 2) * 2 + at % 2])
        .collect();
    let layers = [cx().to_vec(), h_t];
    let identity: Vec<Complex64> = (0..16)
        .map(|at| c(if at % 5 == 0 { 1.0 } else { 0.0 }, 0.0))
        .collect();
    (0..count).fold(identity, |fused, k| {
        let layer = &layers[k % layers.len()];
        (0..16)
            .map(|at| {
                (0..4)
                    .map(|j| layer[at / 4 * 4 + j] * fused[j * 4 + at % 4])
                    .sum()
            })
            .collect()
    })
}

fn z_terms(sites: &[&[usize]]) -> PauliSum {
    let terms = sites
        .iter()
        .map(|sites| {
            PauliTerm::new(c(1.0, 0.0), sites.iter().map(|&s| (s, Pauli::Z)).collect())
                .expect("a term on distinct sites")
        })
        .collect();
    PauliSum::new(c(0.0, 0.0), terms).expect("finite coefficients")
}

/// A chain of qubits, which every qubit program prepares.
#[test]
fn prepare_accepts_a_chain_of_qubits() {
    let capacity = MpsShape::qubit_chain(3, 2).expect("three sites form a chain");
    assert_eq!(checks::prepare(&capacity), Ok(()));
}

/// A site that is not exactly two-level, refused before an engine lays out
/// any site: a qutrit between qubits; a one-level site, so two levels
/// exactly, not at most; and a lone qutrit, whose physical axis is its
/// only one, the case a lone-qubit program meets.
#[test]
fn prepare_refuses_a_site_that_is_not_two_level() {
    let cases = [
        (vec![vec![2, 1], vec![1, 3, 1], vec![1, 2]], 1, 3),
        (vec![vec![2, 1], vec![1, 1]], 1, 1),
        (vec![vec![3]], 0, 3),
    ];
    for (sites, site, levels) in cases {
        let capacity = MpsShape::new(sites).expect("each case is a chain");
        assert_eq!(
            checks::prepare(&capacity),
            Err(Refusal::NotTwoLevel { site, levels })
        );
    }
}

/// A CNOT on two of three sites, given in reverse order, as a simulator
/// passes a gate whose control is the later qubit.
#[test]
fn apply_accepts_a_unitary_on_distinct_sites_in_range() {
    assert_eq!(checks::apply(3, &[2, 0], &cx()), Ok(()));
}

/// Each fault alone, then several at once, each call refused for the
/// fault checked first: the number of sites, then the sites, then the
/// matrix's length, then its unitarity. Alone: the one-element identity
/// on no site; the identity on three sites, unitary and of the right
/// length, as a method would pass a Toffoli it did not decompose; a
/// one-site matrix for two sites, and a two-site one for one, which an
/// engine reading `4^k` entries would read past or mostly ignore.
/// Together: three sites, one out of range and one
/// repeated, with an empty matrix; 32 sites, for which `4^32` would not
/// fit a `usize`; no site with an empty matrix; a site out of range with
/// a one-site matrix; and diag(1, 0) on two sites, whose four entries,
/// read as one row of a 4×4 matrix, deviate from unitary by 0.
#[test]
fn apply_refuses_the_first_fault_in_the_order_it_checks() {
    let thirty_two: Vec<usize> = (0..32).collect();
    let identity_on_three: Vec<Complex64> = (0..64)
        .map(|at| c(if at % 9 == 0 { 1.0 } else { 0.0 }, 0.0))
        .collect();
    let cases: [(usize, &[usize], Vec<Complex64>, Refusal); 9] = [
        (2, &[], vec![c(1.0, 0.0)], Refusal::NoSites),
        (
            3,
            &[2, 0, 1],
            identity_on_three,
            Refusal::TooManySites { sites: 3 },
        ),
        (
            2,
            &[0, 1],
            hadamard().to_vec(),
            Refusal::MatrixLength {
                sites: 2,
                expected: 16,
                actual: 4,
            },
        ),
        (
            1,
            &[0],
            cx().to_vec(),
            Refusal::MatrixLength {
                sites: 1,
                expected: 4,
                actual: 16,
            },
        ),
        (
            2,
            &[0, 5, 0],
            Vec::new(),
            Refusal::TooManySites { sites: 3 },
        ),
        (
            32,
            &thirty_two,
            vec![c(1.0, 0.0)],
            Refusal::TooManySites { sites: 32 },
        ),
        (2, &[], Vec::new(), Refusal::NoSites),
        (
            2,
            &[0, 2],
            hadamard().to_vec(),
            Refusal::SiteOutOfRange { site: 2, sites: 2 },
        ),
        (
            2,
            &[0, 1],
            diagonal(1.0, 0.0).to_vec(),
            Refusal::MatrixLength {
                sites: 2,
                expected: 16,
                actual: 4,
            },
        ),
    ];
    for (site_count, sites, matrix, refusal) in cases {
        assert_eq!(
            checks::apply(site_count, sites, &matrix),
            Err(refusal),
            "{sites:?}"
        );
    }
}

/// A matrix of the right length that is not unitary is refused with its
/// deviation, the sum of the magnitudes of the entries of `M·M† − I`. The
/// rows: a measurement's projector passed as a gate, which only its
/// deviation tells apart; the identity on two sites with its last diagonal
/// entry zero, a unitary but for its last row, which a check reading only
/// the first rows, or one site's worth of them, would take; and
/// M = [[1, 2], [0, 0]], whose `M·M† − I` = [[4, 0], [0, −1]] sums to 5,
/// while `M†·M − I` = [[0, 2], [2, 3]] sums to 7, so the row tells the two
/// products apart.
#[test]
fn apply_refuses_a_non_unitary_matrix_with_the_deviation_of_m_times_its_adjoint() {
    let last_diagonal_zero: Vec<Complex64> = (0..16)
        .map(|at| c(if at % 5 == 0 && at < 15 { 1.0 } else { 0.0 }, 0.0))
        .collect();
    // (scenario, site count, sites, matrix, deviation)
    let rows = [
        ("a projector", 1, vec![0], diagonal(1.0, 0.0).to_vec(), 1.0),
        (
            "the last row not of a unitary",
            3,
            vec![0, 1],
            last_diagonal_zero,
            1.0,
        ),
        // COMPATIBILITY NOTE: this behavior was present in Q#'s `Apply` in
        // the evaluator's backend, which measures M·M† − I, hence we
        // measure it too, so that both refuse the same matrices.
        (
            "M·M†, not M†·M",
            1,
            vec![0],
            vec![c(1.0, 0.0), c(2.0, 0.0), c(0.0, 0.0), c(0.0, 0.0)],
            5.0,
        ),
    ];
    for (scenario, site_count, sites, matrix, deviation) in rows {
        assert_eq!(
            checks::apply(site_count, &sites, &matrix),
            Err(Refusal::NotUnitary { deviation }),
            "{scenario}"
        );
    }
}

/// diag(1 + δ, 1) deviates by 2δ + δ²: accepted at δ = 4e-10, refused at
/// δ = 1e-9, so the tolerance sits between. Gate fusion multiplies many
/// gates into one matrix, unitary to rounding only, which the tolerance
/// absorbs: a product of 1000 two-site gates is accepted.
#[test]
fn apply_takes_a_matrix_within_the_tolerance_as_unitary() {
    assert_eq!(checks::apply(1, &[0], &diagonal(1.0 + 4e-10, 1.0)), Ok(()));
    assert_eq!(checks::apply(2, &[0, 1], &fused_gates(1000)), Ok(()));
    assert!(matches!(
        checks::apply(1, &[0], &diagonal(1.0 + 1e-9, 1.0)),
        Err(Refusal::NotUnitary { deviation }) if deviation > checks::UNITARITY_TOLERANCE
    ));
}

/// A NaN entry and an infinite entry are refused, the NaN with a NaN
/// deviation. A NaN compares false with every bound, so a check written
/// as "refuse above the tolerance" would let it through.
#[test]
fn apply_refuses_a_matrix_with_a_non_finite_entry() {
    assert!(matches!(
        checks::apply(1, &[0], &diagonal(f64::NAN, 1.0)),
        Err(Refusal::NotUnitary { deviation }) if deviation.is_nan()
    ));
    assert!(matches!(
        checks::apply(1, &[0], &diagonal(f64::INFINITY, 1.0)),
        Err(Refusal::NotUnitary { .. })
    ));
}

/// The answer is then 0 or 1, which a caller may ask for.
#[test]
fn conditional_probability_of_one_accepts_the_site_among_the_conditions() {
    assert_eq!(
        checks::conditional_probability_of_one(2, 1, &[(1, true)]),
        Ok(())
    );
}

/// A sample of no qubits, which a program measuring none asks for, is no
/// fault in itself.
#[test]
fn sample_accepts_no_sites() {
    assert_eq!(checks::sample(2, &[]), Ok(()));
}

/// An observable whose terms name sites in any order, and the identity
/// alone, which has no factor.
#[test]
fn expectation_accepts_factors_in_range_and_the_identity_alone() {
    assert_eq!(checks::expectation(3, &z_terms(&[&[2, 0], &[1]])), Ok(()));
    assert_eq!(checks::expectation(1, &z_terms(&[])), Ok(()));
}

/// `f64::MAX`, the largest finite coefficient a part may have.
const MAX: f64 = f64::MAX;

/// An observable on site 0 with the identity's coefficient `identity` and
/// one Z term per coefficient of `terms`.
fn with_coefficients(identity: Complex64, terms: &[Complex64]) -> PauliSum {
    let terms = terms
        .iter()
        .map(|&coefficient| {
            PauliTerm::new(coefficient, vec![(0, Pauli::Z)]).expect("a term on one site")
        })
        .collect();
    PauliSum::new(identity, terms).expect("coefficients with finite parts")
}

/// An observable's coefficients are refused when the sum of their moduli,
/// the identity's included, computed in `f64`, is not finite, whatever
/// their signs and order: on |0⟩, Z terms of `[M, M, −M, −M]` have the
/// value 0, but a plain sum of their terms overflows, while
/// `[M, −M, M, −M]` does not.
/// The rows partition such observables: a sum of moduli of exactly `MAX`
/// (accepted, from one term, two, or a term and the identity), the same
/// with one coefficient raised to the next `f64` (refused), past it with
/// signs that cancel (refused in both orders), past it only through the
/// identity's coefficient (refused), and past it only through a complex
/// coefficient whose parts are finite (refused).
#[test]
fn expectation_refuses_coefficients_whose_moduli_sum_past_f64_max() {
    let real = |re| c(re, 0.0);
    let refused = Err(Refusal::CoefficientsTooLarge);
    let rows = [
        ("one term of MAX", real(0.0), vec![real(MAX)], Ok(())),
        (
            "two halves of MAX",
            real(0.0),
            vec![real(MAX / 2.0), real(MAX / 2.0)],
            Ok(()),
        ),
        (
            "the identity and a term, each half of MAX",
            real(MAX / 2.0),
            vec![real(-MAX / 2.0)],
            Ok(()),
        ),
        (
            "one coefficient raised to the next f64",
            real(0.0),
            vec![real(MAX / 2.0), real((MAX / 2.0).next_up())],
            refused.clone(),
        ),
        (
            "signs that cancel, an overflowing order",
            real(0.0),
            vec![real(MAX), real(MAX), real(-MAX), real(-MAX)],
            refused.clone(),
        ),
        (
            "signs that cancel, an alternating order",
            real(0.0),
            vec![real(MAX), real(-MAX), real(MAX), real(-MAX)],
            refused.clone(),
        ),
        (
            "past MAX through the identity",
            real((MAX / 2.0).next_up()),
            vec![real(MAX / 2.0)],
            refused.clone(),
        ),
        (
            "a modulus past MAX from finite parts",
            real(0.0),
            vec![c(MAX, MAX)],
            refused,
        ),
    ];
    for (observable, identity, terms, expected) in rows {
        let checked = checks::expectation(1, &with_coefficients(identity, &terms));
        assert_eq!(checked, expected, "{observable}");
    }
}

/// An observable with a factor out of range and coefficients too large is
/// refused for the site, even where the coefficients overflow before the
/// term that names it: a caller's bug in its sites is reported first.
#[test]
fn expectation_refuses_a_site_out_of_range_before_coefficients_too_large() {
    let terms = vec![
        PauliTerm::new(c(MAX, 0.0), vec![(0, Pauli::Z)]).expect("a term on one site"),
        PauliTerm::new(c(MAX, 0.0), vec![(0, Pauli::Z)]).expect("a term on one site"),
        PauliTerm::new(c(1.0, 0.0), vec![(7, Pauli::Z)]).expect("a term on one site"),
    ];
    let observable = PauliSum::new(c(0.0, 0.0), terms).expect("finite coefficients");
    assert_eq!(
        checks::expectation(2, &observable),
        Err(Refusal::SiteOutOfRange { site: 7, sites: 2 })
    );
}

/// An expectation's value is refused exactly when a part of it is not
/// finite, so no engine returns one. The rows partition values: finite,
/// up to `MAX` in each part (accepted); an infinite real or imaginary part,
/// of either sign (refused); a NaN real or imaginary part (refused).
#[test]
fn computed_expectation_refuses_a_value_with_a_part_not_finite() {
    let refused = Err(Refusal::CoefficientsTooLarge);
    let rows = [
        ("finite", c(MAX, -MAX), Ok(())),
        (
            "an infinite real part",
            c(f64::INFINITY, 0.0),
            refused.clone(),
        ),
        (
            "an infinite imaginary part",
            c(0.0, f64::NEG_INFINITY),
            refused.clone(),
        ),
        ("a NaN real part", c(f64::NAN, 0.0), refused.clone()),
        ("a NaN imaginary part", c(0.0, f64::NAN), refused),
    ];
    for (value, computed, expected) in rows {
        assert_eq!(checks::computed_expectation(computed), expected, "{value}");
    }
}

/// Every method that names sites refuses one past the chain, wherever it
/// names it, and takes the chain's last site: a gate on a qubit the
/// program never allocated; a measurement's read or projection one past
/// the last qubit; a shot's earlier outcomes, given as conditions, naming
/// a qubit past the chain, or the qubit asked about past it; a sample of a
/// qubit past the chain; and an observable with a site out of range in a
/// later term, or in a later factor of a term, since every factor of every
/// term is checked, not only the first.
#[test]
fn every_method_takes_the_last_site_and_refuses_the_next() {
    let out_of_range =
        |site, sites| -> Result<(), Refusal> { Err(Refusal::SiteOutOfRange { site, sites }) };
    let rows = [
        (
            "apply",
            checks::apply(2, &[0, 2], &cx()),
            out_of_range(2, 2),
        ),
        (
            "probability_of_one, the last site",
            checks::probability_of_one(3, 2),
            Ok(()),
        ),
        (
            "probability_of_one, the next",
            checks::probability_of_one(3, 3),
            out_of_range(3, 3),
        ),
        (
            "conditional_probability_of_one, a condition",
            checks::conditional_probability_of_one(2, 0, &[(1, true), (2, false)]),
            out_of_range(2, 2),
        ),
        (
            "conditional_probability_of_one, the site asked about",
            checks::conditional_probability_of_one(2, 2, &[(0, true)]),
            out_of_range(2, 2),
        ),
        ("project, the last site", checks::project(2, 1), Ok(())),
        (
            "project, the next",
            checks::project(2, 2),
            out_of_range(2, 2),
        ),
        ("sample", checks::sample(2, &[1, 2]), out_of_range(2, 2)),
        (
            "expectation, a later term",
            checks::expectation(2, &z_terms(&[&[0], &[1], &[7]])),
            out_of_range(7, 2),
        ),
        (
            "expectation, a later factor",
            checks::expectation(2, &z_terms(&[&[0], &[1, 7]])),
            out_of_range(7, 2),
        ),
    ];
    for (call, checked, expected) in rows {
        assert_eq!(checked, expected, "{call}");
    }
}

/// Every method that takes a list of sites refuses one named twice: a CNOT
/// whose control is its target, which no two-site contraction can apply;
/// a shot's earlier outcomes naming one qubit twice, which may give it two
/// values; a sample naming one qubit twice, whose two columns could
/// disagree.
#[test]
fn every_method_taking_a_list_of_sites_refuses_one_named_twice() {
    let rows = [
        ("apply", checks::apply(3, &[1, 1], &cx()), 1),
        (
            "conditional_probability_of_one",
            checks::conditional_probability_of_one(3, 0, &[(1, true), (2, false), (1, true)]),
            1,
        ),
        ("sample", checks::sample(2, &[0, 1, 0]), 0),
    ];
    for (call, checked, site) in rows {
        assert_eq!(checked, Err(Refusal::RepeatedSite { site }), "{call}");
    }
}

/// A list of sites with a site out of range and a site named twice is
/// refused for the one out of range, even when the repeat comes first, so
/// a caller gets the same refusal however its list is ordered. Of a
/// conditional probability's faults, those of the conditions come before
/// the site asked about.
#[test]
fn a_list_of_sites_is_refused_for_a_site_out_of_range_before_one_named_twice() {
    let rows = [
        (
            "sample",
            checks::sample(2, &[0, 0, 9]),
            Refusal::SiteOutOfRange { site: 9, sites: 2 },
        ),
        (
            "conditional_probability_of_one, in the conditions",
            checks::conditional_probability_of_one(2, 0, &[(0, true), (0, true), (9, false)]),
            Refusal::SiteOutOfRange { site: 9, sites: 2 },
        ),
        (
            "conditional_probability_of_one, the conditions before the site",
            checks::conditional_probability_of_one(2, 9, &[(0, true), (0, true)]),
            Refusal::RepeatedSite { site: 0 },
        ),
    ];
    for (call, checked, expected) in rows {
        assert_eq!(checked, Err(expected), "{call}");
    }
}
