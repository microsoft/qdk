// Copyright (c) Microsoft Corporation.
// Licensed under the MIT License.

//! [`ScaledSquaredNorm`]: the squared norm Σ |a|² of some of a state's
//! amplitudes, scaled when small.
//!
//! It exists for the reference's reads of small probabilities. A plain sum
//! of squares below `MIN_POSITIVE` keeps fewer bits, down to none, and a
//! projection that divided by the root of such a sum would move ⟨ψ|ψ⟩ far
//! from 1. Its users are the reads that divide such sums: P(One), the
//! conditional probability and the projection; the expectation uses it
//! only to tell a zero ⟨ψ|ψ⟩.
//!
//! The current implementation scales as BLAS's norm routines do. Where the
//! plain sum is small, it divides the amplitudes by a power of two near
//! their largest part before squaring them, so the largest squares stay in
//! the normal range, where an `f64` keeps all its bits. Dividing by a power
//! of two only shifts the exponent and adds no rounding, where dividing by
//! the largest part itself would round each quotient again. The scaled sum
//! takes a second pass, for the scale, and runs only on small sums, so a
//! read of larger ones costs a comparison more than the plain sum.

use super::ExactReference;
use num_complex::Complex64;

/// The squared norm of some amplitudes, as `scaled · scale²`.
///
/// While the plain sum of their squares is at least [`SMALL`], it is that
/// sum, with no scale. Below, and when some amplitude is nonzero, it is the
/// sum of the squares of the amplitudes divided by `scale`, the power of
/// two at most their largest real or imaginary part.
#[derive(Clone, Copy, Debug)]
pub(super) struct ScaledSquaredNorm {
    /// The sum of the squares of the amplitudes, each divided by `scale`.
    scaled: f64,
    /// A power of two, or `None` for the plain sum.
    scale: Option<f64>,
}

/// The plain sum at and above which [`ScaledSquaredNorm`] keeps it:
/// [`f64::MIN_POSITIVE`] times twice the amplitude count of the largest
/// state, 2ⁿ for n = [`ExactReference::MAX_SITES`]. That is high enough
/// that what the squares and their sum lose below `MIN_POSITIVE` stays at
/// rounding's level beside the plain sum, even over all of that state's
/// amplitudes. [`ratio`](ScaledSquaredNorm::ratio) and
/// [`root_of_ratio`](ScaledSquaredNorm::root_of_ratio) rely on its value,
/// so it may not be lowered.
const SMALL: f64 = f64::MIN_POSITIVE * (1u32 << (ExactReference::MAX_SITES + 1)) as f64;

impl ScaledSquaredNorm {
    /// The squared norm of `amplitudes`, whose plain sum of squares, in
    /// their order, is `plain`.
    pub(super) fn new(plain: f64, amplitudes: impl Iterator<Item = Complex64> + Clone) -> Self {
        if plain >= SMALL || plain.is_nan() {
            return Self {
                scaled: plain,
                scale: None,
            };
        }
        let largest = amplitudes.clone().fold(0.0, |largest: f64, a| {
            largest.max(a.re.abs()).max(a.im.abs())
        });
        if largest == 0.0 {
            return Self {
                scaled: plain,
                scale: None,
            };
        }
        let scale = power_of_two_at_most(largest);
        Self {
            scaled: sum_of_scaled_squares(amplitudes, scale),
            scale: Some(scale),
        }
    }

    /// Whether this squared norm is above 0, even where its plain sum
    /// rounds to 0.
    pub(super) fn is_positive(self) -> bool {
        self.scaled > 0.0
    }

    /// `self / whole`, where `self`'s amplitudes are among `whole`'s: a
    /// probability, at most 1. A zero `self` gives NaN (0 · ∞) where the
    /// scales' ratio overflows, which its callers handle.
    ///
    /// The current implementation divides the scaled sums and multiplies
    /// by the square of the scales' ratio. A quotient above 1 comes from
    /// rounding the two sums, so it answers 1 there.
    pub(super) fn ratio(self, whole: Self) -> f64 {
        let scales = self.scale.unwrap_or(1.0) / whole.scale.unwrap_or(1.0);
        let ratio = self.scaled / whole.scaled * scales * scales;
        // A comparison, not `f64::min`, which would answer 1 for a NaN.
        if ratio > 1.0 { 1.0 } else { ratio }
    }

    /// What `self`'s amplitudes are divided by so that they alone hold
    /// `whole`'s squared norm: the root of [`ratio`](Self::ratio)`(whole)`
    /// before its clamp, accurate where that ratio is below
    /// [`f64::MIN_POSITIVE`]. It needs a positive `self` and a `whole`
    /// below 2²¹; a debug build asserts that the scaled sums' quotient is
    /// then normal.
    ///
    /// The current implementation takes the root of the scaled sums'
    /// quotient and multiplies it by the scales' ratio, not the root of
    /// `ratio`'s answer, because that answer keeps fewer bits below
    /// `MIN_POSITIVE`.
    pub(super) fn root_of_ratio(self, whole: Self) -> f64 {
        let scales = self.scale.unwrap_or(1.0) / whole.scale.unwrap_or(1.0);
        let sums = self.scaled / whole.scaled;
        debug_assert!(
            sums >= f64::MIN_POSITIVE,
            "a positive part over a whole below 2²¹ has a ratio of scaled \
             sums of at least MIN_POSITIVE, not {sums:e}"
        );
        sums.sqrt() * scales
    }
}

/// Σ |a / scale|² over `amplitudes`, in their order.
fn sum_of_scaled_squares(amplitudes: impl Iterator<Item = Complex64>, scale: f64) -> f64 {
    amplitudes.map(|a| (a / scale).norm_sqr()).sum()
}

/// 2^k with 2^k ≤ `x` < 2^(k+1), for a positive finite `x`.
///
/// The current implementation clears `x`'s significand, its fraction bits,
/// leaving the power of two. A subnormal `x` has no exponent of its own,
/// so it is first moved into the normal range by [`TO_NORMAL`], and the
/// power found moved back; both steps are exact, since they multiply by a
/// power of two.
fn power_of_two_at_most(x: f64) -> f64 {
    if x >= f64::MIN_POSITIVE {
        f64::from_bits(x.to_bits() & EXPONENT_BITS)
    } else {
        f64::from_bits((x * TO_NORMAL).to_bits() & EXPONENT_BITS) / TO_NORMAL
    }
}

/// The bits of an `f64`'s biased exponent; its sign bit is clear.
const EXPONENT_BITS: u64 = 0x7ff0_0000_0000_0000;

/// 2⁵², the reciprocal of [`f64::EPSILON`], which takes every subnormal,
/// down to the least, 2⁻¹⁰⁷⁴, into the normal range.
const TO_NORMAL: f64 = 1.0 / f64::EPSILON;

#[cfg(test)]
mod tests;
