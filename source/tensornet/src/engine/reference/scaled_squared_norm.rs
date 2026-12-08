// Copyright (c) Microsoft Corporation.
// Licensed under the MIT License.

//! [`ScaledSquaredNorm`]: the squared norm Σ |a|² of some of a state's
//! amplitudes, kept to rounding however small it is.
//!
//! It exists so that the reference's projections and conditional
//! probabilities hold for outcomes of any probability that does not round
//! to 0. Without it, the square of an amplitude below 2⁻⁵¹¹ falls below
//! [`f64::MIN_POSITIVE`], where it keeps fewer bits, down to none:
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
//!   is the ratio of two such squared norms, which must keep their
//!   precision for the ratio to keep its own.
//!
//! The method is the classic scaled sum of squares, as LAPACK's DLASSQ
//! computed it before Reference-LAPACK 3.10 (whose DLASSQ uses Blue's
//! accumulators instead, as the expectation's sum does): the amplitudes
//! are divided by the largest of their real and imaginary parts before
//! they are squared, so each square lies in [0, 1] and keeps its
//! precision, and the squared norm is that sum times the scale squared, a
//! product never formed. Here it takes two passes, one for the scale and
//! one for the sum. It runs only when the plain sum is below [`SMALL`],
//! where the plain sum may have lost precision: a read of an outcome of
//! larger probability costs a comparison more than the plain sum.
//!
//! Beside it: [`SMALL`], that threshold, with its derivation; and
//! [`sum_of_scaled_squares`], the scaled sum that the constructor and
//! [`fraction`](ScaledSquaredNorm::fraction) share.

use super::ExactReference;
use num_complex::Complex64;

/// The squared norm of some amplitudes, as `scaled · scale²`.
///
/// While the plain sum of their squares is at least [`SMALL`] (or NaN, or
/// infinite), it is that sum, with no scale. Otherwise it is the sum of the
/// squares of the amplitudes divided by `scale`, the largest of their real
/// and imaginary parts.
#[derive(Clone, Copy, Debug)]
pub(super) struct ScaledSquaredNorm {
    /// The sum of the squares of the amplitudes, each divided by `scale`.
    scaled: f64,
    /// The largest real or imaginary part of the amplitudes, or `None`
    /// when the plain sum is kept (also for amplitudes that are all 0).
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
        Self {
            scaled: sum_of_scaled_squares(amplitudes, largest),
            scale: Some(largest),
        }
    }

    /// The fraction of this squared norm that `part`, some of its
    /// amplitudes, holds, given the plain sum of their squares. Both are
    /// in this norm's scale, so the fraction keeps its precision when both
    /// are small: a conditional probability given an outcome of tiny
    /// probability.
    pub(super) fn fraction(self, plain: f64, part: impl Iterator<Item = Complex64>) -> f64 {
        match self.scale {
            None => plain / self.scaled,
            Some(scale) => sum_of_scaled_squares(part, scale) / self.scaled,
        }
    }

    /// `self / whole`, two squared norms in their own scales: a
    /// probability, whose absolute accuracy is what matters, so it may
    /// round to a subnormal or to 0.
    pub(super) fn ratio(self, whole: Self) -> f64 {
        let scales = self.scale.unwrap_or(1.0) / whole.scale.unwrap_or(1.0);
        self.scaled / whole.scaled * scales * scales
    }

    /// The root of [`ratio`](Self::ratio)`(whole)`, by which the
    /// amplitudes of `self` are divided so that they alone then hold
    /// `whole`'s squared norm. It is formed from the scaled sums and the
    /// ratio of the scales, never from the ratio itself, which may have
    /// lost its precision below [`f64::MIN_POSITIVE`]. Without scales, it
    /// is the root of the plain ratio, bit for bit.
    pub(super) fn root_of_ratio(self, whole: Self) -> f64 {
        let scales = self.scale.unwrap_or(1.0) / whole.scale.unwrap_or(1.0);
        (self.scaled / whole.scaled).sqrt() * scales
    }
}

/// Σ |a / scale|² over `amplitudes`.
fn sum_of_scaled_squares(amplitudes: impl Iterator<Item = Complex64>, scale: f64) -> f64 {
    amplitudes.map(|a| (a / scale).norm_sqr()).sum()
}
