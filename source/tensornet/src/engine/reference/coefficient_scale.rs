// Copyright (c) Microsoft Corporation.
// Licensed under the MIT License.

//! [`CoefficientScale`]: the power of two that brings every coefficient of
//! an observable within 1.
//!
//! It exists so that the reference's
//! [`expectation`](crate::MpsEngine::expectation) adds its terms without
//! overflow. Without it, coefficients that are finite but near
//! [`f64::MAX`] overflow a partial sum even when they cancel, and the
//! answer reads infinite for an observable whose value is finite. Scaled
//! within 1, each term is below 2 in magnitude, since a Pauli string's
//! expectation is at most 1, so no partial sum overflows; the sum is scaled
//! back once, at the end, and overflows only when the expectation does.
//!
//! The case that needs it: engines' tests compare their expectations with
//! the reference's, so the reference must give the finite answer wherever
//! one exists.
//!
//! A power of two changes no bit of a coefficient's parts, except where a
//! scaled part falls below [`f64::MIN_POSITIVE`]: such a part is below
//! 2⁻¹⁰²¹ times the largest coefficient, so what it loses is far less than
//! the rounding that the largest term brings to the sum.

use crate::{PauliSum, PauliTerm};
use num_complex::Complex64;

/// Division by 2ᵏ, the least power of two above the largest real or
/// imaginary part, in magnitude, of an observable's coefficients, or by 1
/// when every part is within 1.
#[derive(Clone, Copy, Debug)]
pub(super) struct CoefficientScale {
    /// k: 0 when every part is within 1, at most 1024 (2¹⁰²⁴ is past
    /// [`f64::MAX`]).
    exponent: i32,
}

impl CoefficientScale {
    /// The scale of the coefficients of `observable`, its identity's
    /// included.
    pub(super) fn covering(observable: &PauliSum) -> Self {
        let largest = std::iter::once(observable.identity_coefficient())
            .chain(observable.terms().iter().map(PauliTerm::coefficient))
            .map(|coefficient| coefficient.re.abs().max(coefficient.im.abs()))
            .fold(0.0, f64::max);
        let mut exponent = 0;
        let mut bound = 1.0_f64;
        while bound <= largest {
            bound *= 2.0;
            exponent += 1;
        }
        Self { exponent }
    }

    /// `value` divided by 2ᵏ.
    pub(super) fn down(self, value: Complex64) -> Complex64 {
        let (first, second) = self.halves();
        value * power_of_two(-first) * power_of_two(-second)
    }

    /// `value` multiplied by 2ᵏ, the inverse of [`down`](Self::down): an
    /// infinite part only where the product is past [`f64::MAX`].
    pub(super) fn up(self, value: Complex64) -> Complex64 {
        let (first, second) = self.halves();
        value * power_of_two(first) * power_of_two(second)
    }

    /// k as two halves, each at most 512. It is needed because 2¹⁰²⁴ is
    /// not a finite `f64` and 2⁻¹⁰²⁴ is not a normal one, while every
    /// power of two from 2⁻⁵¹² to 2⁵¹² is both.
    fn halves(self) -> (i32, i32) {
        let first = self.exponent / 2;
        (first, self.exponent - first)
    }
}

/// 2ⁿ, exactly, for n from −1022 to 1023, the exponents of normal `f64`s:
/// its bits are n's biased exponent, over a zero mantissa.
fn power_of_two(n: i32) -> f64 {
    const EXPONENT_BIAS: i32 = 1023;
    const MANTISSA_BITS: u32 = f64::MANTISSA_DIGITS - 1;
    let biased =
        u64::try_from(n + EXPONENT_BIAS).expect("a scale's half is the exponent of a normal f64");
    f64::from_bits(biased << MANTISSA_BITS)
}
