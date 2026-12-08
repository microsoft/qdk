// Copyright (c) Microsoft Corporation.
// Licensed under the MIT License.

//! [`ExactReference`]: the [`MpsEngine`] every other engine is checked
//! against, a full state vector that never truncates.
//!
//! Its uses:
//!
//! - an engine's tests compare its answers with the reference's;
//! - this crate's tests check on it what the contract provides itself (the
//!   trait's default conditional probability, the layout of a Pauli's
//!   matrix), and its examples run on it;
//! - the tests of a method that runs on any engine (an MPS simulator) run
//!   on it where no other engine is available.
//!
//! It is for tests and small examples only, so it builds only with the
//! feature `conformance`.
//!
//! It holds all 2ⁿ amplitudes of a state, for up to
//! [`ExactReference::MAX_SITES`] sites, so its answers are exact up to
//! floating-point rounding. It reports the exact chain: the bond at each
//! cut is the state's numerical Schmidt rank there (the count of its
//! singular values above a small absolute tolerance, found by the
//! one-sided Jacobi method), or 1 when that rank is 0.
//!
//! It accepts a capacity whatever its bonds. Since it never truncates,
//! [`shape`](MpsEngine::shape) reports a state whose exact chain outgrows
//! its capacity; the caller checks.
//!
//! Its calls never abort the process when an allocation fails: each fails
//! instead, as [`ReferenceError::OutOfMemory`] states.
//!
//! Its arithmetic is its own, with no library beneath it. Its rules:
//!
//! - basis state `i` has site `k` as bit `k` of `i`, the order its dense
//!   vector is stored in; no engine call depends on it;
//! - its reads divide by ⟨ψ|ψ⟩, so they are of the normalized state.
//!   `apply` accepts a matrix within [`UNITARITY_TOLERANCE`] of unitary,
//!   which may change the norm by as much, and such changes add up gate by
//!   gate. The identity's coefficient of an observable is added
//!   undivided;
//! - its sums of squared amplitudes keep the accuracy of a plain sum of
//!   their squares, about n units in the last place for n squares, however
//!   far below [`f64::MIN_POSITIVE`] (about 2.2·10⁻³⁰⁸) the squares fall: a
//!   sum below 2⁻¹⁰⁰¹ is taken again over the amplitudes divided by a power
//!   of two (`scaled_squared_norm.rs`, which states the promises). So,
//!   given a condition or an outcome of any probability above zero,
//!   P(One), a conditional probability and a projection's probability are
//!   accurate to about 2n units while they are at least `MIN_POSITIVE`;
//!   below, they have the absolute accuracy of an `f64`, and a projection
//!   whose probability rounds to 0 is refused, as zero. A projection keeps
//!   ⟨ψ|ψ⟩ up to rounding on a state whose ⟨ψ|ψ⟩ is about 1, as every
//!   state its calls build;
//! - its expectation's accuracy is absolute: each term's
//!   ⟨ψ|P|ψ⟩ / ⟨ψ|ψ⟩ is within about n·ε of its exact value, for n basis
//!   states and ε = [`f64::EPSILON`], not within n units of its own last
//!   place. ⟨ψ|P|ψ⟩ is a signed sum bounded by ⟨ψ|ψ⟩, so a small value may
//!   lose all its bits.
//!
//! [`UNITARITY_TOLERANCE`]: crate::checks::UNITARITY_TOLERANCE

use crate::sampling::{self, TooManyValues};
use crate::{MpsEngine, MpsEngineError, MpsShape, Pauli, PauliSum, Refusal, checks};
use num_complex::Complex64;
use overflow_safe_sum::OverflowSafeSum;
use scaled_squared_norm::ScaledSquaredNorm;
use singular_values::singular_values;
use std::sync::OnceLock;

mod overflow_safe_sum;
mod scaled_squared_norm;
mod singular_values;

/// The dimension of a two-site gate, the largest
/// [`checks::apply`] accepts: `apply` holds a gate's local amplitudes in
/// arrays of this length.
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
    /// ⟨ψ|ψ⟩, once a read has computed it, until the amplitudes change:
    /// reads one after another, such as the conditional probabilities of
    /// a sample, then scan the state for it once rather than each time.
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

    /// The state with these amplitudes, basis state `i` with site `k` as
    /// bit `k`. It is for tests that need a state the reference's own calls
    /// do not reach but other engines do, such as a truncated chain; the
    /// reference's answers on it are its contract too. Like `prepare`, it
    /// holds at most [`ExactReference::MAX_SITES`] sites, which the
    /// conditional's scaled sums rely on. With finite amplitudes, its
    /// ⟨ψ|ψ⟩ is at most 1 + 16·ε, for ε = [`f64::EPSILON`]: every state the
    /// reference's calls build has a norm of about 1 (`prepare` gives 1;
    /// gates keep it within `apply`'s unitarity tolerance and rounding, for
    /// as long as `ScaledSquaredNorm::root_of_ratio` says; `project` keeps
    /// it), and a smaller norm models a state with tiny parts. The reads
    /// are not made for norms near `f64::MAX`, where products of amplitudes
    /// overflow. A NaN or infinite amplitude models a broken state, such as
    /// an engine's whose arithmetic failed.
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

    /// The probability of basis state `i`, `re² + im²`.
    fn probability(&self, i: usize) -> f64 {
        let (r, m) = (
            self.re.get(i).copied().unwrap_or(0.0),
            self.im.get(i).copied().unwrap_or(0.0),
        );
        r * r + m * m
    }

    /// ⟨ψ|ψ⟩, the sum of [`probability`](Self::probability) over the basis
    /// states: computed at the first read, and kept until the amplitudes
    /// change. It adds them in increasing index order, as the conditional
    /// probability's sums do. P(One) relies on that order to take it as
    /// its condition's sum, bit for bit; the conditional, for a finite
    /// ⟨ψ|ψ⟩ to bound its sums.
    fn norm(&self) -> f64 {
        *self
            .norm
            .get_or_init(|| (0..self.re.len()).map(|i| self.probability(i)).sum())
    }

    /// The real and imaginary parts of the amplitudes, to change. The kept
    /// norm is dropped, since the change may move it.
    fn amplitudes_mut(&mut self) -> (&mut [f64], &mut [f64]) {
        self.norm.take();
        (&mut self.re, &mut self.im)
    }

    /// The basis states that agree with `want` on the bits of `mask`, in
    /// increasing order: `want` with each subset of the other bits of the
    /// state's indices. So a condition on k sites visits 2ⁿ⁻ᵏ basis states,
    /// not all 2ⁿ. `want` has bits of `mask` only: a bit outside it would
    /// be set in every index visited, so the walk would visit states that
    /// do not agree. Each next subset is `(subset − free) & free`: the
    /// subtraction borrows through the bits outside `free`, so it counts
    /// up in the free bits alone, and the walk ends when it wraps to 0.
    fn matching_indices(&self, mask: usize, want: usize) -> impl Iterator<Item = usize> + Clone {
        debug_assert_eq!(want & !mask, 0, "`want` has a bit outside `mask`");
        let free = (self.re.len() - 1) & !mask;
        std::iter::successors(Some(0), move |&subset: &usize| {
            let next = subset.wrapping_sub(free) & free;
            (next != 0).then_some(next)
        })
        .map(move |subset| want | subset)
    }

    /// The basis states where the site of `bit` is One, in increasing
    /// order, as runs of their real and imaginary parts: each run is the
    /// upper half of a block of 2·`bit` basis states. It is
    /// [`matching_indices`](Self::matching_indices)`(bit, bit)` as
    /// contiguous slices, so that P(One), which reads half the state, steps
    /// through memory with no index arithmetic or bounds check per basis
    /// state.
    fn runs_where_one(&self, bit: usize) -> impl Iterator<Item = (&[f64], &[f64])> {
        fn upper_halves(parts: &[f64], bit: usize) -> impl Iterator<Item = &[f64]> {
            parts
                .chunks_exact(2 * bit)
                .map(move |block| block.split_at(bit).1)
        }
        upper_halves(&self.re, bit).zip(upper_halves(&self.im, bit))
    }

    /// The squared norm of the basis states that agree with `want` on the
    /// bits of `mask`, the condition, and the probability that `site` is
    /// One among them: the ratio of their two sums of squares, each scaled
    /// when small ([`ScaledSquaredNorm`]), at most 1. Both reads of P(One)
    /// take it, so they answer alike: `probability_of_one` with no
    /// condition, `conditional_probability_of_one` with its `given`.
    fn condition_and_probability_of_one(
        &self,
        mask: usize,
        want: usize,
        site: usize,
    ) -> (ScaledSquaredNorm, f64) {
        let bit = 1 << site;
        let (selected, ones, every_one_is_zero) = if mask == 0 {
            // With no condition, the condition's sum is ⟨ψ|ψ⟩, which is
            // kept: only the basis states where `site` is One are visited,
            // half the state. ⟨ψ|ψ⟩ adds the same squares in the same
            // order, so the answer is the same, bit for bit.
            let (mut ones, mut every_one_is_zero) = (0.0, true);
            for (re, im) in self.runs_where_one(bit) {
                for (&re, &im) in re.iter().zip(im) {
                    let amplitude = Complex64::new(re, im);
                    ones += amplitude.norm_sqr();
                    every_one_is_zero &= amplitude == Complex64::ZERO;
                }
            }
            (self.norm(), ones, every_one_is_zero)
        } else {
            let (mut selected, mut ones, mut every_one_is_zero) = (0.0, 0.0, true);
            for i in self.matching_indices(mask, want) {
                let p = self.probability(i);
                selected += p;
                if i & bit != 0 {
                    ones += p;
                    every_one_is_zero &= self.amplitude(i) == Complex64::ZERO;
                }
            }
            (selected, ones, every_one_is_zero)
        };
        let amplitude = |i| self.amplitude(i);
        let selected_amplitudes = self.matching_indices(mask, want).map(amplitude);
        let selected = ScaledSquaredNorm::new(selected, selected_amplitudes);
        // A `site` whose One has no amplitude, common when sampling, is
        // answered 0 from the flag, with no second pass over the One
        // amplitudes to look for a scale. That answer also avoids 0 · ∞
        // when `selected`'s scale is 2⁻¹⁰²⁴ or less (such as 2⁻¹⁰⁷⁴), whose
        // inverse overflows. A NaN amplitude makes `selected` NaN, which
        // both callers refuse or answer as NaN, whatever the flag.
        if every_one_is_zero {
            return (selected, 0.0);
        }
        // Past the flag, `site` is free in the condition or wanted One, so
        // the basis states where it is One are those that agree with
        // `want | bit` on `mask | bit`.
        let ones_amplitudes = self.matching_indices(mask | bit, want | bit).map(amplitude);
        let ones = ScaledSquaredNorm::new(ones, ones_amplitudes);
        let probability = ones.ratio(selected);
        (selected, probability)
    }

    /// ⟨ψ|P|ψ⟩ for the Pauli string with X on the sites of `x` and Z on
    /// those of `z` (Y on both): P|i⟩ = i^#Y · (−1)^|i ∧ z| · |i ⊕ x⟩, from
    /// Y|b⟩ = i(−1)^b|1−b⟩. Only the real part is returned: P is
    /// Hermitian, so the imaginary part is rounding. It reads the
    /// amplitudes through `amplitude`, so that the expectation can read
    /// them divided by the scale of a small ⟨ψ|ψ⟩, with the plain read's
    /// loop unchanged.
    fn pauli_expectation(&self, x: usize, z: usize, amplitude: impl Fn(usize) -> Complex64) -> f64 {
        let (mut re, mut im) = (0.0, 0.0);
        for i in 0..self.re.len() {
            let (a, b) = (amplitude(i), amplitude(i ^ x));
            // conj(ψ_{i⊕x})·ψ_i, signed by the Z part.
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

    /// The rank of the state as a matrix with sites 0..=cut as rows and
    /// the rest as columns, or 1 when it is 0: the bond an exact chain
    /// needs at that cut. It counts the matrix's [`singular_values()`] above
    /// `ZERO`: the numerical rank at that absolute tolerance, which suits a
    /// state whose norm is 1 up to the drift `apply` allows. Fails with
    /// [`ReferenceError::OutOfMemory`] when the allocator cannot give the
    /// matrix or the steps of its singular values.
    fn schmidt_rank(&self, cut: usize) -> Result<usize, ReferenceError> {
        const ZERO: f64 = 1e-10;
        let rank = singular_values(self.cut_vectors(cut)?)?
            .into_iter()
            .filter(|&value| value > ZERO)
            .count();
        Ok(rank.max(1))
    }

    /// The state as a matrix with sites 0..=cut as rows and the rest as
    /// columns, given as the vectors of its smaller side: its rows when it
    /// has no more rows than columns, else its columns. The matrix has no
    /// more singular values than such vectors, so [`singular_values()`]
    /// triangularizes the fewest. Its 2ⁿ entries are as many as the
    /// state's amplitudes, so it fails with [`ReferenceError::OutOfMemory`]
    /// when the allocator cannot give them.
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
/// it holds, memory the machine could not give, or a sample that does not
/// fit in memory.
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
    /// An allocation the machine's memory could not give: a failure of
    /// the machine, not a refusal, since the same call succeeds where more
    /// memory is free.
    ///
    /// The reference's memory promise: every call of its [`MpsEngine`]
    /// implementation reserves each vector it makes fallibly. When an
    /// allocation fails, the call fails with this error, or gives its
    /// unfailed answer by a path that allocates nothing; a
    /// [`sample`](MpsEngine::sample) fails with
    /// [`TooManyValues`](Self::TooManyValues) instead when the failed
    /// allocation is the shared sampler's
    /// ([`sample_by_conditionals`](crate::sampling::sample_by_conditionals)).
    /// A failed allocation never aborts the process. The calls that
    /// allocate are:
    /// - [`prepare`](MpsEngine::prepare) and [`fork`](MpsEngine::fork):
    ///   the amplitudes;
    /// - [`shape`](MpsEngine::shape): the state's matrix at each cut, the
    ///   steps of its singular values, and the chain;
    /// - `sample`: the shared sampler's values, a shot's earlier outcomes,
    ///   and its tree of the prefixes drawn;
    /// - `sample` and `conditional_probability_of_one`, given a long list
    ///   of sites: the set that checks it for repeated sites, which, when
    ///   denied, gives way to comparing pairs.
    ///
    /// The others allocate nothing. The promise covers the engine's calls
    /// alone: [`ReferenceState`]'s `Clone`, like any `Vec`'s, aborts when
    /// its allocation fails, and `fork` is its fallible copy.
    #[error("the memory could not hold a reservation of {bytes} bytes")]
    OutOfMemory {
        /// The size of the reservation that failed.
        bytes: usize,
    },
    /// A sample that does not fit in memory.
    #[error(transparent)]
    TooManyValues(#[from] TooManyValues),
}

impl MpsEngineError for ReferenceError {
    fn refusal(&self) -> Option<&Refusal> {
        match self {
            Self::Refused(refusal) => Some(refusal),
            Self::ChainTooLong { .. } | Self::OutOfMemory { .. } | Self::TooManyValues(_) => None,
        }
    }
}

impl MpsEngine for ExactReference {
    type State = ReferenceState;
    type Error = ReferenceError;

    /// Beyond the contract's refusals, fails with
    /// [`ReferenceError::ChainTooLong`] past
    /// [`ExactReference::MAX_SITES`] sites, and with
    /// [`ReferenceError::OutOfMemory`] when the allocator cannot give the
    /// 2ⁿ amplitudes.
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

    /// Applies the gate to each group of basis states that differ only on
    /// its sites, with the group's amplitudes held on the stack, so it
    /// allocates nothing.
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

    /// Reads P(One) from the sums the conditional reads, given nothing:
    /// ⟨ψ|ψ⟩ and the squared norm of the basis states where `site` is One,
    /// each scaled when small, so it has the accuracy the module doc
    /// states. It answers NaN on a state of no norm, all zero or with a NaN
    /// amplitude.
    fn probability_of_one(
        &self,
        state: &ReferenceState,
        site: usize,
    ) -> Result<f64, ReferenceError> {
        checks::probability_of_one(state.sites, site)?;
        let (whole, probability) = state.condition_and_probability_of_one(0, 0, site);
        // A state of no norm, all zero or NaN, has no probability: NaN, as
        // ⟨ψ|Π₁|ψ⟩ / ⟨ψ|ψ⟩ reads there, which the trait's default refuses.
        Ok(if whole.is_positive() {
            probability
        } else {
            f64::NAN
        })
    }

    /// Sums the probabilities of the basis states that agree with `given`,
    /// and of those among them where `site` is One, as a marginal with
    /// projected modes contracts them: no copy. It visits only those basis
    /// states, 2ⁿ⁻ᵏ for k sites in `given`, and answers the ratio of the
    /// two sums. It reads ⟨ψ|ψ⟩ to refuse one that is NaN or infinite, and
    /// as the first sum when `given` is empty; that is computed at the
    /// first read and kept until the amplitudes change, so the
    /// conditionals of a sample do not rescan the whole state. Each sum is
    /// scaled when small, so the answer has the accuracy the module doc
    /// states. It is at most 1: where rounding puts the ratio above 1, it
    /// is 1.
    ///
    /// It refuses a `given` only when no amplitude that agrees with it is
    /// nonzero, or when ⟨ψ|ψ⟩ is NaN or infinite, as a NaN or infinite
    /// amplitude makes it. Then some of its sums may be NaN or infinite, so
    /// it refuses every `given` rather than answer some wrongly. On a state
    /// whose ⟨ψ|ψ⟩ is finite, it answers a `given` of any probability above
    /// zero, even one that rounds to 0 as an `f64`. The trait's default
    /// refuses such a `given` when one of its steps' probabilities rounds to
    /// 0.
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
        let (selected, probability) = state.condition_and_probability_of_one(mask, want, site);
        let given_is_possible = selected.is_positive() && state.norm().is_finite();
        if given_is_possible {
            // `selected` and `ones` add the squares that ⟨ψ|ψ⟩ adds, in its
            // increasing index order, and rounded addition is monotone, so a
            // finite ⟨ψ|ψ⟩ bounds both: their ratio is no NaN, and `ratio`
            // keeps it at most 1.
            debug_assert!(
                probability.is_finite(),
                "a finite norm gives a finite answer"
            );
            Ok(probability)
        } else {
            Err(Refusal::ZeroProbabilityOutcome.into())
        }
    }

    /// Computes `p` as the kept amplitudes' weight over the whole state's,
    /// each scaled when small, so `p` has the accuracy the module doc
    /// states, and refuses a `p` that is NaN or rounds to 0, as zero. It
    /// divides the kept amplitudes by the root of that ratio, before its
    /// clamp, so it keeps ⟨ψ|ψ⟩ up to rounding on a state whose ⟨ψ|ψ⟩ is
    /// about 1, as every state its calls build, or a normal weight below 1,
    /// as a truncated chain leaves. A state of subnormal norm, which only
    /// tests build, gets no such promise: its kept weight may be lost or
    /// grow. The `p` it returns is at most 1: where rounding puts the ratio
    /// above 1, it is 1.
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

    /// Fails with [`ReferenceError::OutOfMemory`] when the allocator cannot
    /// give the copy's amplitudes.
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

    /// Draws by [`sampling::sample_by_conditionals`] from this engine's
    /// conditional probabilities; fails with
    /// [`ReferenceError::TooManyValues`] when the sample does not fit in
    /// memory. It passes on the conditionals' refusals, of a state whose
    /// amplitudes are all zero or whose ⟨ψ|ψ⟩ is NaN or infinite. On a
    /// state whose ⟨ψ|ψ⟩ is finite and whose amplitudes are not all zero it
    /// refuses nothing: the sampler never draws a value of probability
    /// zero, so each condition it asks for agrees with a nonzero amplitude,
    /// and a condition of probability that rounds to 0 is answered.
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

    /// Divides each Pauli term's ⟨ψ|P|ψ⟩ by ⟨ψ|ψ⟩, and adds the identity's
    /// coefficient undivided, since ⟨ψ|ψ⟩ / ⟨ψ|ψ⟩ is 1. The real and
    /// imaginary parts are summed apart, each over the identity's
    /// coefficient and the terms' values (a coefficient times its
    /// ⟨ψ|P|ψ⟩ / ⟨ψ|ψ⟩).
    ///
    /// Each value has the absolute accuracy the module doc states, about
    /// n·ε for n basis states. Where ⟨ψ|ψ⟩ is below `SMALL` (2⁻¹⁰⁰¹), it
    /// and each ⟨ψ|P|ψ⟩ are read from the amplitudes divided by ⟨ψ|ψ⟩'s
    /// scale, a power of two: the value is then, bit for bit, that of the
    /// state times 1/scale, whose ⟨ψ|ψ⟩ is at least 1.
    ///
    /// Up to rounding, the answer is infinite only when the expectation's
    /// exact value is past [`f64::MAX`]: large values that cancel give
    /// their finite sum, and the small values beside them are kept, to the
    /// rounding of a floating-point sum. While no value of a part is large,
    /// above 2⁹⁵⁹ on a 64-bit target, that part is bit for bit the plain
    /// left-to-right sum. Otherwise the large values are summed apart,
    /// scaled by an exact power of two, as Blue's algorithm does.
    fn expectation(
        &self,
        state: &ReferenceState,
        observable: &PauliSum,
    ) -> Result<Complex64, ReferenceError> {
        checks::expectation(state.sites, observable)?;
        // Each ⟨ψ|P|ψ⟩ and ⟨ψ|ψ⟩ are read in the same scale: plain, or, for
        // a ⟨ψ|ψ⟩ below `SMALL`, from the amplitudes divided by its scale, a
        // power of two, exactly, so that their quotient is unscaled.
        let amplitudes = (0..state.re.len()).map(|i| state.amplitude(i));
        let whole = ScaledSquaredNorm::new(state.norm(), amplitudes);
        let norm = whole.scaled();
        let identity = observable.identity_coefficient();
        let (mut re, mut im) = (OverflowSafeSum::new(), OverflowSafeSum::new());
        re.add(identity.re);
        im.add(identity.im);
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
            let pauli = match whole.scale() {
                None => state.pauli_expectation(x, z, |i| state.amplitude(i)),
                Some(scale) => state.pauli_expectation(x, z, |i| state.amplitude(i) / scale),
            };
            let value = pauli / norm;
            re.add_product(term.coefficient().re, value);
            im.add_product(term.coefficient().im, value);
        }
        Ok(Complex64::new(re.total(), im.total()))
    }

    /// Counts each cut's Schmidt rank on the state's matrix at that cut.
    /// Fails with [`ReferenceError::OutOfMemory`] when the allocator cannot
    /// give such a matrix, the steps of its singular values, or the chain.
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

    /// ⟨ψ|ψ⟩: the reference holds the weight as the norm, since it never
    /// truncates and its projection keeps a norm of about 1 up to
    /// rounding. On every state its calls reach, that is 1 up to rounding
    /// and the drift the unitarity tolerance of `apply` allows.
    fn retained_weight(&self, state: &ReferenceState) -> Result<f64, ReferenceError> {
        Ok(state.norm())
    }
}

/// An empty vector with room for exactly `len` items, or
/// [`ReferenceError::OutOfMemory`], naming the bytes asked for, when the
/// allocator cannot give them. It exists so that the reference's calls fail
/// as their contract says where a `vec!`, a `clone` or a `collect` would
/// abort the process: every vector whose length grows with the state is
/// reserved through it, and so are the chain's lists in
/// [`shape`](MpsEngine::shape), so that a test can deny any allocation of
/// a call. A length too large to count in bytes names `usize::MAX`.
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
