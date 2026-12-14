// Copyright (c) Microsoft Corporation.
// Licensed under the MIT License.

//! The trait's default `conditional_probability_of_one`, through an engine
//! that keeps it, judged against the reference by a comparison that
//! permits the refusals the trait permits; the contract's other code is
//! tested in its own files.

use crate::reference::{ExactReference, ReferenceError, ReferenceState};
use crate::test_utils::{c, cx, hadamard};
use crate::{MpsEngine, MpsShape, PauliSum, Refusal};
use num_complex::Complex64;

const REFERENCE: ExactReference = ExactReference;

/// The reference without its own conditional probability, so that the
/// trait's default answers it: an engine that has no projected
/// contraction.
struct DefaultConditional;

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
        REFERENCE.probability_of_one(state, site)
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

/// A state where a condition's probability, taken alone, is below the
/// smallest normal `f64`, but each step is above it in another order. On
/// sites A = 0, B = 1 and C = 2, with s = 2⁻³⁰⁰: |B0 A0⟩ + s|B1 A0⟩ +
/// s²|B1 A1⟩, up to rounding, with C in |+⟩. Taken alone, P(A One) =
/// 2⁻¹²⁰⁰; B One first, then A One given B One, are each 2⁻⁶⁰⁰. C is
/// independent of both, so P(C One) is ½ under any condition of positive
/// probability.
fn tiny_conditions() -> ReferenceState {
    let capacity = MpsShape::qubit_chain(3, usize::MAX).expect("three sites form a chain");
    let mut state = REFERENCE.prepare(&capacity).expect("three sites are held");
    let s = 2f64.powi(-300);
    let (one, zero) = (c(1.0, 0.0), c(0.0, 0.0));
    // c² + s² rounds to 1, so both are unitary within the tolerance.
    let ry = [one, c(-s, 0.0), c(s, 0.0), one];
    // Ry on its second site, controlled by its first.
    let controlled_ry = [
        one,
        zero,
        zero,
        zero, //
        zero,
        one,
        zero,
        zero, //
        zero,
        zero,
        one,
        c(-s, 0.0), //
        zero,
        zero,
        c(s, 0.0),
        one,
    ];
    for (sites, matrix) in [
        (&[1][..], &ry[..]),
        (&[1, 0], &controlled_ry),
        (&[2], &hadamard()),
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
    DefaultConditional
        .conditional_probability_of_one(state, site, given)
        .map_err(|e| crate::MpsEngineError::refusal(&e).cloned())
}

/// Every condition on the other two sites, each absent, Zero or One (none
/// at all included), in both orders, on two states: one with no value
/// certain, and one where some conditions' probabilities, taken in one
/// order, fall below the smallest normal `f64` ([`tiny_conditions`]).
#[test]
fn the_default_conditional_probability_is_the_exact_one_or_a_permitted_refusal() {
    for state in [entangled(), tiny_conditions()] {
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
                for given in [given, reversed] {
                    let actual = conditional(&state, site, &given);
                    judge_conditional(&state, site, &given, &actual)
                        .unwrap_or_else(|e| panic!("{e}"));
                }
            }
        }
    }
}

/// On [`tiny_conditions`], with A One first, the first projection's
/// probability, 2⁻¹²⁰⁰, rounds to 0, and the default refuses; with B One
/// first, each step is 2⁻⁶⁰⁰, and it answers ½, as the reference does in
/// both orders.
#[test]
fn the_default_conditional_probability_refuses_a_condition_whose_probability_rounds_to_zero() {
    let state = tiny_conditions();
    assert_eq!(
        conditional(&state, 2, &[(0, true), (1, true)]),
        Err(Some(Refusal::ZeroProbabilityOutcome))
    );
    let answer = conditional(&state, 2, &[(1, true), (0, true)]).expect("steps of 2⁻⁶⁰⁰");
    assert!((answer - 0.5).abs() < 1e-15, "{answer}");
}

/// The comparison [`judge_conditional`], on results made up for the
/// purpose. The rows partition its verdicts: a refusal the reference does
/// not make, permitted (a step below the threshold) or not (every step
/// above it, a Zero step of 2⁻⁹⁸ among them); a refusal the reference also
/// makes; an answer where the reference refuses; an answer equal to the
/// reference's or off by 10⁻¹³ of it, above the tolerance though below
/// the absolute `1e-12` once used; and, beside a subnormal answer of the
/// reference (P(One) = 2⁻¹⁰⁶⁰ on amplitudes [1, 2⁻⁵³⁰]), an answer one
/// subnormal spacing off it, or one of 2·`MIN_POSITIVE`.
#[test]
fn the_conditional_judge_passes_the_reference_and_permitted_refusals_alone() {
    let entangled = entangled();
    let tiny = tiny_conditions();
    let a = 2f64.powi(-50);
    // Site 0 Zero has probability 2⁻⁹⁸, up to rounding: P(One) rounds to 1.
    let small_zero =
        ReferenceState::from_amplitudes(&[c(a, 0.0), c(0.5, 0.0), c(a, 0.0), c(0.5, 0.0)]);
    let refused = Err(Some(Refusal::ZeroProbabilityOutcome));
    let exact = REFERENCE
        .conditional_probability_of_one(&entangled, 0, &[(1, true)])
        .expect("no value of the state is certain");
    let subnormal_one = ReferenceState::from_amplitudes(&[c(1.0, 0.0), c(2f64.powi(-530), 0.0)]);
    let subnormal = REFERENCE
        .conditional_probability_of_one(&subnormal_one, 0, &[])
        .expect("One has a positive probability");
    assert!(
        0.0 < subnormal && subnormal < f64::MIN_POSITIVE,
        "a subnormal P(One): {subnormal}"
    );
    let cases = [
        (
            "step below the threshold",
            &tiny,
            2,
            &[(0, true), (1, true)][..],
            refused.clone(),
            true,
        ),
        (
            "every step above it",
            &entangled,
            0,
            &[(1, true)],
            refused.clone(),
            false,
        ),
        (
            "a small Zero step",
            &small_zero,
            1,
            &[(0, false)],
            refused.clone(),
            false,
        ),
        (
            "refused by the reference",
            &tiny,
            2,
            &[(1, false), (0, true)],
            refused,
            true,
        ),
        (
            "answered, the reference refusing",
            &tiny,
            2,
            &[(1, false), (0, true)],
            Ok(0.5),
            false,
        ),
        (
            "the reference's answer",
            &entangled,
            0,
            &[(1, true)],
            Ok(exact),
            true,
        ),
        (
            "off by 10⁻¹³",
            &entangled,
            0,
            &[(1, true)],
            Ok(exact * (1.0 + 1e-13)),
            false,
        ),
        (
            "a subnormal answer, a spacing off",
            &subnormal_one,
            0,
            &[],
            Ok(f64::from_bits(subnormal.to_bits() + 1)),
            true,
        ),
        (
            "a subnormal answer, far off",
            &subnormal_one,
            0,
            &[],
            Ok(2.0 * f64::MIN_POSITIVE),
            false,
        ),
    ];
    for (case, state, site, given, actual, passes) in cases {
        assert_eq!(
            judge_conditional(state, site, given, &actual).is_ok(),
            passes,
            "{case}"
        );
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
/// refusal on. On a state with no normalized form, the default refuses
/// every condition: an empty one through `probability_of_one`'s refusal,
/// a nonempty one through the first projection's. The states partition
/// such norms: NaN, zero, and infinite with site 0's One part finite or
/// zero; each holds two sites, so that site 1 can be a condition.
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
    let (zero, one, infinite) = (c(0.0, 0.0), c(1.0, 0.0), c(f64::INFINITY, 0.0));
    for amplitudes in [
        [c(f64::NAN, 0.0), one, zero, zero],
        [zero, zero, zero, zero],
        [infinite, one, zero, zero],
        [infinite, zero, zero, zero],
    ] {
        let state = ReferenceState::from_amplitudes(&amplitudes);
        for given in [&[][..], &[(1, false)], &[(1, true)]] {
            assert_eq!(
                conditional(&state, 0, given),
                Err(Some(Refusal::ZeroProbabilityOutcome)),
                "{amplitudes:?} given {given:?}"
            );
        }
    }
}

/// Judges an engine's answer to P(One) of `site` given `given` on `state`,
/// for an engine whose state is the reference's state (here the default
/// over the reference): a truncating engine's state, and so its answers,
/// may differ. It accepts an answer within the tolerance below of the
/// reference's, and the reference's own outcome where it refuses or fails.
/// Where the reference answers, it also accepts
/// [`Refusal::ZeroProbabilityOutcome`] when some condition's probability,
/// given those before it, is below [`f64::MIN_POSITIVE`]
/// ([`smallest_step`]), up to the step's rounding below; the trait permits
/// that refusal to every engine. The trait also permits a refusal below
/// rounding, but only to an engine that rewrites the state's
/// representation, which the default over the reference does not.
///
/// Answers are compared relative to the reference's, so a small answer is
/// judged as closely as a large one. With N the state's amplitudes, k the
/// conditions and u = 2⁻⁵³ the unit roundoff, the tolerance is
/// (4N + 2k + 8)·u, on a state of moderate scale. Each side's answer is a
/// ratio of two sums of at most N squares, within (2N + 3)·u of the exact
/// one. Before it, the engine's k projections divide the kept amplitudes
/// by one root each, which scales both sums alike but rounds each
/// amplitude: 2·u per projection on its square. The rest is slack. Below
/// `MIN_POSITIVE`, a rounding errs by up to u·`MIN_POSITIVE` absolute, not
/// u relative, so the scale is floored there and the same unit count
/// bounds the difference: beside a subnormal answer of the reference, an
/// answer up to 2N + k + 4 subnormal spacings (2u·`MIN_POSITIVE` each)
/// away passes.
///
/// Near the threshold, the step's own rounding decides nothing: a refusal
/// passes when the computed step is below `MIN_POSITIVE` widened by
/// [`step_rounding`]. For instance, amplitudes [1, 2⁻⁵¹¹] have an exact
/// P(One) of T / (1 + T) for T = `MIN_POSITIVE`, below T, yet it rounds to
/// T.
fn judge_conditional(
    state: &ReferenceState,
    site: usize,
    given: &[(usize, bool)],
    actual: &Result<f64, Option<Refusal>>,
) -> Result<(), String> {
    let expected = REFERENCE
        .conditional_probability_of_one(state, site, given)
        .map_err(|e| crate::MpsEngineError::refusal(&e).cloned());
    let amplitudes = 1 << state.site_count();
    let fits = match (actual, &expected) {
        (Ok(actual), Ok(expected)) => {
            let tolerance = units_of_rounding(4 * amplitudes + 2 * given.len() + 8);
            (actual - expected).abs() <= tolerance * expected.max(f64::MIN_POSITIVE)
        }
        (Err(Some(Refusal::ZeroProbabilityOutcome)), Ok(_)) => {
            smallest_step(state, given) < f64::MIN_POSITIVE * (1.0 + step_rounding(amplitudes))
        }
        (actual, expected) => actual == expected,
    };
    if fits {
        Ok(())
    } else {
        Err(format!(
            "site {site} given {given:?}: {actual:?}, where the reference \
             gives {expected:?}"
        ))
    }
}

/// The relative rounding of [`smallest_step`] on a state of N amplitudes,
/// (2N + 18)·u, for u = 2⁻⁵³ the unit roundoff. Each weight's sum carries
/// (N + 4)·u: dividing an amplitude by the largest, squaring it, and N
/// additions. The ratio of two sums carries (2N + 9)·u, the ratio of the
/// two largest moduli squared 7·u, and the two products 2·u.
fn step_rounding(amplitudes: usize) -> f64 {
    units_of_rounding(2 * amplitudes + 18)
}

/// `units` times the unit roundoff u = 2⁻⁵³.
fn units_of_rounding(units: usize) -> f64 {
    f64::from(u32::try_from(units).expect("a small state's count")) * f64::EPSILON / 2.0
}

/// The smallest probability of a condition of `given`, given those before
/// it, on the unprojected `state`; infinite when `given` is empty. Each is
/// the weight of the amplitudes that agree with the conditions through it,
/// over the weight of those that agree with the conditions before it: so
/// a Zero condition's probability is its own weight's, never 1 − P(One),
/// which loses a small P(Zero) when P(One) rounds to 1.
fn smallest_step(state: &ReferenceState, given: &[(usize, bool)]) -> f64 {
    (0..given.len())
        .map(|k| weight(state, &given[..=k]).over(&weight(state, &given[..k])))
        .fold(f64::INFINITY, f64::min)
}

/// ⟨ψ|Π|ψ⟩ for Π the projection on `given`, as `sum · largest²`: the
/// squares are summed after dividing each amplitude by the largest
/// modulus, so that a small weight keeps its bits rather than underflow.
struct Weight {
    /// The sum of the scaled squares: at least about 1, the largest's, unless
    /// the weight is 0.
    sum: f64,
    /// The largest modulus among the amplitudes; 0 when none agrees or
    /// every one is zero.
    largest: f64,
}

impl Weight {
    /// This weight over `whole`'s, without forming either: the ratio of
    /// the largest moduli is squared after the sums' ratio, so that only
    /// a result below the smallest `f64` underflows.
    fn over(&self, whole: &Weight) -> f64 {
        let largest = self.largest / whole.largest;
        self.sum / whole.sum * largest * largest
    }
}

/// The weight of the amplitudes of `state` that agree with `given`, read
/// one by one through the state's public amplitudes, site k being bit k of
/// a basis state's index as the reference's convention states.
fn weight(state: &ReferenceState, given: &[(usize, bool)]) -> Weight {
    let agreeing = || {
        (0..1usize << state.site_count())
            .filter(|&i| given.iter().all(|&(site, one)| (i >> site & 1 == 1) == one))
            .map(|i| state.amplitude(i))
    };
    let largest = agreeing().map(Complex64::norm).fold(0.0, f64::max);
    if largest == 0.0 {
        return Weight { sum: 0.0, largest };
    }
    let sum = agreeing().map(|a| (a / largest).norm_sqr()).sum();
    Weight { sum, largest }
}
