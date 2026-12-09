// Copyright (c) Microsoft Corporation.
// Licensed under the MIT License.

//! A measurement's operations on one site: probabilities, conditional
//! probabilities and projections, at the centre, on host copies of the
//! sites they read ([`host_site`](super::host_site)).
//!
//! Between gates, a program measures qubits. A simulator reads the
//! probability of a value, projects the state on the value it drew, and
//! draws samples from conditional probabilities. With the centre on a
//! site, the rest of the chain drops out of the site's reads. So a read
//! moves the centre there ([`centre_moves`](super::centre_moves)). It then
//! reads the site alone, through [`SiteAlgebra::read`], its pending gate
//! applied. The rules, stated for callers on [`MpsEngine`]'s methods:
//!
//! - **The state is kept.** A read changes the state only by applying a
//!   truncation a gate deferred. It moves the centre, which rewrites the
//!   state's representation without changing the state, as the trait
//!   permits: the move rounds, so an amplitude below rounding relative to
//!   the state's may be lost. It applies the window that fusion left
//!   pending, which truncates as any other operation's application of it
//!   would ([`fusion`](super::fusion)). A read with conditions projects
//!   them on a fork, so the caller's state is not projected.
//! - **Each value from its own weight.** A value's weight at the centre is
//!   the squared norm of the centre's elements for that value. A
//!   probability is that weight over the sum of both values' weights, not
//!   one minus the other's. So, when the other value's weight is positive
//!   and finite, a value of weight exactly zero reads exactly 0, and the
//!   other exactly 1. A rare value is not refused for its complement
//!   rounding to one. Each weight is a sum of squares, scaled where the
//!   plain sum would lose digits or overflow, so it is accurate to rounding
//!   relative to itself for finite elements at any scale, as BLAS's
//!   `dznrm2` computes a norm
//!   ([`ScaledWeight`](super::host_site::ScaledWeight)).
//! - **Projections.** A projection refuses a value of probability exactly
//!   zero, or NaN, before it projects. It divides the site by the norm of
//!   what it kept, computed scaled rather than as `√p`. It uploads the
//!   result as the site's new tensor. It leaves the retained weight as it
//!   is and drops no singular value of its own.
//! - **Reads of a probability.** A probability, conditional or not, and so
//!   a sample, refuses a probability of NaN as a projection does. So a
//!   state whose norm is zero or not finite is refused even when no
//!   condition is given.
//!
//! A read at the centre `C`, every other site an isometry `iso`. A
//! value's weight is the state, top, contracted with its conjugate,
//! bottom, the qubit's value `s` fixed on both sides:
//!
//! ```text
//!   [iso]--[iso]--[C]--[iso]       the state
//!     |      |     s     |
//!   [iso*]-[iso*]-[C*]-[iso*]      its conjugate
//! ```
//!
//! Each isometry contracts with its conjugate to the identity, from the
//! chain's ends inwards, so only `C`'s elements count:
//!
//! ```text
//!   weight(s) = sum over a, b of |C[a, s, b]|²
//!   P(s)      = weight(s) / (weight(0) + weight(1))
//! ```

use super::host_site::HostSite;
use super::{CanonicalMpsEngine, CanonicalMpsError, CanonicalMpsState, chain::Chain};
use crate::site_algebra::SiteAlgebra;
use tensornet::{MpsEngine, Refusal};

impl<A: SiteAlgebra> CanonicalMpsEngine<A> {
    /// P(Zero) and P(One) of `site`, with the centre moved there.
    pub(super) fn probabilities(
        &self,
        chain: &mut Chain<A::Tensor>,
        site: usize,
    ) -> Result<[f64; 2], CanonicalMpsError<A::Error>> {
        self.centre_on(chain, site)?;
        let centre = self.host_site(chain, site)?;
        Ok(value_probabilities(&centre))
    }

    /// P(Zero) and P(One) of `site` given `given` (checked). When `given`
    /// is not empty, each condition is projected in order, on a fork.
    /// Refuses a probability of NaN, which a norm of zero or not finite
    /// gives (an infinite element reads as NaN),
    /// with [`Refusal::ZeroProbabilityOutcome`]: with an empty `given`, no
    /// projection has refused it.
    pub(super) fn conditional_probabilities(
        &self,
        state: &CanonicalMpsState<A>,
        site: usize,
        given: &[(usize, bool)],
    ) -> Result<[f64; 2], CanonicalMpsError<A::Error>> {
        let probabilities = if given.is_empty() {
            self.probabilities(&mut state.chain.borrow_mut(), site)?
        } else {
            let mut fork = self.fork(state)?;
            let chain = fork.chain.get_mut();
            for &(at, one) in given {
                self.project_on(chain, at, one)?;
            }
            self.probabilities(chain, site)?
        };
        if probabilities.iter().any(|p| p.is_nan()) {
            return Err(Refusal::ZeroProbabilityOutcome.into());
        }
        Ok(probabilities)
    }

    /// Projects `site` (checked) on One when `one` is true, on Zero when it
    /// is false, and returns that value's probability. Refuses a value of
    /// probability zero or NaN with [`Refusal::ZeroProbabilityOutcome`].
    pub(super) fn project_on(
        &self,
        chain: &mut Chain<A::Tensor>,
        site: usize,
        one: bool,
    ) -> Result<f64, CanonicalMpsError<A::Error>> {
        let value = usize::from(one);
        self.centre_on(chain, site)?;
        let mut centre = self.host_site(chain, site)?;
        let probability = value_probabilities(&centre)[value];
        if probability == 0.0 || probability.is_nan() {
            return Err(Refusal::ZeroProbabilityOutcome.into());
        }
        centre.project(value);
        let projected = self
            .algebra
            .upload(&centre.elements)
            .map_err(CanonicalMpsError::Algebra)?;
        // The projected tensor holds the gate that was pending on the site.
        chain.sites[site].tensor = projected;
        chain.pending[site] = None;
        Ok(probability)
    }
}

/// P(Zero) and P(One) read from the centre site `centre`: each value's own
/// weight over the sum of both weights. Each weight comes at its own scale
/// ([`ScaledWeight`]). Both are brought to the larger scale. There the
/// weight at the larger scale is from 2⁻⁹⁶⁰ to `f64::MAX`/2 when unscaled,
/// and at least 1 when scaled. So, for finite elements not all zero, their
/// sum neither overflows nor underflows. Each quotient is scaled back last.
/// So, for finite elements, a probability is accurate to rounding relative
/// to itself, wherever it is a normal `f64`; one below the normal range
/// keeps the bits it has there. Where neither weight needed a scale, it is
/// the plain quotient.
///
/// [`ScaledWeight`]: super::host_site::ScaledWeight
#[inline]
fn value_probabilities(centre: &HostSite<'_>) -> [f64; 2] {
    let weights = [centre.weight_of(0), centre.weight_of(1)];
    let larger_scale = weights[0].scale.max(weights[1].scale);
    // Each weight's scale over the larger: a power of two, at most 1.
    let relative = weights.map(|weight| weight.scale / larger_scale);
    let total = weights[0].scaled * relative[0] * relative[0]
        + weights[1].scaled * relative[1] * relative[1];
    [0, 1].map(|value| weights[value].scaled / total * relative[value] * relative[value])
}

#[cfg(test)]
mod tests;
