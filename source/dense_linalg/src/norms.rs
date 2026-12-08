// Copyright (c) Microsoft Corporation.
// Licensed under the MIT License.

//! The norm of a vector, or the Frobenius norm of a matrix, from its
//! elements: [`squared_norm`], [`norm`], and [`norm_divided_by`], which
//! stays in range at any scale. `docs/algorithms.md`'s Terms define the
//! norms. [`phase_of`], a complex number divided by its modulus, stays in
//! range the same way; the reflectors and the rotations use it.

use num_complex::Complex64;

/// `Σ |xᵢ|²`, the sum of the elements' squared moduli: a vector's squared
/// norm, or a matrix's squared Frobenius norm when `x` holds its elements.
/// It is `+0.0` when `x` is empty. The squares overflow or underflow for
/// elements far from 1; [`norm_divided_by`] avoids both.
#[inline]
#[must_use]
pub fn squared_norm(x: &[Complex64]) -> f64 {
    sum_from_first_to_last(x.iter().map(Complex64::norm_sqr))
}

/// `‖x‖ = √(Σ |xᵢ|²)`, the square root of [`squared_norm`]: a vector's
/// norm, or a matrix's Frobenius norm when `x` holds its elements. Its
/// range is [`squared_norm`]'s.
#[inline]
#[must_use]
pub fn norm(x: &[Complex64]) -> f64 {
    squared_norm(x).sqrt()
}

/// `‖x‖ / divisor`, computed as `‖x / divisor‖`, so that with `divisor`
/// about the largest modulus of `x` the sum of squares neither overflows
/// nor underflows at any scale, where `norm(x) / divisor` could. It is
/// `+0.0` when `x` is empty.
///
/// The caller passes a positive `divisor`, for instance 1 for the zero
/// vector.
#[inline]
#[must_use]
pub fn norm_divided_by(x: &[Complex64], divisor: f64) -> f64 {
    sum_from_first_to_last(x.iter().map(|x| (x / divisor).norm_sqr())).sqrt()
}

/// The sum of `squares`, starting from `+0.0`: `Iterator::sum` starts from
/// `-0.0`, which an empty sum would keep.
#[inline]
fn sum_from_first_to_last(squares: impl Iterator<Item = f64>) -> f64 {
    squares.fold(0.0, |sum, square| sum + square)
}

/// `e^{iθ} = z / |z|`, of modulus 1 up to rounding at any scale, or 1 when
/// `z` is zero. As in [`norm_divided_by`], `z` is first divided by its
/// larger part's magnitude, because `|z|` of a subnormal `z` keeps too few
/// digits.
pub(crate) fn phase_of(z: Complex64) -> Complex64 {
    let larger = z.re.abs().max(z.im.abs());
    if larger == 0.0 {
        return Complex64::new(1.0, 0.0);
    }
    let scaled = z / larger;
    scaled / scaled.norm()
}

#[cfg(test)]
mod tests;
