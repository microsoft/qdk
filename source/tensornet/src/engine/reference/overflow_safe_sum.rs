// Copyright (c) Microsoft Corporation.
// Licensed under the MIT License.

//! [`OverflowSafeSum`]: a running sum of real terms that overflows only
//! when its exact value is past [`f64::MAX`], up to rounding.
//!
//! It exists so that the reference's
//! [`expectation`](crate::MpsEngine::expectation) gives the finite answer
//! of an observable whose coefficients are finite but large. Without it, a
//! partial sum of such terms overflows even when they cancel: on |0⟩, the
//! terms MAX·Z₀, MAX·Z₀, −MAX·Z₀ and −MAX·Z₀ read infinite where the
//! answer is 0.
//!
//! The case that needs it: engines' tests compare their expectations with
//! the reference's, so the reference must give the finite answer wherever
//! one exists, and keep the small terms a plain sum keeps.
//!
//! The method is the safe scaling of Blue's algorithm, as Reference-LAPACK
//! 3.10's DNRM2 and DLASSQ use it (E. Anderson, "Algorithm 978: Safe
//! Scaling in the Level 1 BLAS", ACM TOMS 44(1), 2017): the terms are
//! added in two sums by magnitude, the large ones scaled down by an exact
//! power of two, and the two sums are joined once, at the end. A norm
//! needs three sums, since squares of small values underflow. A signed sum
//! has no squares, so two suffice: a small term is added as it is.
//!
//! Beside it: [`LARGE_TERM`], the magnitude above which a term is large;
//! [`SCALE`], the power of two a large term is multiplied by;
//! [`TERM_COUNT_BITS`], the bound on the term count both derive from; and
//! [`power_of_two`], which builds them.

/// A sum of real terms, added in two sums by magnitude so that no partial
/// sum overflows: the terms above [`LARGE_TERM`], each scaled by
/// [`SCALE`], and the others as they are.
///
/// While no term is large, its total is bit for bit the plain left-to-right
/// sum of its terms. Otherwise, the error of its total is within the usual
/// bound of a floating-point sum of n terms, n roundings of the sum of
/// their magnitudes, with one more loss below 2⁻¹⁰⁷⁴ / [`SCALE`] (the small
/// sum's underflow when it is scaled to be joined), far below the rounding
/// of a large term. Its total is infinite only when the exact sum is past
/// [`f64::MAX`], up to rounding.
#[derive(Clone, Copy, Debug)]
pub(super) struct OverflowSafeSum {
    /// The sum of the large terms, each times [`SCALE`]: each such term is
    /// above `LARGE_TERM · SCALE` in magnitude, so this sum is 0 or at least
    /// that value's ulp, a multiple of which every such term is.
    large_scaled: f64,
    /// The sum of the other terms, as they are. It starts at −0, the
    /// identity of `f64` addition, so that it is its first term exactly,
    /// the sign of a zero included.
    small: f64,
}

/// The bits of `usize`. A slice holds fewer than 2^`TERM_COUNT_BITS`
/// terms, the bound [`LARGE_TERM`] and [`SCALE`] keep each sum within.
const TERM_COUNT_BITS: i32 = usize::BITS.cast_signed();

/// The magnitude above which a term is large: 2⁹⁵⁹ on a 64-bit target.
/// Fewer than 2^[`TERM_COUNT_BITS`] terms at most this large sum to at most
/// 2^(`f64::MAX_EXP` − 1) = 2¹⁰²³, about half of [`f64::MAX`], which leaves
/// room for the partial sums' rounding.
const LARGE_TERM: f64 = power_of_two(f64::MAX_EXP - 1 - TERM_COUNT_BITS);

/// The exact power of two a large term is multiplied by: 2⁻⁶⁴ on a 64-bit
/// target. A scaled term is at most about
/// 2^(`f64::MAX_EXP` − [`TERM_COUNT_BITS`]), as a term is at most
/// [`f64::MAX`], up to the rounding of a factor past 1 (see
/// [`add_product`](OverflowSafeSum::add_product)): MAX · 2⁻⁶⁴ · (1 + 2⁻⁵²)
/// rounds to 2⁹⁶⁰ exactly. A slice holds at most `isize::MAX` bytes, so
/// fewer than 2^(`TERM_COUNT_BITS` − 1) terms of 2 bytes or more. So the
/// large sum stays at most about 2¹⁰²³, half of [`f64::MAX`], with room for
/// its rounding.
const SCALE: f64 = power_of_two(-TERM_COUNT_BITS);

impl OverflowSafeSum {
    /// The empty sum.
    pub(super) fn new() -> Self {
        Self {
            large_scaled: 0.0,
            small: -0.0,
        }
    }

    /// Adds `coefficient · factor`. A large coefficient is scaled before
    /// the product, so the product cannot overflow when `factor` passes 1
    /// by rounding.
    pub(super) fn add_product(&mut self, coefficient: f64, factor: f64) {
        if coefficient.abs() > LARGE_TERM {
            self.add_scaled(coefficient * SCALE * factor);
        } else {
            self.add(coefficient * factor);
        }
    }

    /// Adds `term`, to the large sum when it is large.
    pub(super) fn add(&mut self, term: f64) {
        if term.abs() > LARGE_TERM {
            self.large_scaled += term * SCALE;
        } else {
            self.small += term;
        }
    }

    /// The sum: the small sum alone while no large term has counted, or
    /// both sums joined and scaled back by an exact power of two, which
    /// overflows only when the exact sum is past [`f64::MAX`], up to
    /// rounding.
    pub(super) fn total(self) -> f64 {
        if self.large_scaled == 0.0 {
            self.small
        } else {
            (self.large_scaled + self.small * SCALE) / SCALE
        }
    }

    /// Adds a term given times [`SCALE`], to the small sum, as it is, when
    /// it is not large. Scaling it back is exact there: such a term is a
    /// large coefficient's product, at least 2⁹⁵⁹ times a nonzero factor's
    /// least value, 2⁻¹⁰⁷⁴, so it and its scaled value are normal.
    fn add_scaled(&mut self, scaled: f64) {
        if scaled.abs() > LARGE_TERM * SCALE {
            self.large_scaled += scaled;
        } else {
            self.small += scaled / SCALE;
        }
    }
}

/// 2ⁿ, exactly, for n from −1022 to 1023, the exponents of normal `f64`s:
/// its bits are n's biased exponent, over a zero mantissa.
const fn power_of_two(n: i32) -> f64 {
    const EXPONENT_BIAS: i32 = f64::MAX_EXP - 1;
    let biased = n + EXPONENT_BIAS;
    assert!(
        biased > 0 && biased <= 2 * EXPONENT_BIAS,
        "n is the exponent of a normal f64"
    );
    f64::from_bits((biased.unsigned_abs() as u64) << (f64::MANTISSA_DIGITS - 1))
}

#[cfg(test)]
mod tests;
