// Copyright (c) Microsoft Corporation.
// Licensed under the MIT License.

//! The checks of the [`MpsEngine`](crate::MpsEngine) methods that can
//! refuse a call: one function per method for its arguments, all but
//! `fork`, `shape` and `retained_weight`, which take no argument to check,
//! and [`computed_expectation`] for the value `expectation` computes.
//!
//! They exist so that every engine refuses a faulty call with the same
//! [`Refusal`]: an engine calls the method's check before it changes the
//! state, so a refused call leaves the state as it was. They make every
//! refusal but [`Refusal::ZeroProbabilityOutcome`], which reads the state:
//! the method makes that one itself, once its check passes.
//!
//! Each function of a method takes its arguments in the method's order,
//! with the state's site count in place of the state, and returns the
//! refusal of a fault it finds. Which refusal a call with several faults
//! gets is unspecified, except where a function states the order it
//! checks in (`apply`, `sample`, `conditional_probability_of_one` and
//! `expectation`): for a list of sites, a site out of range first, then
//! one named twice. An engine passes the refusal on with `?`:
//!
//! ```
//! use num_complex::Complex64;
//! use tensornet::{Refusal, checks};
//!
//! let x = [0.0, 1.0, 1.0, 0.0].map(|re| Complex64::new(re, 0.0));
//! assert_eq!(checks::apply(2, &[1], &x), Ok(()));
//! assert_eq!(
//!     checks::apply(2, &[2], &x),
//!     Err(Refusal::SiteOutOfRange { site: 2, sites: 2 })
//! );
//! ```

use crate::repeated_site::first_repeated_site;
use crate::{MpsShape, PauliSum, Refusal};
use num_complex::Complex64;

// COMPATIBILITY NOTE: this tolerance and rule are those of Q#'s `Apply` in
// the evaluator's backend, hence a matrix one accepts, the other accepts too.
/// How far the entries of `M·M† − I` may sum, in magnitude, for `apply` to
/// take `M` as unitary: loose enough for the rounding of a gate computed
/// in `f64`, even a product of many fused gates. A larger deviation is
/// refused.
pub const UNITARITY_TOLERANCE: f64 = 1e-9;

/// The most sites an operator given to `apply` may act on. It refuses a
/// larger one with [`Refusal::TooManySites`].
pub(crate) const MAX_GATE_SITES: usize = 2;

/// The refusal of [`MpsEngine::prepare`](crate::MpsEngine::prepare): a
/// site of `capacity` that is not two-level. Each site holds one qubit, so
/// its physical extent, the number of values it can take, must be 2.
///
/// # Errors
///
/// [`Refusal::NotTwoLevel`].
pub fn prepare(capacity: &MpsShape) -> Result<(), Refusal> {
    match (0..capacity.site_count())
        .map(|site| {
            let levels = capacity
                .physical_dimension(site)
                .expect("a site below the capacity's site count has a physical extent");
            (site, levels)
        })
        .find(|&(_, levels)| levels != 2)
    {
        Some((site, levels)) => Err(Refusal::NotTwoLevel { site, levels }),
        None => Ok(()),
    }
}

/// The refusal of [`MpsEngine::apply`](crate::MpsEngine::apply) on a state
/// of `site_count` sites: no site or more than two, a site out of range or
/// named twice, a matrix whose length is not `4^sites.len()`, or a matrix
/// of that length that is not unitary. On `k` sites the matrix is
/// `2^k × 2^k`, one row and one column per joint value of the sites, so it
/// has `4^k` entries.
///
/// It checks in that order and refuses the first fault it finds. So an
/// operator on more than two sites is refused as such, whatever its sites
/// and its matrix.
///
/// A matrix `M` is unitary when the entries of `M·M† − I` sum, in
/// magnitude, to at most [`UNITARITY_TOLERANCE`];
/// [`MpsEngine::apply`](crate::MpsEngine::apply) says why an engine needs
/// it. A sum that is not finite (a matrix with a NaN or an infinite entry)
/// is refused. For a gate on `k` sites, the check costs `d³ = 8^k` complex
/// multiplications: `M` is `d×d`, `d = 2^k`, and each of the `d²` entries
/// of `M·M†` sums `d` products. That is 8 for a one-site gate and 64 for a
/// two-site one, small beside an engine's work on the gate, so every call
/// is checked.
///
/// # Errors
///
/// [`Refusal::NoSites`], [`Refusal::TooManySites`],
/// [`Refusal::SiteOutOfRange`], [`Refusal::RepeatedSite`],
/// [`Refusal::MatrixLength`] and [`Refusal::NotUnitary`].
pub fn apply(site_count: usize, sites: &[usize], matrix: &[Complex64]) -> Result<(), Refusal> {
    if sites.is_empty() {
        return Err(Refusal::NoSites);
    }
    if sites.len() > MAX_GATE_SITES {
        return Err(Refusal::TooManySites { sites: sites.len() });
    }
    distinct_sites(site_count, sites, |&site| site)?;
    let expected = 1 << (2 * sites.len());
    if matrix.len() != expected {
        return Err(Refusal::MatrixLength {
            sites: sites.len(),
            expected,
            actual: matrix.len(),
        });
    }
    // Should this check cost too much beside an engine's work, the
    // fallback is a `Unitary` matrix type that `apply` takes, checked once
    // when built; never an unchecked `apply`.
    let deviation = unitarity_deviation(matrix, 1 << sites.len());
    if deviation <= UNITARITY_TOLERANCE {
        Ok(())
    } else {
        Err(Refusal::NotUnitary { deviation })
    }
}

/// `Σ_{i,j} |(M·M†)[i][j] − δ_ij|` for the row-major `dim`×`dim` matrix `M`.
fn unitarity_deviation(matrix: &[Complex64], dim: usize) -> f64 {
    let mut deviation = 0.0;
    for (i, row) in matrix.chunks_exact(dim).enumerate() {
        for (j, other) in matrix.chunks_exact(dim).enumerate() {
            let product: Complex64 = row.iter().zip(other).map(|(a, b)| a * b.conj()).sum();
            let identity = if i == j { 1.0 } else { 0.0 };
            // `norm_sqr().sqrt()`, not `norm()`: `hypot` avoids an overflow
            // only an entry far from unitary reaches (refused either way, as
            // infinity or NaN), and costs more.
            deviation += (product - identity).norm_sqr().sqrt();
        }
    }
    deviation
}

/// The refusal of
/// [`MpsEngine::probability_of_one`](crate::MpsEngine::probability_of_one)
/// on a state of `site_count` sites: `site` out of range.
///
/// # Errors
///
/// [`Refusal::SiteOutOfRange`].
pub fn probability_of_one(site_count: usize, site: usize) -> Result<(), Refusal> {
    in_range(site_count, site)
}

/// The refusals of [`MpsEngine::conditional_probability_of_one`][method]
/// that its arguments alone decide, on a state of `site_count` sites: a
/// site of `given` out of range or named twice, or `site` out of range.
/// It checks in that order and refuses the first fault it finds: a site of
/// `given` out of range first, then one named twice, then `site`.
/// Once these pass, the method makes its own refusal,
/// [`Refusal::ZeroProbabilityOutcome`], since that reads the state.
///
/// `site` may be among the sites of `given`: the answer is then 0 or 1.
///
/// # Errors
///
/// [`Refusal::SiteOutOfRange`] and [`Refusal::RepeatedSite`].
///
/// [method]: crate::MpsEngine::conditional_probability_of_one
pub fn conditional_probability_of_one(
    site_count: usize,
    site: usize,
    given: &[(usize, bool)],
) -> Result<(), Refusal> {
    distinct_sites(site_count, given, |&(at, _)| at)?;
    in_range(site_count, site)
}

/// The refusal of [`MpsEngine::project`](crate::MpsEngine::project) that
/// its arguments alone decide, on a state of `site_count` sites: `site` out
/// of range. Once this passes, the method makes its own refusal,
/// [`Refusal::ZeroProbabilityOutcome`], since that reads the state.
///
/// # Errors
///
/// [`Refusal::SiteOutOfRange`].
pub fn project(site_count: usize, site: usize) -> Result<(), Refusal> {
    in_range(site_count, site)
}

/// The refusal of [`MpsEngine::sample`](crate::MpsEngine::sample) on a
/// state of `site_count` sites: a site out of range or named twice, in
/// that order: a list with both faults is refused for the site out of
/// range. An empty list of sites is no fault in itself. The number of shots
/// is not checked, so a site out of range or repeated is refused even with
/// zero shots.
///
/// # Errors
///
/// [`Refusal::SiteOutOfRange`] and [`Refusal::RepeatedSite`].
pub fn sample(site_count: usize, sites: &[usize]) -> Result<(), Refusal> {
    distinct_sites(site_count, sites, |&site| site)
}

/// The refusals of
/// [`MpsEngine::expectation`](crate::MpsEngine::expectation) that its
/// arguments alone decide, on a state of `site_count` sites: a factor, of
/// any term, on a site out of range, or coefficients whose moduli, the
/// identity's included, do not sum to a finite `f64`. It checks in that
/// order: an observable with both faults is refused for the site.
///
/// The bound on the sum exists so that a value the engine computes in
/// `f64` stays finite: every expectation of a Pauli term lies in [−1, 1],
/// so the observable's exact value is at most that sum in modulus.
/// Rounding near `f64::MAX` may still carry a partial sum past it, so the
/// method checks the value too, with [`computed_expectation`].
///
/// # Errors
///
/// [`Refusal::SiteOutOfRange`] and [`Refusal::CoefficientsTooLarge`].
pub fn expectation(site_count: usize, observable: &PauliSum) -> Result<(), Refusal> {
    let mut moduli = observable.identity_coefficient().norm();
    for term in observable.terms() {
        for &(site, _) in term.factors() {
            in_range(site_count, site)?;
        }
        moduli += term.coefficient().norm();
    }
    if moduli.is_finite() {
        Ok(())
    } else {
        Err(Refusal::CoefficientsTooLarge)
    }
}

/// The refusal of the value
/// [`MpsEngine::expectation`](crate::MpsEngine::expectation) computes,
/// once [`expectation`] has passed: a value with a component that is not
/// finite, which rounding near `f64::MAX` can make. An engine calls it on
/// its value before returning it, since the method's contract promises a
/// finite value.
///
/// # Errors
///
/// [`Refusal::CoefficientsTooLarge`].
pub fn computed_expectation(value: Complex64) -> Result<(), Refusal> {
    if value.re.is_finite() && value.im.is_finite() {
        Ok(())
    } else {
        Err(Refusal::CoefficientsTooLarge)
    }
}

/// `site` out of range.
fn in_range(site_count: usize, site: usize) -> Result<(), Refusal> {
    if site < site_count {
        Ok(())
    } else {
        Err(Refusal::SiteOutOfRange {
            site,
            sites: site_count,
        })
    }
}

/// A site of `items` out of range or named twice: an out-of-range site
/// first, then the first site named a second time. It takes the items as
/// they come (sites, or conditions), so the check of a conditional
/// probability copies no condition, and a gate's check allocates nothing.
fn distinct_sites<T>(
    site_count: usize,
    items: &[T],
    site_of: impl Fn(&T) -> usize,
) -> Result<(), Refusal> {
    items
        .iter()
        .try_for_each(|item| in_range(site_count, site_of(item)))?;
    match first_repeated_site(items.iter().map(&site_of)) {
        Some(site) => Err(Refusal::RepeatedSite { site }),
        None => Ok(()),
    }
}

#[cfg(test)]
mod tests;
