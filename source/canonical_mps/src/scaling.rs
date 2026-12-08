// Copyright (c) Microsoft Corporation.
// Licensed under the MIT License.

//! The power of two that brings a set of elements' largest real or
//! imaginary part to `[1, 2)`, and that part.
//!
//! It exists so that a computation whose answer does not depend on its
//! input's scale can run near 1 whatever that scale: dividing by a power
//! of two is exact, unless it takes an element below the normal range,
//! and the squares of the scaled elements neither overflow nor fall below
//! the normal range, unless far below the largest. Without it, a sum of
//! squares loses its digits below about 2⁻⁵¹¹ and overflows above about
//! 2⁵¹¹.
//!
//! The cases that need it:
//!
//! - the engine reads a value's weight, and normalises a projected site,
//!   on the host, where the plain sum of squares would lose digits or
//!   overflow (the engine's `host_site` module);
//! - the CPU algebra's gate split factors a pair far from norm 1, as
//!   LAPACK's `zgesvd` scales a matrix whose largest entry is out of its
//!   range, since it keeps only the singular values' ratios (its
//!   `gate_split` module).
//!
//! `dense_linalg` scales its decompositions the same way, by a power of
//! two near the largest part, but keeps that scaling private to itself.

use num_complex::Complex64;

/// The largest magnitude among the real and imaginary parts of the
/// elements, 0 when there are none. Unlike the largest modulus, it is
/// finite for every finite element, (`f64::MAX`, `f64::MAX`) included.
pub(crate) fn largest_part(elements: &[Complex64]) -> f64 {
    elements.iter().fold(0.0, |largest: f64, x| {
        largest.max(x.re.abs()).max(x.im.abs())
    })
}

/// 2^k with 2^k ≤ `x` < 2^(k+1), for a positive finite `x`: `x` with the
/// bits of its significand cleared. An infinite `x` gives itself, so an
/// infinite element divided by it gives NaN. A subnormal `x` has no exponent
/// of its own, so it is first multiplied by [`TO_NORMAL`], exactly, and the
/// power found then divided by it, exactly, since every power of two from
/// 2⁻¹⁰⁷⁴ up is an `f64`.
pub(crate) fn power_of_two_at_most(x: f64) -> f64 {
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
