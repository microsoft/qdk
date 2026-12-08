// Copyright (c) Microsoft Corporation.
// Licensed under the MIT License.

//! [`HostSite`]: a site's elements copied to the host, its pending gate
//! applied. Every computation the engine makes on the host works on it:
//! the reads of a measurement ([`measurement`](super::measurement)), an
//! observable's expectation ([`expectation`](super::expectation)), and the
//! sites an MPO multiplies ([`mpo`](super::mpo)).
//!
//! The elements follow the [algebra's layout](crate::site_algebra):
//! `T[a, s, b]`, for the left bond's index `a`, the qubit's value `s` and
//! the right bond's index `b`, is at `a + left·(s + 2b)`. So they come in
//! runs of `left` elements, one run per value and right index, the values
//! alternating. With `left = 3` and `right = 2`:
//!
//! ```text
//!   position   0  1  2 | 3  4  5 | 6  7  8 | 9 10 11
//!   a          0  1  2 | 0  1  2 | 0  1  2 | 0  1  2
//!   (s, b)      (0, 0) |  (1, 0) |  (0, 1) |  (1, 1)
//! ```
//!
//! A value's weight sums the runs of that value. A gate mixes each element
//! with the one a run away, which differs only in the qubit's value.

use super::{CanonicalMpsEngine, CanonicalMpsError, chain::Chain};
use crate::scaling::{largest_part, power_of_two_at_most};
use crate::site_algebra::SiteAlgebra;
use dense_linalg::{norm_divided_by, squared_norm};
use num_complex::Complex64;
use std::borrow::Cow;

/// A site's elements on the host, in the layout of this module's header.
/// Where the algebra keeps the tensor on the host, they are borrowed from
/// it, until a gate or a projection changes them.
#[derive(Clone)]
pub(super) struct HostSite<'t> {
    /// The left bond's extent.
    pub(super) left: usize,
    /// The right bond's extent.
    pub(super) right: usize,
    /// The elements, `left·2·right` of them, in the header's layout.
    pub(super) elements: Cow<'t, [Complex64]>,
}

/// A weight, `scaled · scale²`, which keeps its digits where the plain sum
/// of squares would lose them. A square below 2⁻¹⁰²² is subnormal and
/// keeps fewer bits, down to none: the weight of an element
/// `(1 + i)·0.707·2⁻⁵³⁷`, `0.9997·2⁻¹⁰⁷⁴`, rounds to 0 from its real and
/// imaginary parts' squares. A measurement reads a value's probability as
/// a quotient of such weights, so it needs each to rounding relative to
/// itself, however small, as LAPACK's `zlassq` keeps a sum of squares with
/// its scale.
#[derive(Clone, Copy, Debug)]
pub(super) struct ScaledWeight {
    /// The sum of the squares of the elements, each divided by `scale`.
    pub(super) scaled: f64,
    /// 1 when `scaled` is the plain sum, 0 when every element is 0 (below
    /// every other weight's scale), and otherwise 2^k, where 2^k ≤ the
    /// elements' largest real or imaginary part < 2^(k+1). It is infinite
    /// when an element is and none is NaN, and `scaled` is then NaN.
    pub(super) scale: f64,
}

/// The plain weight at and above which [`HostSite::weight_of`] keeps it:
/// 2⁻⁹⁶⁰, [`f64::MIN_POSITIVE`] times 2⁶². There, the squares that round
/// below `MIN_POSITIVE` cost less than one rounding. Each is off by at most
/// half the smallest `f64`, 2⁻¹⁰⁷⁵, so re² + im² by at most 2⁻¹⁰⁷⁴. A
/// site's elements, 16 bytes each, number below 2⁶⁰, so they are off by
/// less than 2⁻¹⁰¹⁴, which is 2⁻⁵⁴ of 2⁻⁹⁶⁰.
const SMALL_WEIGHT: f64 = f64::MIN_POSITIVE * 4_611_686_018_427_387_904.0;

/// The plain weight at and below which [`HostSite::weight_of`] keeps it:
/// half of [`f64::MAX`], so that two such weights add to a finite total.
const LARGE_WEIGHT: f64 = f64::MAX / 2.0;

impl HostSite<'_> {
    /// The weight of the qubit's `value` (0 or 1): the squared norm of the
    /// elements `T[·, value, ·]`.
    ///
    /// It is the plain sum of the squares, run by run, while that is from
    /// [`SMALL_WEIGHT`] to [`LARGE_WEIGHT`], or NaN. Otherwise it is the
    /// sum of the squares of the elements divided by a power of two, the
    /// scale, which brings the largest near 1 ([`ScaledWeight`]). Dividing
    /// by a power of two is exact, unless it takes an element below the
    /// normal range, whose square is then far below one rounding of the
    /// weight. The scaled squares neither overflow nor fall below the
    /// normal range, unless far below the largest. So, for finite
    /// elements, the weight keeps the accuracy of a plain sum at any
    /// scale. A read whose weights need no scale costs a comparison more.
    pub(super) fn weight_of(&self, value: usize) -> ScaledWeight {
        let plain: f64 = self.runs_of(value).map(squared_norm).sum();
        if (SMALL_WEIGHT..=LARGE_WEIGHT).contains(&plain) || plain.is_nan() {
            return ScaledWeight {
                scaled: plain,
                scale: 1.0,
            };
        }
        let largest = self.runs_of(value).map(largest_part).fold(0.0, f64::max);
        if largest == 0.0 {
            return ScaledWeight {
                scaled: 0.0,
                scale: 0.0,
            };
        }
        let scale = power_of_two_at_most(largest);
        let scaled = self
            .runs_of(value)
            .flatten()
            .map(|element| (element / scale).norm_sqr())
            .sum();
        ScaledWeight { scaled, scale }
    }

    /// The squared norm of all the elements.
    pub(super) fn weight(&self) -> f64 {
        squared_norm(&self.elements)
    }

    /// Applies the one-site gate `gate` (row-major) to the qubit: each pair
    /// of elements `T[a, 0, b]`, `T[a, 1, b]` becomes `gate` times the pair.
    pub(super) fn apply(&mut self, gate: &[Complex64; 4]) {
        let left = self.left;
        let elements = self.elements.to_mut();
        for right_index in 0..self.right {
            let zero_run_start = run_start(left, 0, right_index);
            let one_run_start = run_start(left, 1, right_index);
            for left_index in 0..left {
                let (zero_at, one_at) = (zero_run_start + left_index, one_run_start + left_index);
                let pair = (elements[zero_at], elements[one_at]);
                [elements[zero_at], elements[one_at]] = gate_times(gate, pair);
            }
        }
    }

    /// Keeps the elements of the qubit's `value`, not all zero, and divides
    /// the site by their norm.
    pub(super) fn project(&mut self, value: usize) {
        self.keep_only_value(value);
        self.normalise();
    }

    /// The runs of `left` elements `T[·, value, right_index]`, for each
    /// right index in order.
    fn runs_of(&self, value: usize) -> impl Iterator<Item = &[Complex64]> + '_ {
        (0..self.right).map(move |right_index| {
            let start = run_start(self.left, value, right_index);
            &self.elements[start..start + self.left]
        })
    }

    /// Keeps the elements `T[·, value, ·]` and sets the others to zero.
    fn keep_only_value(&mut self, value: usize) {
        let left = self.left;
        for (at, element) in self.elements.to_mut().iter_mut().enumerate() {
            if value_at(left, at) != value {
                *element = Complex64::ZERO;
            }
        }
    }

    /// Divides the elements, finite and not all zero, by their norm. Each
    /// is first divided by a power of two, the scale, which brings the
    /// largest real or imaginary part to [1, 2): exactly, unless that takes
    /// an element below the normal range, far below the norm. So the norm
    /// neither overflows nor underflows, as it would from the elements' own
    /// squares beyond about 2^±511.
    fn normalise(&mut self) {
        let elements = self.elements.to_mut();
        let scale = power_of_two_at_most(largest_part(elements));
        let norm = norm_divided_by(elements, scale);
        for element in elements {
            *element = *element / scale / norm;
        }
    }
}

impl<A: SiteAlgebra> CanonicalMpsEngine<A> {
    /// The site `at` on the host, its pending gate applied.
    pub(super) fn host_site<'c>(
        &self,
        chain: &'c Chain<A::Tensor>,
        at: usize,
    ) -> Result<HostSite<'c>, CanonicalMpsError<A::Error>> {
        let site = &chain.sites[at];
        let mut host = HostSite {
            left: site.left,
            right: site.right,
            elements: self
                .algebra
                .read(&site.tensor, site.len())
                .map_err(CanonicalMpsError::Algebra)?,
        };
        if let Some(gate) = chain.pending[at] {
            host.apply(&gate);
        }
        Ok(host)
    }
}

/// The position of `T[0, value, right_index]`, where its run starts, on a
/// site whose left bond is `left`.
#[inline]
fn run_start(left: usize, value: usize, right_index: usize) -> usize {
    left * (value + 2 * right_index)
}

/// The qubit's value of the element at `at`, on a site whose left bond is
/// `left`.
#[inline]
fn value_at(left: usize, at: usize) -> usize {
    (at / left) % 2
}

/// `gate · (zero, one)`, for the row-major `gate`.
#[inline]
fn gate_times(gate: &[Complex64; 4], (zero, one): (Complex64, Complex64)) -> [Complex64; 2] {
    [
        gate[0] * zero + gate[1] * one,
        gate[2] * zero + gate[3] * one,
    ]
}

#[cfg(test)]
mod tests;
