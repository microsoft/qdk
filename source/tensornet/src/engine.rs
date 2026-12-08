// Copyright (c) Microsoft Corporation.
// Licensed under the MIT License.

//! [`MpsEngine`], the contract a matrix product state engine keeps, and
//! what every engine shares: its checks, refusals, errors, sampling and
//! exact reference.

pub mod checks;
mod mps_engine_error;
#[cfg(any(test, feature = "conformance"))]
pub mod reference;
mod refusal;
pub mod sampling;

pub use mps_engine_error::MpsEngineError;
pub use refusal::Refusal;

use crate::{MpsShape, PauliSum};
use num_complex::Complex64;

/// A matrix product state engine: what a library that holds matrix product
/// states does for a simulation method, in tensor terms only.
///
/// It exists so that a simulation method is written once over any such
/// library. The method turns its gates into matrices and draws its own
/// randomness; the engine evolves, reads and samples the state. The
/// crate's `README.md` ("The engine") shows the order of the calls.
///
/// Its conventions:
///
/// - each site holds one qubit, and every call and answer is in the
///   caller's sites, whatever routing the engine does;
/// - every method takes `&self`, so one engine serves many states, and
///   only [`apply`](Self::apply) and [`project`](Self::project) change a
///   state;
/// - a call whose arguments break the contract is refused with a
///   [`Refusal`] and leaves the state unchanged; any other error is the
///   engine's failure ([`MpsEngineError::refusal`] tells them apart), after
///   which the caller drops the state (`docs/design.md` says why).
///
/// A method draws a measurement's values per shot, with
/// [`probability_of_one`](Self::probability_of_one) then
/// [`project`](Self::project); per shot on an unchanged state, with
/// [`conditional_probability_of_one`](Self::conditional_probability_of_one);
/// or for all shots at once, with [`sample`](Self::sample), whose values
/// reproduce as a whole, not shot by shot.
///
/// `tensornet::reference::ExactReference` (feature `conformance`) gives, up
/// to rounding, the answer an engine with enough bond must give.
pub trait MpsEngine {
    /// One matrix product state the engine holds. Dropping it releases it.
    type State;

    /// Why an operation failed: refused, with a [`Refusal`], or failed in
    /// the engine.
    type Error: MpsEngineError;

    /// The state |0…0⟩ on `capacity.site_count()` sites, whose chain an
    /// engine that truncates then keeps within `capacity`.
    ///
    /// # Errors
    ///
    /// Refused as [`checks::prepare`] states. Fails when the engine cannot
    /// hold the state.
    fn prepare(&self, capacity: &MpsShape) -> Result<Self::State, Self::Error>;

    /// Applies the unitary `matrix` to one or two `sites`: ψ ← (M ⊗ I)ψ. The
    /// matrix is row-major, `M[out][in]`, over the sites' joint index with
    /// `sites[0]` the most significant bit, so `CX(control, target)` on
    /// `[control, target]` is the matrix textbooks print.
    ///
    /// Where the result fits the capacity, the gate drops only what the
    /// engine's cutoff discards, so a capacity with the largest bonds any
    /// state needs ([`MpsShape::qubit_chain`] with an unbounded max bond
    /// dimension) forces no other truncation. Where it does not fit, an
    /// engine that truncates keeps a state that fits, losing weight.
    ///
    /// # Errors
    ///
    /// Refused as [`checks::apply`] states. Fails as any method may.
    fn apply(
        &self,
        state: &mut Self::State,
        sites: &[usize],
        matrix: &[Complex64],
    ) -> Result<(), Self::Error>;

    /// P(One) for a measurement in Z of `site` in the normalized state,
    /// without changing the state.
    ///
    /// # Errors
    ///
    /// Refused as [`checks::probability_of_one`] states. Fails as any method
    /// may.
    fn probability_of_one(&self, state: &Self::State, site: usize) -> Result<f64, Self::Error>;

    /// P(One) for a measurement in Z of `site` in the normalized state,
    /// given that each site of `given` was measured with the value beside
    /// it, without changing the state. A method that samples many shots on
    /// one state asks for one per distinct set of earlier values.
    ///
    /// The default projects a fork of the state on each condition. An
    /// engine that can read with projected sites, or whose
    /// [`shape`](Self::shape) is costly, should override it.
    ///
    /// # Errors
    ///
    /// Refused as [`checks::conditional_probability_of_one`] states, and
    /// with [`Refusal::ZeroProbabilityOutcome`] when `given` has probability
    /// zero or NaN. Fails as any method may.
    fn conditional_probability_of_one(
        &self,
        state: &Self::State,
        site: usize,
        given: &[(usize, bool)],
    ) -> Result<f64, Self::Error> {
        let site_count = self.shape(state)?.site_count();
        checks::conditional_probability_of_one(site_count, site, given)?;
        let mut fork = self.fork(state)?;
        for &(at, one) in given {
            self.project(&mut fork, at, one)?;
        }
        let probability = self.probability_of_one(&fork, site)?;
        // An answer of NaN is refused: an empty `given` projects nothing,
        // so no projection has refused a state whose norm is zero or NaN.
        if probability.is_nan() {
            return Err(Refusal::ZeroProbabilityOutcome.into());
        }
        Ok(probability)
    }

    /// Projects `site` on One when `one` is true, on Zero when it is false,
    /// keeping the norm, and returns that value's probability in the
    /// normalized state. A projection is no truncation: it leaves the
    /// [`retained_weight`](Self::retained_weight) unchanged. The engine
    /// computes the probability itself, so the state a projection leaves
    /// does not depend on a caller's value.
    ///
    /// # Errors
    ///
    /// Refused as [`checks::project`] states, and with
    /// [`Refusal::ZeroProbabilityOutcome`] when the probability is zero or
    /// NaN, leaving the state unchanged. Fails as any method may.
    fn project(&self, state: &mut Self::State, site: usize, one: bool) -> Result<f64, Self::Error>;

    /// An independent copy of `state`, holding its chain, truncated or not:
    /// what one changes, the other does not see. Grouped shots share one
    /// state until a measurement splits them into forks.
    ///
    /// # Errors
    ///
    /// Fails when the engine cannot hold the copy.
    fn fork(&self, state: &Self::State) -> Result<Self::State, Self::Error>;

    /// Draws `shots` shots of the values of the distinct `sites`, without
    /// changing the state: `values[s * sites.len() + t]` is shot `s`'s value
    /// of `sites[t]`. Each shot is an independent draw from the normalized
    /// state's distribution; one call draws them all, so an engine may share
    /// work among them.
    ///
    /// On the same engine, the same seed and number of shots give the same
    /// values, and each bit of the seed selects them. An engine that draws
    /// from its conditional probabilities may use
    /// [`sample_by_conditionals`](crate::sampling::sample_by_conditionals).
    ///
    /// # Errors
    ///
    /// Refused as [`checks::sample`] states, with any number of shots, zero
    /// included. An engine that draws from its conditional probabilities
    /// also passes on their [`Refusal::ZeroProbabilityOutcome`]. Fails as
    /// any method may.
    fn sample(
        &self,
        state: &Self::State,
        sites: &[usize],
        shots: usize,
        seed: u64,
    ) -> Result<Vec<bool>, Self::Error>;

    /// The expectation of `observable` in the normalized state, without
    /// changing it.
    ///
    /// # Errors
    ///
    /// Refused as [`checks::expectation`] states. Fails as any method may.
    fn expectation(
        &self,
        state: &Self::State,
        observable: &PauliSum,
    ) -> Result<Complex64, Self::Error>;

    /// The chain the engine holds now, in the caller's sites: its bonds are
    /// what the engine's memory and time per gate grow with. An engine that
    /// truncates holds at most the capacity's bonds.
    ///
    /// It says how the engine behaves, not how entangled the state is: a
    /// bond need not be the state's Schmidt rank at its cut, and two engines
    /// may report different chains for one program.
    ///
    /// # Errors
    ///
    /// Fails as any method may.
    fn shape(&self, state: &Self::State) -> Result<MpsShape, Self::Error>;

    /// The weight the engine's truncations have kept: the product of the
    /// fractions of the squared norm each kept. It is 1 after
    /// [`prepare`](Self::prepare) and, up to rounding and the unitarity
    /// tolerance of [`apply`](Self::apply), does not increase. A truncation
    /// that would take it below [`f64::MIN_POSITIVE`] fails instead.
    /// `docs/design.md` ("What the retained weight bounds") says what it
    /// bounds.
    ///
    /// # Errors
    ///
    /// Fails as any method may.
    fn retained_weight(&self, state: &Self::State) -> Result<f64, Self::Error>;
}

#[cfg(test)]
mod tests;
