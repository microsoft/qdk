// Copyright (c) Microsoft Corporation.
// Licensed under the MIT License.

//! The sum's own rule, beyond what the reference's expectation tests show:
//! a large coefficient is scaled before its product is formed.

use super::OverflowSafeSum;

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
