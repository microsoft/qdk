// Copyright (c) Microsoft Corporation.
// Licensed under the MIT License.

//! [`ExactReference`]: the [`MpsEngine`] other engines are checked
//! against, a full state vector that does not truncate.
//!
//! Its uses:
//!
//! - an engine's tests compare its answers with the reference's;
//! - this crate's tests and examples run on it;
//! - the tests of a method that runs on any engine (an MPS simulator) run
//!   on it where no other engine is available.
//!
//! It is for tests and small examples, so it builds under the feature
//! `conformance`.
//!
//! It holds all 2ⁿ amplitudes of a state, for up to
//! [`ExactReference::MAX_SITES`] sites. Its answers carry rounding error
//! alone, which grows with the number of sites, on states of moderate
//! scale (⟨ψ|ψ⟩ near 1). An expectation is a signed sum, so its error is
//! not relative to its value.
//!
//! Its chain is the state's own: the bond at each cut is the state's
//! numerical Schmidt rank there (its singular values above a small absolute
//! tolerance), or 1 when that rank is 0. The capacity does not bound its
//! bonds, so [`shape`](MpsEngine::shape) may report a chain larger than
//! the capacity; the caller checks.
//!
//! A call that cannot get the memory it needs fails with
//! [`ReferenceError::OutOfMemory`] rather than abort the process.
//!
//! Its conventions:
//!
//! - basis state `i` has site `k` as bit `k` of `i`; no engine call
//!   depends on it;
//! - its reads are of the normalized state, since `apply` accepts a matrix
//!   within [`UNITARITY_TOLERANCE`] of unitary, which may move ⟨ψ|ψ⟩.
//!
//! The current implementation holds the amplitudes as two vectors, of
//! their real and of their imaginary parts. Its probability reads sum
//! squared amplitudes, scaled when small (`scaled_squared_norm.rs`); its
//! bonds count singular values it computes itself (`singular_values.rs`);
//! it samples by the shared sampler, from its conditional probabilities.
//!
//! [`UNITARITY_TOLERANCE`]: crate::checks::UNITARITY_TOLERANCE

use crate::sampling::{self, SampleOutOfMemory};
use crate::{MpsEngine, MpsEngineError, MpsShape, Pauli, PauliSum, Refusal, checks};
use num_complex::Complex64;
use scaled_squared_norm::ScaledSquaredNorm;
use singular_values::singular_values;
use std::sync::OnceLock;

mod scaled_squared_norm;
mod singular_values;

/// The dimension of the largest gate [`checks::apply`] accepts, one on
/// [`checks::MAX_GATE_SITES`] sites.
const LARGEST_GATE_DIMENSION: usize = 1 << checks::MAX_GATE_SITES;

/// The exact reference engine. It holds no state of its own, so one value
/// serves any number of states.
#[derive(Clone, Copy, Debug, Default)]
pub struct ExactReference;

impl ExactReference {
    /// The most sites a state holds: 2²⁰ amplitudes, 16 MiB.
    pub const MAX_SITES: usize = 20;

    /// The reference.
    #[must_use]
    pub fn new() -> Self {
        Self
    }
}

/// A state of [`ExactReference`]: all 2ⁿ amplitudes, basis state `i` with
/// site `k` as bit `k`.
#[derive(Clone, Debug)]
pub struct ReferenceState {
    re: Vec<f64>,
    im: Vec<f64>,
    sites: usize,
    /// ⟨ψ|ψ⟩, once a read has computed it, until the amplitudes change, so
    /// that reads one after another, such as a sample's conditional
    /// probabilities, scan the state for it once.
    norm: OnceLock<f64>,
}

/// Two states are equal when their amplitudes are: the kept norm is
/// derived from them, kept or not.
impl PartialEq for ReferenceState {
    fn eq(&self, other: &Self) -> bool {
        self.sites == other.sites && self.re == other.re && self.im == other.im
    }
}

impl ReferenceState {
    /// How many sites it has.
    #[must_use]
    pub fn site_count(&self) -> usize {
        self.sites
    }

    /// The amplitude of basis state `index`, zero past the last.
    #[must_use]
    pub fn amplitude(&self, index: usize) -> Complex64 {
        Complex64::new(
            self.re.get(index).copied().unwrap_or(0.0),
            self.im.get(index).copied().unwrap_or(0.0),
        )
    }

    /// The largest ⟨ψ|ψ⟩, as computed, of a test state of finite amplitudes.
    /// The reads are written for states of norm about 1, as every state the
    /// engine builds is; 16·ε allows for the rounding of hand-written
    /// amplitudes such as 1/√2.
    #[cfg(test)]
    const LARGEST_TEST_NORM: f64 = 1.0 + 16.0 * f64::EPSILON;

    /// The state with these amplitudes, for tests that need a state the
    /// reference's calls do not build, such as a truncated chain or a broken
    /// one. Finite amplitudes must have ⟨ψ|ψ⟩ at most
    /// [`LARGEST_TEST_NORM`](Self::LARGEST_TEST_NORM).
    #[cfg(test)]
    pub(super) fn from_amplitudes(amplitudes: &[Complex64]) -> Self {
        let sites = amplitudes.len().trailing_zeros() as usize;
        assert!(
            amplitudes.len() > 1 && amplitudes.len() == 1 << sites,
            "a state of n sites has 2^n amplitudes, n at least 1"
        );
        assert!(
            sites <= ExactReference::MAX_SITES,
            "the reference holds at most {} sites, not {sites}",
            ExactReference::MAX_SITES
        );
        let state = Self {
            re: amplitudes.iter().map(|a| a.re).collect(),
            im: amplitudes.iter().map(|a| a.im).collect(),
            sites,
            norm: OnceLock::new(),
        };
        let norm = state.norm();
        let finite = amplitudes
            .iter()
            .all(|a| a.re.is_finite() && a.im.is_finite());
        assert!(
            !finite || norm <= Self::LARGEST_TEST_NORM,
            "a test state of finite amplitudes has ⟨ψ|ψ⟩ at most about 1, not {norm}"
        );
        state
    }

    /// |ψᵢ|², not divided by ⟨ψ|ψ⟩.
    fn probability(&self, i: usize) -> f64 {
        let (r, m) = (
            self.re.get(i).copied().unwrap_or(0.0),
            self.im.get(i).copied().unwrap_or(0.0),
        );
        r * r + m * m
    }

    /// ⟨ψ|ψ⟩, kept until the amplitudes change.
    fn norm(&self) -> f64 {
        // In index order, as the conditional's sums, which it then bounds.
        *self
            .norm
            .get_or_init(|| (0..self.re.len()).map(|i| self.probability(i)).sum())
    }

    /// The real and imaginary parts of the amplitudes, to change; the kept
    /// norm is dropped.
    fn amplitudes_mut(&mut self) -> (&mut [f64], &mut [f64]) {
        self.norm.take();
        (&mut self.re, &mut self.im)
    }

    /// The basis states that agree with `condition`, in increasing order,
    /// so that a read under a condition visits only those. The walk counts
    /// through the subsets of the bits outside the condition's mask, each
    /// added to its wanted bits.
    fn matching_indices(&self, condition: Condition) -> impl Iterator<Item = usize> + Clone {
        let Condition { mask, want } = condition;
        debug_assert_eq!(want & !mask, 0, "`want` has a bit outside `mask`");
        let free = (self.re.len() - 1) & !mask;
        // `(subset − free) & free` counts up in the free bits alone.
        std::iter::successors(Some(0), move |&subset: &usize| {
            let next = subset.wrapping_sub(free) & free;
            (next != 0).then_some(next)
        })
        .map(move |subset| want | subset)
    }

    /// The amplitudes of the basis states that agree with `condition`, in
    /// increasing order, for [`ScaledSquaredNorm::new`]'s scaled pass.
    fn amplitudes_where(&self, condition: Condition) -> impl Iterator<Item = Complex64> + Clone {
        self.matching_indices(condition).map(|i| self.amplitude(i))
    }

    /// The basis states where the site whose mask is `bit` (1 shifted left
    /// by the site) is One, in increasing order, as runs of their real and
    /// imaginary parts, for P(One)'s pass over half the state.
    ///
    /// Since site k is bit k of a basis state's index, the indices fall
    /// into blocks of 2·`bit` consecutive basis states: in each block, the
    /// site is Zero in the lower half and One in the upper half. Each run
    /// is a block's upper half, so the pass steps through memory with no
    /// index arithmetic per basis state. For site 1 of three (`bit` = 2):
    ///
    /// ```text
    /// index:  0 1 2 3 | 4 5 6 7    two blocks of 2·bit = 4
    /// site 1: 0 0 1 1 | 0 0 1 1
    ///             ^^^       ^^^    the runs
    /// ```
    fn runs_where_one(&self, bit: usize) -> impl Iterator<Item = (&[f64], &[f64])> {
        fn halves_where_one(parts: &[f64], bit: usize) -> impl Iterator<Item = &[f64]> {
            parts
                .chunks_exact(2 * bit)
                .map(move |block| block.split_at(bit).1)
        }
        halves_where_one(&self.re, bit).zip(halves_where_one(&self.im, bit))
    }

    /// The two plain sums of squares whose ratio is P(One of `site` |
    /// `condition`), in index order: over the basis states that agree with
    /// `condition`, and over those among them where `site` is One. The
    /// caller scales each when small, then divides.
    ///
    /// Under no condition (an empty `given`, as `probability_of_one`
    /// passes), the first is the kept ⟨ψ|ψ⟩, and the second takes one pass
    /// over half the state: the runs where `site` is One. Under a
    /// condition, one pass over the agreeing basis states takes both.
    fn sums_of_squares(&self, condition: Condition, site: usize) -> SumsOfSquares {
        if condition == Condition::NONE {
            self.sums_without_condition(site)
        } else {
            self.sums_under_condition(condition, site)
        }
    }

    /// [`sums_of_squares`](Self::sums_of_squares) under no condition: it
    /// reads half the state, since every basis state agrees and ⟨ψ|ψ⟩ is
    /// kept.
    fn sums_without_condition(&self, site: usize) -> SumsOfSquares {
        let (mut one, mut every_one_is_zero) = (0.0, true);
        for (re, im) in self.runs_where_one(1 << site) {
            for (&re, &im) in re.iter().zip(im) {
                let amplitude = Complex64::new(re, im);
                one += amplitude.norm_sqr();
                every_one_is_zero &= amplitude == Complex64::ZERO;
            }
        }
        // ⟨ψ|ψ⟩ adds the same squares, in the same order, as
        // `sums_under_condition` would, so both paths give the same sums.
        SumsOfSquares {
            condition: self.norm(),
            one,
            every_one_is_zero,
        }
    }

    /// [`sums_of_squares`](Self::sums_of_squares) under a condition: one
    /// pass over the agreeing basis states takes both sums, since no kept
    /// sum covers them.
    fn sums_under_condition(&self, condition: Condition, site: usize) -> SumsOfSquares {
        let bit = 1 << site;
        let mut sums = SumsOfSquares {
            condition: 0.0,
            one: 0.0,
            every_one_is_zero: true,
        };
        for i in self.matching_indices(condition) {
            let p = self.probability(i);
            sums.condition += p;
            if i & bit != 0 {
                sums.one += p;
                sums.every_one_is_zero &= self.amplitude(i) == Complex64::ZERO;
            }
        }
        sums
    }

    /// ⟨ψ|P|ψ⟩, real since P is Hermitian, for the Pauli string with X on
    /// the sites of `x` and Z on those of `z` (Y on both).
    fn pauli_expectation(&self, x: usize, z: usize) -> f64 {
        let (mut re, mut im) = (0.0, 0.0);
        for i in 0..self.re.len() {
            let (a, b) = (self.amplitude(i), self.amplitude(i ^ x));
            // P|i⟩ = i^#Y · (−1)^|i ∧ z| · |i ⊕ x⟩.
            let sign = if (i & z).count_ones().is_multiple_of(2) {
                1.0
            } else {
                -1.0
            };
            re += sign * (b.re * a.re + b.im * a.im);
            im += sign * (b.re * a.im - b.im * a.re);
        }
        match (x & z).count_ones() % 4 {
            0 => re,
            1 => -im,
            2 => -re,
            _ => im,
        }
    }

    /// The bond at `cut`: the state's numerical Schmidt rank there, or 1
    /// when it is 0.
    fn schmidt_rank(&self, cut: usize) -> Result<usize, ReferenceError> {
        const ZERO: f64 = 1e-10;
        let rank = singular_values(self.cut_vectors(cut)?)?
            .into_iter()
            .filter(|&value| value > ZERO)
            .count();
        Ok(rank.max(1))
    }

    /// The state as a matrix with sites 0..=cut as rows and the rest as
    /// columns, for its singular values. It is given as the vectors of its
    /// smaller side, rows or columns, since the matrix has no more singular
    /// values than those, so `singular_values` triangularizes the fewest.
    fn cut_vectors(&self, cut: usize) -> Result<Vec<Vec<Complex64>>, ReferenceError> {
        let low = cut + 1;
        let (rows, cols) = (1usize << low, 1usize << (self.sites - low));
        let entry = |row: usize, col: usize| self.amplitude(row | (col << low));
        let (count, length) = (rows.min(cols), rows.max(cols));
        let mut vectors = reserved(count)?;
        for index in 0..count {
            let mut vector = reserved(length)?;
            if rows <= cols {
                vector.extend((0..cols).map(|col| entry(index, col)));
            } else {
                vector.extend((0..rows).map(|row| entry(row, index)));
            }
            vectors.push(vector);
        }
        Ok(vectors)
    }
}

/// Why the reference did not do an operation: refused, a state larger than
/// it holds, or memory the machine could not give.
#[derive(Clone, Debug, PartialEq, thiserror::Error)]
pub enum ReferenceError {
    /// The call's arguments break the contract.
    #[error(transparent)]
    Refused(#[from] Refusal),
    /// A capacity with more sites than the reference holds: a failure of
    /// the reference, not a refusal, since another engine holds such a
    /// state.
    #[error("the exact reference holds at most {max} sites, not {requested}")]
    ChainTooLong {
        /// The sites asked for.
        requested: usize,
        /// [`ExactReference::MAX_SITES`].
        max: usize,
    },
    /// An allocation failed: a failure of the machine, not a refusal, since
    /// the same call may succeed with more memory free. A call that cannot
    /// get the memory it needs returns it rather than abort the process.
    /// [`ReferenceState`]'s `Clone` does abort, as any `Vec`'s;
    /// [`fork`](MpsEngine::fork) is its fallible copy.
    #[error("the memory could not hold a reservation of {bytes} bytes")]
    OutOfMemory {
        /// The size of the reservation that failed; `usize::MAX` when it is
        /// more than a `usize` can count.
        bytes: usize,
    },
}

impl From<SampleOutOfMemory> for ReferenceError {
    fn from(SampleOutOfMemory { bytes }: SampleOutOfMemory) -> Self {
        Self::OutOfMemory { bytes }
    }
}

impl MpsEngineError for ReferenceError {
    fn refusal(&self) -> Option<&Refusal> {
        match self {
            Self::Refused(refusal) => Some(refusal),
            Self::ChainTooLong { .. } | Self::OutOfMemory { .. } => None,
        }
    }
}

impl MpsEngine for ExactReference {
    type State = ReferenceState;
    type Error = ReferenceError;

    /// |0…0⟩ on the capacity's sites; fails with
    /// [`ReferenceError::ChainTooLong`] past [`ExactReference::MAX_SITES`].
    fn prepare(&self, capacity: &MpsShape) -> Result<ReferenceState, ReferenceError> {
        checks::prepare(capacity)?;
        let sites = capacity.site_count();
        if sites > Self::MAX_SITES {
            return Err(ReferenceError::ChainTooLong {
                requested: sites,
                max: Self::MAX_SITES,
            });
        }
        let n = 1usize << sites;
        let mut re = reserved(n)?;
        re.resize(n, 0.0);
        if let Some(first) = re.first_mut() {
            *first = 1.0;
        }
        let mut im = reserved(n)?;
        im.resize(n, 0.0);
        Ok(ReferenceState {
            re,
            im,
            sites,
            norm: OnceLock::new(),
        })
    }

    /// Applies the gate in place, allocating nothing.
    ///
    /// The current implementation applies it to each group of basis states
    /// that differ only on its sites, with the group's amplitudes held on
    /// the stack.
    fn apply(
        &self,
        state: &mut ReferenceState,
        sites: &[usize],
        matrix: &[Complex64],
    ) -> Result<(), ReferenceError> {
        checks::apply(state.sites, sites, matrix)?;
        let k = sites.len();
        let dim = 1usize << k;
        // The offset of local index `c` (sites[0] its most significant bit)
        // from a basis state with every site of `sites` clear.
        let mut offsets = [0usize; LARGEST_GATE_DIMENSION];
        for (c, offset) in offsets.iter_mut().enumerate().take(dim) {
            *offset = sites
                .iter()
                .enumerate()
                .filter(|&(j, _)| c >> (k - 1 - j) & 1 == 1)
                .fold(0, |o, (_, &site)| o | 1 << site);
        }
        let offsets = &offsets[..dim];
        let mask = sites.iter().fold(0, |m, &site| m | 1 << site);
        let mut column = [Complex64::new(0.0, 0.0); LARGEST_GATE_DIMENSION];
        let column = &mut column[..dim];
        let (re, im) = state.amplitudes_mut();
        for base in (0..re.len()).filter(|i| i & mask == 0) {
            for (a, &o) in column.iter_mut().zip(offsets) {
                *a = Complex64::new(
                    re.get(base | o).copied().unwrap_or(0.0),
                    im.get(base | o).copied().unwrap_or(0.0),
                );
            }
            for (row, &o) in matrix.chunks_exact(dim).zip(offsets) {
                let mut terms = row.iter().zip(column.iter()).map(|(m, a)| m * a);
                let first = terms.next().unwrap_or_default();
                let value = terms.fold(first, |sum, t| sum + t);
                if let (Some(re), Some(im)) = (re.get_mut(base | o), im.get_mut(base | o)) {
                    (*re, *im) = (value.re, value.im);
                }
            }
        }
        Ok(())
    }

    /// The conditional probability of One given nothing, its answer or its
    /// refusal as is: so a state with no normalized form (⟨ψ|ψ⟩ zero, NaN
    /// or infinite) is refused alike by both.
    fn probability_of_one(
        &self,
        state: &ReferenceState,
        site: usize,
    ) -> Result<f64, ReferenceError> {
        checks::probability_of_one(state.sites, site)?;
        self.conditional_probability_of_one(state, site, &[])
    }

    /// P(One) of `site` given `given`, with the accuracy the module doc
    /// states. It answers a condition whose probability rounds to 0 but is
    /// not zero.
    ///
    /// The current implementation reads the state in place, with no copy.
    /// It sums the squares of the amplitudes that agree with `given`, and of
    /// those among them where `site` is One
    /// ([`sums_of_squares`](ReferenceState::sums_of_squares)). It answers 0
    /// when every One amplitude is zero; otherwise it divides the two sums,
    /// each scaled when small (`ScaledSquaredNorm`), because a plain sum of
    /// squares below [`f64::MIN_POSITIVE`] keeps fewer bits.
    fn conditional_probability_of_one(
        &self,
        state: &ReferenceState,
        site: usize,
        given: &[(usize, bool)],
    ) -> Result<f64, ReferenceError> {
        checks::conditional_probability_of_one(state.sites, site, given)?;
        let condition = Condition::new(given);
        let sums = state.sums_of_squares(condition, site);
        let condition_weight =
            ScaledSquaredNorm::new(sums.condition, state.amplitudes_where(condition));
        if !condition_weight.is_positive() || !state.norm().is_finite() {
            return Err(Refusal::ZeroProbabilityOutcome.into());
        }
        // Answering 0 here avoids `ratio`'s 0 · ∞ under a tiny scale, and a
        // second pass over the One amplitudes, common when sampling.
        if sums.every_one_is_zero {
            return Ok(0.0);
        }
        // Past the shortcut, `site` is not in the condition or is wanted
        // One, as `and` requires: wanted Zero, no agreeing basis state has
        // `site` One, and the shortcut has returned.
        let one = condition.and(site, true);
        let one_weight = ScaledSquaredNorm::new(sums.one, state.amplitudes_where(one));
        let probability = one_weight.ratio(condition_weight);
        // A finite ⟨ψ|ψ⟩ bounds both sums, so the ratio is finite.
        debug_assert!(
            probability.is_finite(),
            "a finite norm gives a finite answer"
        );
        Ok(probability)
    }

    /// Projects `site` on its outcome, keeping ⟨ψ|ψ⟩ up to rounding on a
    /// state of moderate scale, and returns the outcome's probability.
    ///
    /// The current implementation computes the probability as the kept
    /// amplitudes' squared norm over the whole state's, each scaled when
    /// small, then zeroes the others and divides the kept ones by the root
    /// of the scaled sums' unclamped ratio
    /// ([`root_of_ratio`](ScaledSquaredNorm::root_of_ratio)), not by the
    /// root of the clamped probability, which keeps fewer bits below
    /// [`f64::MIN_POSITIVE`].
    fn project(
        &self,
        state: &mut ReferenceState,
        site: usize,
        one: bool,
    ) -> Result<f64, ReferenceError> {
        checks::project(state.sites, site)?;
        let kept = Condition::NONE.and(site, one);
        let kept_plain: f64 = state
            .matching_indices(kept)
            .map(|i| state.probability(i))
            .sum();
        let kept_weight = ScaledSquaredNorm::new(kept_plain, state.amplitudes_where(kept));
        let total = ScaledSquaredNorm::new(state.norm(), state.amplitudes_where(Condition::NONE));
        let p = kept_weight.ratio(total);
        if p.is_nan() || p <= 0.0 {
            return Err(Refusal::ZeroProbabilityOutcome.into());
        }
        let root = kept_weight.root_of_ratio(total);
        let (re, im) = state.amplitudes_mut();
        for (i, (re, im)) in re.iter_mut().zip(im.iter_mut()).enumerate() {
            if kept.holds_for(i) {
                *re /= root;
                *im /= root;
            } else {
                (*re, *im) = (0.0, 0.0);
            }
        }
        Ok(p)
    }

    fn fork(&self, state: &ReferenceState) -> Result<ReferenceState, ReferenceError> {
        let mut re = reserved(state.re.len())?;
        re.extend_from_slice(&state.re);
        let mut im = reserved(state.im.len())?;
        im.extend_from_slice(&state.im);
        Ok(ReferenceState {
            re,
            im,
            sites: state.sites,
            norm: state.norm.clone(),
        })
    }

    /// The current implementation draws by
    /// [`sampling::sample_by_conditionals`] from this engine's conditional
    /// probabilities, as other engines may.
    fn sample(
        &self,
        state: &ReferenceState,
        sites: &[usize],
        shots: usize,
        seed: u64,
    ) -> Result<Vec<bool>, ReferenceError> {
        checks::sample(state.sites, sites)?;
        sampling::sample_by_conditionals(sites, shots, seed, |site, given| {
            self.conditional_probability_of_one(state, site, given)
        })
    }

    /// The observable's value on the normalized state, with the accuracy
    /// the module doc states. It refuses a state whose ⟨ψ|ψ⟩ is zero or not
    /// finite, terms or no terms, and coefficients too large for the value
    /// to be computed in `f64`, as the trait states.
    ///
    /// The current implementation decides that as the projection does, by
    /// the state's squared norm, scaled when small. It then divides each
    /// Pauli term's ⟨ψ|P|ψ⟩ by ⟨ψ|ψ⟩, and adds the identity's coefficient
    /// undivided, since ⟨ψ|ψ⟩ / ⟨ψ|ψ⟩ is 1. It adds the coefficients times
    /// those values as a plain sum, with no compensation.
    fn expectation(
        &self,
        state: &ReferenceState,
        observable: &PauliSum,
    ) -> Result<Complex64, ReferenceError> {
        checks::expectation(state.sites, observable)?;
        let norm = state.norm();
        let whole = ScaledSquaredNorm::new(norm, state.amplitudes_where(Condition::NONE));
        if !whole.is_positive() || !norm.is_finite() {
            return Err(Refusal::ZeroProbabilityOutcome.into());
        }
        let mut value = observable.identity_coefficient();
        for term in observable.terms() {
            let (mut x, mut z) = (0usize, 0usize);
            for &(site, pauli) in term.factors() {
                let bit = 1 << site;
                match pauli {
                    Pauli::X => x |= bit,
                    Pauli::Y => (x, z) = (x | bit, z | bit),
                    Pauli::Z => z |= bit,
                }
            }
            value += term.coefficient() * (state.pauli_expectation(x, z) / norm);
        }
        checks::computed_expectation(value)?;
        Ok(value)
    }

    /// The state's chain, as the module doc states.
    ///
    /// The current implementation counts each cut's Schmidt rank from the
    /// singular values of the state's matrix at that cut.
    fn shape(&self, state: &ReferenceState) -> Result<MpsShape, ReferenceError> {
        let n = state.sites;
        let mut bonds = reserved(n.saturating_sub(1))?;
        for cut in 0..n.saturating_sub(1) {
            bonds.push(state.schmidt_rank(cut)?);
        }
        let mut sites = reserved(n)?;
        for site in 0..n {
            let left = site.checked_sub(1).and_then(|c| bonds.get(c).copied());
            let right = bonds.get(site).copied();
            let rank = 1 + usize::from(left.is_some()) + usize::from(right.is_some());
            let mut extents = reserved(rank)?;
            extents.extend(left.into_iter().chain([2]).chain(right));
            sites.push(extents);
        }
        Ok(MpsShape::new(sites)
            .expect("a chain of one or more qubit sites with Schmidt-rank bonds is a chain"))
    }

    /// ⟨ψ|ψ⟩, since the reference does not truncate.
    fn retained_weight(&self, state: &ReferenceState) -> Result<f64, ReferenceError> {
        Ok(state.norm())
    }
}

/// An empty vector with room for `len` items, or
/// [`ReferenceError::OutOfMemory`] naming the bytes asked for: the calls
/// reserve through it so that a failed allocation fails the call rather
/// than aborts the process.
fn reserved<T>(len: usize) -> Result<Vec<T>, ReferenceError> {
    let mut items = Vec::new();
    items
        .try_reserve_exact(len)
        .map_err(|_| ReferenceError::OutOfMemory {
            bytes: len.saturating_mul(size_of::<T>()),
        })?;
    Ok(items)
}

/// A condition on some sites' outcomes, as bits of a basis state's index:
/// a basis state agrees with it when its bits under `mask` equal `want`.
/// The conditional probability reads under a condition, and a projection
/// keeps the basis states that agree with its outcome.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Condition {
    /// The bits of the conditioned sites.
    mask: usize,
    /// The bits, among `mask`'s, of the sites wanted One.
    want: usize,
}

impl Condition {
    /// No condition: every basis state agrees.
    const NONE: Self = Self { mask: 0, want: 0 };

    /// The condition that each `(site, one)` of `given` sets.
    fn new(given: &[(usize, bool)]) -> Self {
        given.iter().fold(Self::NONE, |condition, &(site, one)| {
            condition.and(site, one)
        })
    }

    /// This condition, with `site` also wanted One when `one`, Zero
    /// otherwise. `site` must not be in the condition yet, or be already
    /// wanted as `one`, which leaves the condition unchanged: `and` never
    /// changes a site's wanted outcome.
    fn and(self, site: usize, one: bool) -> Self {
        let bit = 1 << site;
        debug_assert!(
            self.mask & bit == 0 || (self.want & bit != 0) == one,
            "`and` would change site {site}'s wanted outcome"
        );
        Self {
            mask: self.mask | bit,
            want: if one { self.want | bit } else { self.want },
        }
    }

    /// Whether basis state `index` agrees with this condition.
    fn holds_for(self, index: usize) -> bool {
        index & self.mask == self.want
    }
}

/// The two plain sums of squares whose ratio is P(One | a condition), from
/// [`ReferenceState::sums_of_squares`].
struct SumsOfSquares {
    /// Over the basis states that agree with the condition.
    condition: f64,
    /// Over those among them where the site is One.
    one: f64,
    /// Whether every amplitude in `one`'s sum is zero, for the
    /// conditional's shortcut to 0. It compares the
    /// amplitudes, not their squares, because a nonzero amplitude's square
    /// may round to 0, and P(One) is then small but not zero.
    every_one_is_zero: bool,
}

#[cfg(test)]
mod tests;
