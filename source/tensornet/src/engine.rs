// Copyright (c) Microsoft Corporation.
// Licensed under the MIT License.

//! [`MpsEngine`], whose documentation states the contract, and what
//! engines may share: its checks, refusals, errors, sampling and exact
//! reference.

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
/// library. The engine knows sites, matrices, probabilities and seeds,
/// never instructions, shot identities, random number generators or
/// instruction sets. The method turns its gates into matrices and draws its
/// own randomness; the engine evolves, reads and samples the state. Each
/// method's documentation is its specification: what it computes, what an
/// engine must keep and why, and what an engine is free to choose. The
/// crate's `README.md` ("The engine") shows the order the method calls
/// them in.
///
/// Each site holds one qubit: an engine prepares one two-level site per
/// qubit. The caller chooses which qubit sits on which site. Every call and
/// every answer is in the caller's sites. An engine may move sites to bring
/// a gate's sites together (its routing); it hides that from every read,
/// [`shape`](Self::shape) included. How it routes is its own choice.
///
/// The method draws a measurement's values in one of three ways, each with
/// its own promise:
///
/// - per shot, with [`probability_of_one`](Self::probability_of_one) then
///   [`project`](Self::project): the method draws each value with its own
///   generator, so a shot replays from its own random stream, whatever
///   other shots ran;
/// - per shot on an unchanged state, with
///   [`conditional_probability_of_one`](Self::conditional_probability_of_one):
///   the same promise, for many shots on one state; each shot asks for
///   P(One) given its own earlier values;
/// - all at once, with [`sample`](Self::sample): each shot is an
///   independent draw. The values reproduce as a whole, not shot by shot,
///   and agree with another engine's only in distribution.
///
/// Every method takes `&self`, so one engine serves many states. Every
/// method may fail, because a state may live on a device that runs out of
/// memory. Only [`apply`](Self::apply) and [`project`](Self::project)
/// change the state. To serve any call, an engine may rewrite the state's
/// representation without changing the state: for example, an MPS engine
/// may move its canonical centre to the site a read asks about. A rewrite
/// rounds, so it may lose amplitudes below rounding relative to the
/// state's: ones too small, beside the state's largest, to survive the
/// rewrite's rounding. A later projection or condition on them may then be
/// refused. The reads take the state by shared reference: an engine that
/// evaluates lazily keeps its pending operators behind interior
/// mutability, and a read may first apply the operators pending since the
/// last one. Neither the engine nor its state need be `Send`; an engine
/// says so where its state is.
///
/// A call whose arguments break the contract is refused, with the
/// [`Refusal`] its method's `# Errors` section names. The method's
/// [`checks`] function makes the refusal before the method changes
/// anything, so the state is unchanged. The refusals that read the state,
/// [`Refusal::ZeroProbabilityOutcome`] and, for the value `expectation`
/// computes, [`Refusal::CoefficientsTooLarge`], come after the checks and
/// also leave the state unchanged. Any other error is the engine's own
/// failure; [`MpsEngineError::refusal`] tells the two apart. After a
/// failure the state is unspecified and the caller must drop it; no engine
/// undoes what a failed call began (`docs/design.md` says why).
///
/// A state whose ⟨ψ|ψ⟩ is zero or not finite has no normalized form, so
/// every read of the normalized state refuses it with
/// [`Refusal::ZeroProbabilityOutcome`], rather than answer NaN:
/// [`probability_of_one`](Self::probability_of_one),
/// [`conditional_probability_of_one`](Self::conditional_probability_of_one),
/// [`project`](Self::project), [`sample`](Self::sample) when it draws a
/// value, and [`expectation`](Self::expectation). A NaN would let a method
/// draw Zero silently (`uniform < NaN` is false) and fail only at a later
/// `project`, or never for a caller that only displays it. The refusal
/// costs one check of a value the read computes anyway.
///
/// `tensornet::reference::ExactReference` (feature `conformance`) does not
/// truncate; an engine's tests compare its reads with it.
///
/// `docs/design.md` lists the MPS libraries checked against this trait, and
/// what each needs.
pub trait MpsEngine {
    /// One matrix product state the engine holds. Dropping it releases it.
    type State;

    /// Why an operation failed: refused, with a [`Refusal`], or failed in
    /// the engine.
    type Error: MpsEngineError;

    /// The state |0…0⟩ on `capacity.site_count()` sites, one qubit each;
    /// its bonds (all 1) fit `capacity`. From then on, an engine that
    /// truncates keeps its chain within `capacity`. An engine that does not
    /// (the reference) may report, through [`shape`](Self::shape), a chain
    /// that outgrows it; a caller that needs the bound checks it with
    /// [`MpsShape::fits_within`].
    ///
    /// # Errors
    ///
    /// Refused as [`checks::prepare`] states. Fails when the engine cannot
    /// hold such a state.
    fn prepare(&self, capacity: &MpsShape) -> Result<Self::State, Self::Error>;

    /// Applies the unitary `matrix` to one or two `sites`: ψ ← (M ⊗ I)ψ, with
    /// I on every other site. The matrix is row-major, `M[out][in]`, over the
    /// sites' joint index 2·b₀ + b₁, where bⱼ is the value of `sites[j]` (b₀
    /// alone for one site). So `CX(control, target)` on `[control, target]`
    /// is the matrix textbooks print, and a method writes its gates as they
    /// are written down.
    ///
    /// On every engine, an operator acts on one or two sites. A method
    /// decomposes a larger gate (a Toffoli, for instance) before it calls
    /// `apply`. Every engine refuses an operator on more sites, so a caller
    /// learns the limit from the contract, not from an engine's failure.
    ///
    /// The matrix is checked to be unitary ([`checks::apply`]), because an
    /// engine relies on it. A unitary keeps the state's norm, and the
    /// canonical form of an engine that keeps one, which every later read
    /// assumes; a matrix that is not unitary would make every later read
    /// wrong, with no error.
    ///
    /// Where the state the gate leaves fits the capacity in the caller's
    /// sites, the gate drops only what the engine's cutoff discards at each
    /// split it makes, its routing's included; otherwise a result would
    /// depend on where its routing left the sites. Where that state does
    /// not fit, an engine that truncates keeps a state that fits, losing
    /// weight; which state it keeps may depend on its routing.
    ///
    /// # Errors
    ///
    /// Refused as [`checks::apply`] states. Fails as every method may.
    fn apply(
        &self,
        state: &mut Self::State,
        sites: &[usize],
        matrix: &[Complex64],
    ) -> Result<(), Self::Error>;

    /// P(One) for a measurement in Z of `site`, without changing the state:
    /// ⟨ψ|Π₁|ψ⟩ / ⟨ψ|ψ⟩, the probability in the normalized state, where Π₁
    /// projects `site` on One.
    ///
    /// It refuses a state with no normalized form, rather than answer NaN,
    /// because it is the same quantity as
    /// [`conditional_probability_of_one`](Self::conditional_probability_of_one)
    /// given nothing, and the two must answer alike.
    ///
    /// # Errors
    ///
    /// Refused as [`checks::probability_of_one`] states, and with
    /// [`Refusal::ZeroProbabilityOutcome`] on a state whose ⟨ψ|ψ⟩ is zero or
    /// not finite, which has no P(One). Fails as any method may.
    fn probability_of_one(&self, state: &Self::State, site: usize) -> Result<f64, Self::Error>;

    /// P(One) for a measurement in Z of `site`, given that each site of
    /// `given` was measured with the value beside it, without changing the
    /// state: ⟨ψ|Π Π₁|ψ⟩ / ⟨ψ|Π|ψ⟩, where Π projects each site of `given` on
    /// its value and Π₁ projects `site` on One.
    ///
    /// A method that samples many shots on one state, each with its own
    /// random stream, asks for one such probability per distinct set of
    /// earlier values. So an engine that can contract with projected sites
    /// should do so rather than copy the state. On a state with no
    /// normalized form, no condition has a probability, and every engine
    /// refuses every `given`, as it refuses every read of that state.
    ///
    /// Each condition of `given` has a probability given the conditions
    /// before it, in the engine's own normalized state. Where one of them
    /// is positive but below [`f64::MIN_POSITIVE`], an engine may refuse
    /// with [`Refusal::ZeroProbabilityOutcome`], or answer. It may refuse
    /// because an engine that conditions step by step sees each step's
    /// probability only as an `f64`, which may round to 0 there; so
    /// whether such a `given` is refused may depend on its order.
    ///
    /// Likewise, an engine may refuse, or answer, a condition whose
    /// amplitudes, given those before it, are below rounding relative to
    /// the state's: an engine that rewrites the state's representation, as
    /// the trait's doc says, may round those amplitudes to zero. Whether it
    /// does may depend on the order of the conditions too.
    ///
    /// The default checks the arguments, with the site count read from
    /// [`shape`](Self::shape). It then forks the state,
    /// [`project`](Self::project)s the fork on each `(site, value)` of
    /// `given`, in that order, and passes on a projection's refusal, then
    /// [`probability_of_one`](Self::probability_of_one)'s answer or refusal.
    /// So it refuses a state with no normalized form through those two
    /// methods' contracts, an empty `given` through `probability_of_one`'s.
    /// It refuses a step whose probability rounds to 0; an engine that must
    /// answer there overrides the method, as the reference does. The
    /// default reads `shape` only for the site count, so an engine whose
    /// `shape` costs a synchronization or a contraction should override it
    /// too.
    ///
    /// # Errors
    ///
    /// Refused as [`checks::conditional_probability_of_one`] states, and
    /// with [`Refusal::ZeroProbabilityOutcome`] when `given` has probability
    /// zero or NaN, or the state's ⟨ψ|ψ⟩ is zero or not finite, `given`
    /// empty or not. It may also be refused with it when a condition's
    /// probability, given those before it, is positive but below
    /// [`f64::MIN_POSITIVE`], or whose amplitudes are below rounding
    /// relative to the state's, as above. Fails as any method may.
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
        self.probability_of_one(&fork, site)
    }

    /// Projects `site` on One when `one` is true, on Zero when it is false.
    /// Returns p = ⟨ψ|Π|ψ⟩ / ⟨ψ|ψ⟩, the probability of that value in the
    /// normalized state, where Π projects `site` on that value. The
    /// normalized state becomes Π|ψ⟩ / √p, renormalized; how the engine
    /// divides the chain it holds is its choice. A projection is no
    /// truncation: up to rounding, on a state of moderate scale, it leaves
    /// the [`retained_weight`](Self::retained_weight) unchanged. Below
    /// [`f64::MIN_POSITIVE`] the weight is not promised.
    ///
    /// The engine computes p itself, so the state a projection leaves never
    /// depends on a caller's value: a wrong p would scale ⟨ψ|ψ⟩ by its ratio
    /// to the right one. A library whose call takes p, to spare a second
    /// contraction, keeps that saving inside its engine: it reuses the
    /// probability it last read for that site, or defers the division to its
    /// next contraction.
    ///
    /// # Errors
    ///
    /// Refused as [`checks::project`] states, and with
    /// [`Refusal::ZeroProbabilityOutcome`] when p is zero or NaN, as on a
    /// state whose ⟨ψ|ψ⟩ is zero or not finite, leaving the state unchanged.
    /// It may also be refused with it when the value's amplitudes are below
    /// rounding relative to the state's, as the trait's doc says.
    /// Fails as any method may.
    fn project(&self, state: &mut Self::State, site: usize, one: bool) -> Result<f64, Self::Error>;

    /// An independent copy of `state`: what one changes, the other does not
    /// see. The default
    /// [`conditional_probability_of_one`](Self::conditional_probability_of_one)
    /// projects a fork, and grouped shots share one state until a
    /// measurement splits them into forks.
    ///
    /// The copy holds the chain `state` holds, truncated or not: up to
    /// rounding, it reads what `state` reads and has its retained weight.
    /// Recomputing it from |0…0⟩ by the same operators would not do: that
    /// truncates along another path, to another approximation with another
    /// retained weight, so grouped shots would depend on how the shots are
    /// grouped.
    ///
    /// # Errors
    ///
    /// Fails when the engine cannot hold the copy.
    fn fork(&self, state: &Self::State) -> Result<Self::State, Self::Error>;

    /// Draws `shots` shots of the values of the distinct `sites`, from one
    /// seed, without changing the state: `values[s * sites.len() + t]` is
    /// shot `s`'s value of `sites[t]`. Each shot is a draw from the
    /// normalized state's distribution of those sites' values, independent
    /// of the other shots drawn with it. One call draws every shot, so an
    /// engine may share work among them (the conditional probabilities of a
    /// common prefix of values, or one sweep of the chain).
    ///
    /// The values reproduce as a whole: on the same engine, the same seed and
    /// number of shots give the same values. The contract promises no more:
    /// a shot is not a draw of its own, so a method that must replay a shot
    /// alone draws it per shot (see the trait's documentation). Any `u64`
    /// is a seed, and every bit of it feeds the draw. Engines agree with
    /// one another only in distribution, not value for value. An empty list
    /// of sites, or zero shots, gives no values; the sites are checked all
    /// the same.
    ///
    /// An engine that draws from its conditional probabilities may use
    /// [`sample_by_conditionals`](crate::sampling::sample_by_conditionals).
    ///
    /// # Errors
    ///
    /// Refused as [`checks::sample`] states, with any number of shots, zero
    /// included. Refused with [`Refusal::ZeroProbabilityOutcome`] on a state
    /// whose ⟨ψ|ψ⟩ is zero or not finite, when it draws a value. An engine
    /// that draws from its conditional probabilities passes on their
    /// refusal. Fails as any method may, for instance when the values do not
    /// fit in memory.
    fn sample(
        &self,
        state: &Self::State,
        sites: &[usize],
        shots: usize,
        seed: u64,
    ) -> Result<Vec<bool>, Self::Error>;

    /// The expectation of `observable` in the normalized state, without
    /// changing it: ⟨ψ|O|ψ⟩ / ⟨ψ|ψ⟩, computed as
    /// c + Σₜ cₜ⟨ψ|Pₜ|ψ⟩ / ⟨ψ|ψ⟩ for O = c + Σₜ cₜPₜ. The identity's
    /// coefficient c stands outside the division, so the identity's part is
    /// c exactly, even where ⟨ψ|ψ⟩ has drifted from 1.
    ///
    /// A value it returns is finite. The moduli of the coefficients, c's
    /// included, must sum to a finite `f64`; that sum bounds the
    /// observable's exact value. Near `f64::MAX`, rounding may still carry
    /// the computed value past the range, and the call is then refused: there,
    /// one order of the terms, or one engine, may be refused where another
    /// answers.
    ///
    /// # Errors
    ///
    /// Refused as [`checks::expectation`] states, and with
    /// [`Refusal::ZeroProbabilityOutcome`] on a state whose ⟨ψ|ψ⟩ is zero or
    /// not finite, which has no normalized form, whether the observable has
    /// terms or not. Refused with [`Refusal::CoefficientsTooLarge`] when the
    /// value computed is not finite, as [`checks::computed_expectation`]
    /// states. Fails as any method may.
    fn expectation(
        &self,
        state: &Self::State,
        observable: &PauliSum,
    ) -> Result<Complex64, Self::Error>;

    /// The chain the engine holds now, in the caller's sites: one site per
    /// qubit, in order, with the bond the engine holds at each cut. The
    /// engine's memory and time per gate grow with these bonds, and the
    /// largest ([`MpsShape::largest_bond_dimension`]) is the cost a method
    /// reports. An engine that truncates holds at most the capacity's bonds,
    /// even after a gate whose result does not fit them.
    ///
    /// It says how the engine behaves, not how entangled the state is: a
    /// bond need not be the state's Schmidt rank at its cut, and two engines
    /// may report different chains for one program. For instance, after a
    /// measurement an engine may keep a larger bond rather than compress
    /// again (its choice, for speed).
    ///
    /// # Errors
    ///
    /// Fails as any method may.
    fn shape(&self, state: &Self::State) -> Result<MpsShape, Self::Error>;

    /// The weight the engine's truncations have kept: the product of the
    /// fractions of the squared norm each truncation kept. A bond's size does
    /// not say whether its cut truncated; this weight says what the
    /// truncations cost in total. `docs/design.md` ("What the retained
    /// weight bounds") says what it bounds.
    ///
    /// It is 1 after [`prepare`](Self::prepare). Up to rounding and the
    /// unitarity tolerance of [`apply`](Self::apply), which adds up over
    /// gates, only a truncation changes it, and lowers it: gates that
    /// truncate nothing, and projections ([`project`](Self::project) says
    /// on which states), keep it. So on an engine that never truncates (the
    /// reference) it stays 1, up to that rounding and drift. A truncation
    /// that would
    /// take it below [`f64::MIN_POSITIVE`] fails instead.
    ///
    /// An engine may keep it as the norm ⟨ψ|ψ⟩ of a state it never
    /// renormalizes, or renormalize after each truncation and track it
    /// apart; either way every read is of the normalized state. Like the
    /// other reads, it may first apply the operators pending since the last
    /// read, so on an engine that truncates when it computes, reading it may
    /// truncate.
    ///
    /// # Errors
    ///
    /// Fails as any method may.
    fn retained_weight(&self, state: &Self::State) -> Result<f64, Self::Error>;
}

#[cfg(test)]
mod tests;
