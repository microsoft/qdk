// Copyright (c) Microsoft Corporation.
// Licensed under the MIT License.

//! [`ScaledSquaredNorm`]: the squared norm Σ |a|² of some of a state's
//! amplitudes, to the accuracy of a plain sum of its squares, however far
//! below [`f64::MIN_POSITIVE`] the squares fall.
//!
//! It exists so that the reference's reads stay accurate on small
//! probabilities. Without it, the square of an amplitude below 2⁻⁵¹¹ falls
//! below `MIN_POSITIVE`, where it keeps fewer bits, down to none:
//! 1.2247·2⁻⁵³⁷ squares to 1.5·2⁻¹⁰⁷⁴, which rounds to 2⁻¹⁰⁷⁴. A
//! projection on that amplitude would divide it by the root of a
//! probability a third too small, and leave ⟨ψ|ψ⟩ at 1.5 where it was 1;
//! repeated, such projections drive the norm to infinity or to 0.
//!
//! The reads that need it, each a quotient of such sums:
//!
//! - P(One), and a conditional probability given an outcome of probability
//!   below `MIN_POSITIVE`, as a sample draws;
//! - a projection on such an outcome, which exact gates reach (a rotation
//!   by a tiny angle): it keeps a ⟨ψ|ψ⟩ of about 1 up to rounding, so the
//!   retained weight stays about 1;
//! - the expectation of a state whose ⟨ψ|ψ⟩ is below [`SMALL`]: it reads
//!   each ⟨ψ|P|ψ⟩ from the amplitudes divided by ⟨ψ|ψ⟩'s
//!   [`scale`](ScaledSquaredNorm::scale). Its accuracy stays absolute, as
//!   `ExactReference::expectation` says.
//!
//! Its promises, for n amplitudes:
//!
//! - **Accuracy.** A squared norm has the relative error of a plain sum of
//!   its squares, about n units in the last place (N. J. Higham, "Accuracy
//!   and Stability of Numerical Algorithms", 2nd ed., SIAM, 2002, §4.2).
//!   From [`SMALL`] up it is the plain sum, and its squares that round
//!   below `MIN_POSITIVE` add at most one rounding. A quotient of two, a
//!   probability, is accurate to about 2n units while it is at least
//!   `MIN_POSITIVE`, and to the absolute accuracy of an `f64` below.
//! - **Exact scaling.** Below `SMALL`, each scaled sum is, bit for bit,
//!   the plain sum of the state times 1/scale, for that sum's own scale;
//!   the squared norm is that sum times the scale's square, a product
//!   never formed. Where both sums of a quotient are scaled, the quotient
//!   is, bit for bit, that of the state times any power of two 2^k, while
//!   no square of the state times 2^k, or of the state times 1/scale for
//!   the scale of each sum, is subnormal, no sum overflows, and the
//!   quotient is at least `MIN_POSITIVE`. No square of the state times
//!   1/scale is subnormal while the nonzero parts of the amplitudes span
//!   less than 2⁵¹¹.
//! - **Straddle.** Where one sum of a quotient is scaled and the other is
//!   plain, only the accuracy holds.
//!
//! The method is safe scaling by a power of two, as Reference-LAPACK
//! 3.10's DNRM2 and DLASSQ scale (E. Anderson, "Algorithm 978: Safe
//! Scaling in the Level 1 BLAS", ACM TOMS 44(1), 2017; there with Blue's
//! accumulators, as the expectation's sum does). The amplitudes are
//! divided by the scale, 2^k, the power of two at most their largest real
//! or imaginary part, before they are squared, so each scaled square lies
//! in [0, 8), the largest at least 1. Dividing by a power of two adds no
//! rounding of its own, which makes the second promise exact. Dividing by
//! the largest part itself, as DLASSQ did before 3.10, rounds each
//! quotient again. The scaled sum takes two passes, one for the scale and
//! one for the sum, and runs only below `SMALL`: a read whose sums are at
//! least `SMALL` costs a comparison more than the plain sum.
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
/// 2⁻¹⁰⁰¹, where the squares that round below [`f64::MIN_POSITIVE`] add at
/// most one rounding. Each such square is off by at most half the smallest
/// `f64`, 2⁻¹⁰⁷⁵, so re² + im² by at most 2⁻¹⁰⁷⁴; over the
/// 2^[`MAX_SITES`](ExactReference::MAX_SITES) amplitudes of the largest
/// state that is 2⁻¹⁰⁵⁴, which is 2⁻⁵³ (one rounding) of 2⁻¹⁰⁰¹. It is a
/// margin: the accuracy promise, about n units in the last place, would
/// allow a lower threshold.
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
    /// none is NaN. A scaled sum is at least 1, so a squared norm whose
    /// plain sum rounds to 0 is positive too.
    pub(super) fn is_positive(self) -> bool {
        self.scaled > 0.0
    }

    /// `self / whole`, two squared norms in their own scales, where
    /// `self`'s amplitudes are among `whole`'s: a probability, at most 1,
    /// with the accuracy the module doc states. It may round to a
    /// subnormal or to 0. A `self` of 0 over a `whole` whose scale is
    /// 2⁻¹⁰²⁴ or less (such as 2⁻¹⁰⁷⁴), whose inverse overflows, is NaN
    /// (0 · ∞): a projection refuses it as it refuses 0, and P(One) and the
    /// conditional answer 0 without asking.
    ///
    /// A ratio above 1 is the rounding of the two sums, and is answered 1. A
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

    /// The root of [`ratio`](Self::ratio)`(whole)`, before its clamp: what
    /// the amplitudes of `self` are divided by so that they alone then
    /// hold `whole`'s squared norm. It is the root of the scaled sums'
    /// quotient times the scales' ratio, a power of two, never the root of
    /// `ratio`'s answer, which below [`f64::MIN_POSITIVE`] keeps fewer
    /// bits. It rounds twice, at the quotient and at the root, so it is
    /// accurate to about n units in the last place for n amplitudes: the
    /// root halves the quotient's error. Where both sums are scaled, it is
    /// the root on the state times a power of two, bit for bit, under the
    /// module doc's conditions (the root of a power of two's square is
    /// exact).
    ///
    /// Its precondition: for a positive `self` and a whole below 2²¹, the
    /// quotient of the scaled sums is at least `MIN_POSITIVE`, which a
    /// debug build asserts. It is at least 2⁻²³ when both are scaled (each
    /// sum in [1, 2²³)), 2⁻²¹ for a scaled part (at least 1), and
    /// [`SMALL`]·2⁻²¹ for a plain one. Every state's ⟨ψ|ψ⟩ is at most
    /// about 1, since `apply` takes only gates unitary within
    /// [`UNITARITY_TOLERANCE`](crate::checks::UNITARITY_TOLERANCE), each
    /// growing it by a factor of at most 1 + 10⁻⁹: gates at that tolerance
    /// could grow it past 2²¹ only after about 1.5·10¹⁰ of them.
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
