// Copyright (c) Microsoft Corporation.
// Licensed under the MIT License.

//! [`ScaledSquaredNorm`]: the squared norm Σ |a|² of some of a state's
//! amplitudes, kept to rounding however small it is.
//!
//! It exists so that the reference's projections hold for outcomes of any
//! probability that does not round to 0, and its conditional probabilities,
//! on a state whose ⟨ψ|ψ⟩ is finite, for conditions of any probability
//! above zero. Without it, the square of an amplitude below 2⁻⁵¹¹ falls
//! below [`f64::MIN_POSITIVE`], where it keeps fewer bits, down to none:
//! 1.2247·2⁻⁵³⁷ squares to 1.5·2⁻¹⁰⁷⁴, which rounds to 2⁻¹⁰⁷⁴. A
//! projection on that amplitude then divided it by the root of a
//! probability a third too small, and left ⟨ψ|ψ⟩ at 1.5 where it was 1;
//! repeated, such projections drove the norm to infinity or to 0.
//!
//! The cases that need it:
//!
//! - a projection on an outcome of probability below `MIN_POSITIVE`,
//!   which exact gates reach (a rotation by a tiny angle), keeps the
//!   state's norm, so its retained weight stays 1;
//! - a conditional probability given such an outcome, as a sample draws,
//!   is the ratio of two such squared norms, each in its own scale, which
//!   must keep their precision for the ratio to keep its own.
//!
//! The method is safe scaling by a power of two, as Reference-LAPACK
//! 3.10's DNRM2 and DLASSQ scale (E. Anderson, "Algorithm 978: Safe
//! Scaling in the Level 1 BLAS", ACM TOMS 44(1), 2017; there with Blue's
//! accumulators, as the expectation's sum does). The amplitudes are
//! divided by 2^k, the power of two at most their largest real or
//! imaginary part, before they are squared, so each square lies in
//! [0, 8), the largest at least 1, and the squared norm is that sum times
//! 2^(2k), a product never formed. Dividing by a power of two is exact, so
//! wherever the plain square is normal the scaled one is that square
//! times 2^(−2k), exactly: the scaled sum is the plain sum times an exact
//! factor, but for the squares the plain sum rounds below
//! [`f64::MIN_POSITIVE`]. So a scaled sum keeps the accuracy of a plain
//! sum of its squares, about n units in the last place for n squares, and
//! where both sums of a ratio are scaled, and no scaled square is
//! subnormal, the ratio is that of the state times a power of two, bit for
//! bit, while it is at least `MIN_POSITIVE`. Dividing by the largest part
//! itself, as DLASSQ did before 3.10, rounds each scaled square again, so
//! no scaled sum is then that of the state times any factor.
//! Here it takes two passes, one for the scale and one for the sum. It
//! runs only when the plain sum is below [`SMALL`], where the plain sum
//! may have lost precision: a read of an outcome of larger probability
//! costs a comparison more than the plain sum.
//!
//! Beside it: [`SMALL`], that threshold, with its derivation;
//! [`sum_of_scaled_squares`], the constructor's scaled sum; and
//! [`power_of_two_at_most`], its scale.

use super::ExactReference;
use num_complex::Complex64;

/// The squared norm of some amplitudes, as `scaled · scale²`.
///
/// While the plain sum of their squares is at least [`SMALL`] (or NaN, or
/// infinite), it is that sum, with no scale. Otherwise it is the sum of the
/// squares of the amplitudes divided by `scale`, the power of two at most
/// the largest of their real and imaginary parts.
#[derive(Clone, Copy, Debug)]
pub(super) struct ScaledSquaredNorm {
    /// The sum of the squares of the amplitudes, each divided by `scale`.
    scaled: f64,
    /// 2^k, where 2^k ≤ the largest real or imaginary part of the
    /// amplitudes < 2^(k+1), or `None` when the plain sum is kept (also for
    /// amplitudes that are all 0).
    scale: Option<f64>,
}

/// The plain sum at and above which [`ScaledSquaredNorm`] keeps it:
/// 2⁻¹⁰⁰¹. Below [`f64::MIN_POSITIVE`], a square is off by at most half the
/// smallest `f64`, 2⁻¹⁰⁷⁵, so re² + im² by at most 2⁻¹⁰⁷⁴; over the
/// 2^[`MAX_SITES`](ExactReference::MAX_SITES) amplitudes of the largest
/// state that is 2⁻¹⁰⁵⁴, at most one rounding (2⁻⁵³ of it) of a sum of
/// 2⁻¹⁰⁰¹ or more.
const SMALL: f64 = f64::MIN_POSITIVE * (1u32 << (ExactReference::MAX_SITES + 1)) as f64;

impl ScaledSquaredNorm {
    /// The squared norm of `amplitudes`, whose plain sum of squares, in
    /// their order, is `plain`: that sum while it is at least [`SMALL`],
    /// or NaN; else the sum again, scaled.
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

    /// The sum of the squares of the amplitudes, each divided by
    /// [`scale`](Self::scale) when there is one: the squared norm itself
    /// when there is not, else that norm divided by the scale's square.
    pub(super) fn scaled(self) -> f64 {
        self.scaled
    }

    /// The power of two the amplitudes are divided by before squaring, or
    /// `None` when the plain sum is kept. A read that divides another sum
    /// of their products by this squared norm, as the expectation does,
    /// divides the amplitudes by it too, so that the quotient is unscaled.
    pub(super) fn scale(self) -> Option<f64> {
        self.scale
    }

    /// Whether this squared norm is above 0: an amplitude is not 0, and
    /// none is NaN. It is, however small the plain sum of their squares,
    /// since a scaled sum is at least 1.
    pub(super) fn is_positive(self) -> bool {
        self.scaled > 0.0
    }

    /// `self / whole`, two squared norms in their own scales, where
    /// `self`'s amplitudes are among `whole`'s: a probability, at most 1,
    /// whose absolute accuracy is what matters, so it may round to a
    /// subnormal or to 0. A `self` of 0 over a `whole` whose scale is
    /// 2⁻¹⁰²⁴ or less (such as 2⁻¹⁰⁷⁴), whose inverse overflows, is NaN
    /// (0 · ∞): a projection refuses it as it refuses 0, and a conditional
    /// answers 0 without asking.
    ///
    /// A ratio above 1 is the rounding of the two sums, each accurate to
    /// about n units in the last place for n squares, and is answered 1. A
    /// part's plain sum is at most its whole's (the same squares in the
    /// same order, and rounded addition is monotone), so a part is never
    /// plain over a scaled whole, whose plain sum is below [`SMALL`]. The
    /// quotient of the scaled sums cannot overflow: a part, one outcome of
    /// a site, has at most 2¹⁹ amplitudes, each scaled square below 8, so
    /// its scaled sum is about 2²² at most, and a plain whole is at least
    /// `SMALL`, 2⁻¹⁰⁰¹.
    pub(super) fn ratio(self, whole: Self) -> f64 {
        let scales = self.scale.unwrap_or(1.0) / whole.scale.unwrap_or(1.0);
        let ratio = self.scaled / whole.scaled * scales * scales;
        // A comparison, not `f64::min`, which would answer 1 for a NaN.
        if ratio > 1.0 { 1.0 } else { ratio }
    }

    /// The root of [`ratio`](Self::ratio)`(whole)`, by which the
    /// amplitudes of `self` are divided so that they alone then hold
    /// `whole`'s squared norm. It is formed from the scaled sums and the
    /// ratio of the scales, a power of two and so exact, never from
    /// `ratio`'s answer, which may have lost its precision below
    /// [`f64::MIN_POSITIVE`]. For a positive `self` and a whole below 2²¹
    /// (a state's ⟨ψ|ψ⟩ is about 1), the ratio of the scaled sums is at
    /// least `MIN_POSITIVE`, so its root keeps its precision: at least
    /// 2⁻²³ when both are scaled (each sum in [1, 2²³]), 2⁻²¹ for a scaled
    /// part (at least 1), and [`SMALL`]·2⁻²¹ for a plain one.
    /// Where both sums are scaled, no scaled square is subnormal and the
    /// probability is at least `MIN_POSITIVE`, it is the root on the
    /// state times a power of two, bit for bit, as the ratio is (the root
    /// of a power of two's square is exact).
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

/// Σ |a / scale|² over `amplitudes`, in their order. `scale` is a power of
/// two at most the largest part and below 1, so each division only shifts
/// the exponent: no quotient underflows or overflows (each is at least its
/// part and below 2), and each is exact.
fn sum_of_scaled_squares(amplitudes: impl Iterator<Item = Complex64>, scale: f64) -> f64 {
    amplitudes.map(|a| (a / scale).norm_sqr()).sum()
}

/// 2^k with 2^k ≤ `x` < 2^(k+1), for a positive finite `x`: `x` with the
/// bits of its significand cleared. A subnormal `x` has no exponent of its
/// own, so it is first multiplied by [`TO_NORMAL`], exactly, and the power
/// found then divided by it, exactly, since every power of two from 2⁻¹⁰⁷⁴
/// up is an `f64`.
fn power_of_two_at_most(x: f64) -> f64 {
    if x >= f64::MIN_POSITIVE {
        f64::from_bits(x.to_bits() & EXPONENT_BITS)
    } else {
        f64::from_bits((x * TO_NORMAL).to_bits() & EXPONENT_BITS) / TO_NORMAL
    }
}

/// The bits of an `f64`'s biased exponent; its sign bit is clear.
const EXPONENT_BITS: u64 = 0x7ff0_0000_0000_0000;

/// 2⁵², which takes the smallest subnormal, 2⁻¹⁰⁷⁴, to the smallest normal
/// `f64`, [`f64::MIN_POSITIVE`], and so every subnormal into the normal
/// range.
const TO_NORMAL: f64 = 4_503_599_627_370_496.0;

#[cfg(test)]
mod tests;
