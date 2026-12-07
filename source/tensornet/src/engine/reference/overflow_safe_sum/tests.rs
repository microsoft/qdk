// Copyright (c) Microsoft Corporation.
// Licensed under the MIT License.

//! The sum's own rules, beyond what the reference's expectation tests
//! show: a large coefficient is scaled before its product is formed, and
//! its product is large only when it is above the bound.

use super::{LARGE_TERM, OverflowSafeSum};

/// A Pauli string's expectation over the norm may round to 1 + 2⁻⁵², above
/// its exact bound of 1. Then MAX times it, formed as it is, is infinite,
/// and MAX·P − MAX·P reads NaN. Scaled before the product, the two terms
/// cancel to 0.
#[test]
fn a_large_coefficient_times_a_factor_past_one_cancels_without_overflow() {
    let factor = 1.0 + f64::EPSILON;
    let mut sum = OverflowSafeSum::new();
    sum.add_product(f64::MAX, factor);
    sum.add_product(-f64::MAX, factor);
    assert_eq!(sum.total(), 0.0);
}

/// A large coefficient's product that is not above the bound of large is
/// added to the small sum, so the total is the plain sum, bit for bit.
/// On a 64-bit target, 2⁹⁶⁰ · 0.5 is exactly the bound, 2⁹⁵⁹: the plain
/// sum 2⁹⁵⁹ − 2⁹⁵⁹ + 1 is 1.
/// Counted large, it would be summed apart from the −2⁹⁵⁹, and the 1 would
/// be lost beside that −2⁹⁵⁹ in the small sum.
#[test]
fn a_large_coefficients_product_at_the_bound_is_added_to_the_plain_sum() {
    let bound = LARGE_TERM;
    let mut sum = OverflowSafeSum::new();
    sum.add_product(2.0 * bound, 0.5);
    sum.add(-bound);
    sum.add(1.0);
    assert_eq!(sum.total().to_bits(), 1f64.to_bits());
}
