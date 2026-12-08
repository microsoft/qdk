// Copyright (c) Microsoft Corporation.
// Licensed under the MIT License.

//! The trait's default `conditional_probability_of_one`, through an engine
//! that keeps it; the contract's other code is tested in its own files.

use crate::reference::{ExactReference, ReferenceError, ReferenceState};
use crate::test_utils::{c, cx, hadamard};
use crate::{MpsEngine, MpsShape, PauliSum, Refusal};
use num_complex::Complex64;

const REFERENCE: ExactReference = ExactReference;

/// The reference without its own conditional probability, so that the
/// trait's default answers it: an engine that has no projected
/// contraction.
struct DefaultConditional {
    /// Whether P(One) is read from plain sums of squares, as an engine
    /// that does not scale small sums reads it, where the reference scales
    /// them.
    reads_probability_plainly: bool,
}

/// [`DefaultConditional`] over the reference's P(One).
const DEFAULT: DefaultConditional = DefaultConditional {
    reads_probability_plainly: false,
};

impl MpsEngine for DefaultConditional {
    type State = ReferenceState;
    type Error = ReferenceError;

    fn prepare(&self, capacity: &MpsShape) -> Result<ReferenceState, ReferenceError> {
        REFERENCE.prepare(capacity)
    }
    fn apply(
        &self,
        state: &mut ReferenceState,
        sites: &[usize],
        matrix: &[Complex64],
    ) -> Result<(), ReferenceError> {
        REFERENCE.apply(state, sites, matrix)
    }
    fn probability_of_one(
        &self,
        state: &ReferenceState,
        site: usize,
    ) -> Result<f64, ReferenceError> {
        if !self.reads_probability_plainly {
            return REFERENCE.probability_of_one(state, site);
        }
        let squares = (0..1usize << state.site_count()).map(|i| (i, state.amplitude(i).norm_sqr()));
        let ones: f64 = squares
            .clone()
            .filter(|&(i, _)| i >> site & 1 == 1)
            .map(|(_, p)| p)
            .sum();
        Ok(ones / squares.map(|(_, p)| p).sum::<f64>())
    }
    fn project(
        &self,
        state: &mut ReferenceState,
        site: usize,
        one: bool,
    ) -> Result<f64, ReferenceError> {
        REFERENCE.project(state, site, one)
    }
    fn fork(&self, state: &ReferenceState) -> Result<ReferenceState, ReferenceError> {
        REFERENCE.fork(state)
    }
    fn sample(
        &self,
        state: &ReferenceState,
        sites: &[usize],
        shots: usize,
        seed: u64,
    ) -> Result<Vec<bool>, ReferenceError> {
        REFERENCE.sample(state, sites, shots, seed)
    }
    fn expectation(
        &self,
        state: &ReferenceState,
        observable: &PauliSum,
    ) -> Result<Complex64, ReferenceError> {
        REFERENCE.expectation(state, observable)
    }
    fn shape(&self, state: &ReferenceState) -> Result<MpsShape, ReferenceError> {
        REFERENCE.shape(state)
    }
    fn retained_weight(&self, state: &ReferenceState) -> Result<f64, ReferenceError> {
        REFERENCE.retained_weight(state)
    }
}

/// Three entangled sites with no value certain: `Ry(0.7)` on site 0, H on
/// site 1, then CX from 0 to 2 and from 1 to 0.
fn entangled() -> ReferenceState {
    let capacity = MpsShape::qubit_chain(3, usize::MAX).expect("three sites form a chain");
    let mut state = REFERENCE.prepare(&capacity).expect("three sites are held");
    let (s, k) = 0.35f64.sin_cos();
    let ry = [c(k, 0.0), c(-s, 0.0), c(s, 0.0), c(k, 0.0)];
    for (sites, matrix) in [
        (&[0][..], &ry[..]),
        (&[1], &hadamard()),
        (&[0, 2], &cx()),
        (&[1, 0], &cx()),
    ] {
        REFERENCE
            .apply(&mut state, sites, matrix)
            .expect("unitary gates on sites in range");
    }
    state
}

fn conditional(
    state: &ReferenceState,
    site: usize,
    given: &[(usize, bool)],
) -> Result<f64, Option<Refusal>> {
    conditional_by(&DEFAULT, state, site, given)
}

fn conditional_by(
    engine: &DefaultConditional,
    state: &ReferenceState,
    site: usize,
    given: &[(usize, bool)],
) -> Result<f64, Option<Refusal>> {
    engine
        .conditional_probability_of_one(state, site, given)
        .map_err(|e| crate::MpsEngineError::refusal(&e).cloned())
}

/// Every condition on the other two sites, each absent, Zero or One (none
/// at all included), in both orders.
#[test]
fn the_default_conditional_probability_is_the_exact_one() {
    let state = entangled();
    for site in 0..3 {
        let others: Vec<usize> = (0..3).filter(|&at| at != site).collect();
        for values in 0..9 {
            // A base-3 digit per other site: 0 absent, 1 Zero, 2 One.
            let given: Vec<(usize, bool)> = others
                .iter()
                .zip([values % 3, values / 3])
                .filter(|&(_, digit)| digit > 0)
                .map(|(&at, digit)| (at, digit == 2))
                .collect();
            let reversed: Vec<(usize, bool)> = given.iter().rev().copied().collect();
            let expected = REFERENCE
                .conditional_probability_of_one(&state, site, &given)
                .expect("no value of the state is certain");
            for given in [given, reversed] {
                let actual = conditional(&state, site, &given).expect("a valid condition");
                assert!(
                    (actual - expected).abs() < 1e-12,
                    "site {site} given {given:?}: {actual}, not {expected}"
                );
            }
        }
    }
}

/// The answer of a site among its own conditions is its value: 1 for One,
/// 0 for Zero.
#[test]
fn the_default_conditional_probability_of_a_given_site_is_its_value() {
    let state = entangled();
    for (one, expected) in [(true, 1.0), (false, 0.0)] {
        let actual = conditional(&state, 1, &[(0, false), (1, one)]).expect("a valid condition");
        assert!(
            (actual - expected).abs() < 1e-12,
            "site 1 given {one}: {actual}"
        );
    }
}

#[test]
fn the_default_conditional_probability_runs_the_checks() {
    let state = entangled();
    assert_eq!(
        conditional(&state, 0, &[(1, true), (1, true)]),
        Err(Some(Refusal::RepeatedSite { site: 1 }))
    );
}

/// On a GHZ state, site 0 One and site 1 Zero never happen together: the
/// projection on the second value refuses it, and the default passes its
/// refusal on. On a state whose norm is NaN or zero, every probability is
/// NaN, and with no condition nothing is projected: the default refuses the
/// empty condition itself. So it does where the norm only rounds to 0 for
/// an engine that reads P(One) plainly: two amplitudes of 2⁻⁵⁴⁰ square to
/// 2⁻¹⁰⁸⁰, below the smallest `f64`, read as 0/0.
#[test]
fn the_default_conditional_probability_refuses_a_condition_of_probability_zero_or_nan() {
    let capacity = MpsShape::qubit_chain(3, usize::MAX).expect("three sites form a chain");
    let mut ghz = REFERENCE.prepare(&capacity).expect("three sites are held");
    for (sites, matrix) in [
        (&[0][..], &hadamard()[..]),
        (&[0, 1], &cx()),
        (&[1, 2], &cx()),
    ] {
        REFERENCE
            .apply(&mut ghz, sites, matrix)
            .expect("unitary gates on sites in range");
    }
    assert_eq!(
        conditional(&ghz, 2, &[(0, true), (1, false)]),
        Err(Some(Refusal::ZeroProbabilityOutcome))
    );
    let zero = c(0.0, 0.0);
    let rounds_to_zero = c(2f64.powi(-540), 0.0);
    let plain = DefaultConditional {
        reads_probability_plainly: true,
    };
    for (engine, amplitudes) in [
        (&DEFAULT, [c(f64::NAN, 0.0), c(1.0, 0.0)]),
        (&DEFAULT, [zero, zero]),
        (&plain, [rounds_to_zero, rounds_to_zero]),
    ] {
        let state = ReferenceState::from_amplitudes(&amplitudes);
        assert_eq!(
            conditional_by(engine, &state, 0, &[]),
            Err(Some(Refusal::ZeroProbabilityOutcome)),
            "{amplitudes:?}"
        );
    }
}
