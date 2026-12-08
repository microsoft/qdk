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
//! alone, which grows modestly with the number of sites, on states of
//! moderate scale (⟨ψ|ψ⟩ near 1). Small probabilities keep that accuracy.
//! An expectation's error is relative to ⟨ψ|ψ⟩, not to its value, since it
//! is a signed sum.
//!
//! Its chain is the exact one: the bond at each cut is the state's
//! numerical Schmidt rank there (its singular values above a small absolute
//! tolerance), or 1 when that rank is 0. The capacity does not bound its
//! bonds, so [`shape`](MpsEngine::shape) may report a chain larger than
//! the capacity; the caller checks.
//!
//! Its calls report a failed allocation as [`ReferenceError::OutOfMemory`]
//! rather than abort the process.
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

/// The dimension of a two-site gate, the largest [`checks::apply`]
/// accepts.
const LARGEST_GATE_DIMENSION: usize = 4;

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

    /// The state with these amplitudes, for tests that need a state the
    /// reference's calls do not build, such as a truncated chain or a broken
    /// one.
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
            !finite || norm <= 1.0 + 16.0 * f64::EPSILON,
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

    /// The basis states that agree with `want` on the bits of `mask`, in
    /// increasing order, for the conditional's sums, so that a condition
    /// visits only the basis states that agree with it. The walk counts
    /// through the subsets of the bits outside `mask`, each added to
    /// `want`.
    fn matching_indices(&self, mask: usize, want: usize) -> impl Iterator<Item = usize> + Clone {
        debug_assert_eq!(want & !mask, 0, "`want` has a bit outside `mask`");
        let free = (self.re.len() - 1) & !mask;
        // `(subset − free) & free` counts up in the free bits alone.
        std::iter::successors(Some(0), move |&subset: &usize| {
            let next = subset.wrapping_sub(free) & free;
            (next != 0).then_some(next)
        })
        .map(move |subset| want | subset)
    }

    /// The basis states where the site whose mask is `bit` (1 shifted left
    /// by the site) is One, in increasing order, as runs of their real and
    /// imaginary parts, for P(One)'s pass over half the state. Each run is
    /// the upper half of a block of 2·`bit` basis states, so the pass steps
    /// through memory with no index arithmetic per basis state.
    fn runs_where_one(&self, bit: usize) -> impl Iterator<Item = (&[f64], &[f64])> {
        fn upper_halves(parts: &[f64], bit: usize) -> impl Iterator<Item = &[f64]> {
            parts
                .chunks_exact(2 * bit)
                .map(move |block| block.split_at(bit).1)
        }
        upper_halves(&self.re, bit).zip(upper_halves(&self.im, bit))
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

    /// The bond an exact chain needs at `cut`: the state's numerical
    /// Schmidt rank there, or 1 when it is 0.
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
    /// the same call may succeed with more memory free. The engine's calls
    /// report it rather than abort the process. [`ReferenceState`]'s
    /// `Clone` does abort, as any `Vec`'s; [`fork`](MpsEngine::fork) is its
    /// fallible copy.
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

    /// The conditional probability of One given nothing, or NaN on a state
    /// with no probability (⟨ψ|ψ⟩ zero, NaN or infinite).
    fn probability_of_one(
        &self,
        state: &ReferenceState,
        site: usize,
    ) -> Result<f64, ReferenceError> {
        checks::probability_of_one(state.sites, site)?;
        match self.conditional_probability_of_one(state, site, &[]) {
            Err(ReferenceError::Refused(Refusal::ZeroProbabilityOutcome)) => Ok(f64::NAN),
            answer => answer,
        }
    }

    /// P(One) of `site` given `given`, with the accuracy the module doc
    /// states. Unlike the trait's default, it answers a condition whose
    /// probability rounds to 0.
    ///
    /// The current implementation reads the state in place, with no copy.
    /// It sums the squares of the amplitudes that agree with `given`, and of
    /// those among them where `site` is One, visiting only the basis states
    /// that agree. It then divides the two sums, each scaled when small
    /// (`ScaledSquaredNorm`), because a plain sum of squares below
    /// `MIN_POSITIVE` keeps fewer bits.
    fn conditional_probability_of_one(
        &self,
        state: &ReferenceState,
        site: usize,
        given: &[(usize, bool)],
    ) -> Result<f64, ReferenceError> {
        checks::conditional_probability_of_one(state.sites, site, given)?;
        let (mut mask, mut want) = (0usize, 0usize);
        for &(at, one) in given {
            let b = 1 << at;
            mask |= b;
            if one {
                want |= b;
            }
        }
        let bit = 1 << site;
        let (selected, ones, every_one_is_zero) = if mask == 0 {
            // The condition's sum is the kept ⟨ψ|ψ⟩, which adds the same
            // squares in the same order as the path below.
            let (mut ones, mut every_one_is_zero) = (0.0, true);
            for (re, im) in state.runs_where_one(bit) {
                for (&re, &im) in re.iter().zip(im) {
                    let amplitude = Complex64::new(re, im);
                    ones += amplitude.norm_sqr();
                    every_one_is_zero &= amplitude == Complex64::ZERO;
                }
            }
            (state.norm(), ones, every_one_is_zero)
        } else {
            let (mut selected, mut ones, mut every_one_is_zero) = (0.0, 0.0, true);
            for i in state.matching_indices(mask, want) {
                let p = state.probability(i);
                selected += p;
                if i & bit != 0 {
                    ones += p;
                    every_one_is_zero &= state.amplitude(i) == Complex64::ZERO;
                }
            }
            (selected, ones, every_one_is_zero)
        };
        let amplitude = |i| state.amplitude(i);
        let selected_amplitudes = state.matching_indices(mask, want).map(amplitude);
        let selected = ScaledSquaredNorm::new(selected, selected_amplitudes);
        if !selected.is_positive() || !state.norm().is_finite() {
            return Err(Refusal::ZeroProbabilityOutcome.into());
        }
        // Answering 0 here avoids `ratio`'s 0 · ∞ under a tiny scale, and a
        // second pass over the One amplitudes, common when sampling.
        if every_one_is_zero {
            return Ok(0.0);
        }
        // `site` is free in the condition or wanted One.
        let ones_amplitudes = state
            .matching_indices(mask | bit, want | bit)
            .map(amplitude);
        let probability = ScaledSquaredNorm::new(ones, ones_amplitudes).ratio(selected);
        // A finite ⟨ψ|ψ⟩ bounds `selected` and `ones`, so it is no NaN.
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
    /// of that ratio. It takes the root from the scaled sums, not from the
    /// probability, because the probability's root keeps fewer bits below
    /// `MIN_POSITIVE`.
    fn project(
        &self,
        state: &mut ReferenceState,
        site: usize,
        one: bool,
    ) -> Result<f64, ReferenceError> {
        checks::project(state.sites, site)?;
        let bit = 1 << site;
        let kept = |i: &usize| (i & bit != 0) == one;
        let amplitude = |i| state.amplitude(i);
        let kept_plain: f64 = (0..state.re.len())
            .filter(kept)
            .map(|i| state.probability(i))
            .sum();
        let kept_weight =
            ScaledSquaredNorm::new(kept_plain, (0..state.re.len()).filter(kept).map(amplitude));
        let total = ScaledSquaredNorm::new(state.norm(), (0..state.re.len()).map(amplitude));
        let p = kept_weight.ratio(total);
        if p.is_nan() || p <= 0.0 {
            return Err(Refusal::ZeroProbabilityOutcome.into());
        }
        let root = kept_weight.root_of_ratio(total);
        let (re, im) = state.amplitudes_mut();
        for (i, (re, im)) in re.iter_mut().zip(im.iter_mut()).enumerate() {
            if kept(&i) {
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
    /// the module doc states.
    ///
    /// The current implementation divides each Pauli term's ⟨ψ|P|ψ⟩ by
    /// ⟨ψ|ψ⟩, and adds the identity's coefficient undivided, since
    /// ⟨ψ|ψ⟩ / ⟨ψ|ψ⟩ is 1. It adds the coefficients times those values as a
    /// plain sum, with no compensation.
    fn expectation(
        &self,
        state: &ReferenceState,
        observable: &PauliSum,
    ) -> Result<Complex64, ReferenceError> {
        checks::expectation(state.sites, observable)?;
        let norm = state.norm();
        Ok(observable
            .terms()
            .iter()
            .fold(observable.identity_coefficient(), |sum, term| {
                let (mut x, mut z) = (0usize, 0usize);
                for &(site, pauli) in term.factors() {
                    let bit = 1 << site;
                    match pauli {
                        Pauli::X => x |= bit,
                        Pauli::Y => (x, z) = (x | bit, z | bit),
                        Pauli::Z => z |= bit,
                    }
                }
                sum + term.coefficient() * (state.pauli_expectation(x, z) / norm)
            }))
    }

    /// The exact chain, as the module doc states.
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

#[cfg(test)]
mod tests;
