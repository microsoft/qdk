// Copyright (c) Microsoft Corporation.
// Licensed under the MIT License.

//! The argument checks of the [`MpsEngine`](crate::MpsEngine) methods that
//! can refuse a call, one function per method: all but `fork`, `shape` and
//! `retained_weight`, which take no argument to check.
//!
//! They exist so that every engine refuses a faulty call with the same
//! [`Refusal`]: an engine calls the method's check before it changes the
//! state. They make every refusal but [`Refusal::ZeroProbabilityOutcome`],
//! which reads the state. Which refusal a call with several faults gets is
//! unspecified, except where a function states the order it checks in
//! (`apply`, `sample` and `conditional_probability_of_one`): for a list of
//! sites, a site out of range first, then one named twice. Each function
//! takes the method's arguments, with the state's site count in place of
//! the state, and an engine passes its refusal on with `?`:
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
/// take `M` as unitary: loose enough for a gate computed in `f64`.
pub const UNITARITY_TOLERANCE: f64 = 1e-9;

/// The most sites an operator given to `apply` may act on. It refuses a
/// larger one with [`Refusal::TooManySites`].
pub(crate) const MAX_GATE_SITES: usize = 2;

/// The refusal of [`MpsEngine::prepare`](crate::MpsEngine::prepare): a
/// site of `capacity` that is not two-level.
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
/// not unitary within [`UNITARITY_TOLERANCE`], a NaN or infinite entry
/// included. It refuses the first fault in that order, so an operator on
/// more than two sites is refused as such, whatever its sites and its
/// matrix.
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

/// The refusal of [`MpsEngine::conditional_probability_of_one`][method]
/// on a state of `site_count` sites: a site of `given` out of range or
/// named twice, or `site` out of range, the first fault in that order.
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

/// The refusal of [`MpsEngine::project`](crate::MpsEngine::project) on a
/// state of `site_count` sites: `site` out of range.
///
/// # Errors
///
/// [`Refusal::SiteOutOfRange`].
pub fn project(site_count: usize, site: usize) -> Result<(), Refusal> {
    in_range(site_count, site)
}

/// The refusal of [`MpsEngine::sample`](crate::MpsEngine::sample) on a
/// state of `site_count` sites: a site out of range or named twice, the
/// first fault in that order. No sites is no fault, and the number of
/// shots is not checked.
///
/// # Errors
///
/// [`Refusal::SiteOutOfRange`] and [`Refusal::RepeatedSite`].
pub fn sample(site_count: usize, sites: &[usize]) -> Result<(), Refusal> {
    distinct_sites(site_count, sites, |&site| site)
}

/// The refusal of [`MpsEngine::expectation`](crate::MpsEngine::expectation)
/// on a state of `site_count` sites: a factor, of any term, on a site out
/// of range.
///
/// # Errors
///
/// [`Refusal::SiteOutOfRange`].
pub fn expectation(site_count: usize, observable: &PauliSum) -> Result<(), Refusal> {
    observable
        .terms()
        .iter()
        .flat_map(|term| term.factors().iter().map(|&(site, _)| site))
        .try_for_each(|site| in_range(site_count, site))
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

/// A site of `items` (sites, or conditions) out of range or named twice,
/// the out-of-range site first. It reads the items in place, so that a
/// gate's check allocates nothing.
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
