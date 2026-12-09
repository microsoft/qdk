// Copyright (c) Microsoft Corporation.
// Licensed under the MIT License.

//! A site on the host: a projection hands back a site of norm one, at any
//! scale of its elements.

use super::HostSite;
use num_complex::Complex64;
use std::borrow::Cow;

/// A projection divides the site by its norm, so it hands back a site of
/// squared norm 1, within 1e-15, however large or small its elements. Each
/// row: One's elements on a site whose `left` is 1 and `right` 2, Zero's
/// being 1.
///
/// - (`f64::MAX`, `f64::MAX`) and (1, 0): the largest element's modulus,
///   `√2·f64::MAX`, would overflow, and a site divided by it would hold
///   only zeros.
/// - (2⁻¹⁰⁷⁰, 2⁻¹⁰⁷⁰) and 2⁻¹⁰⁷², both subnormal: their squares are below
///   the smallest `f64`, so the norm of the elements themselves would read
///   0.
#[test]
fn a_projection_leaves_a_site_of_norm_one_at_any_scale() {
    // 2⁻¹⁰⁷⁰, 16 times the smallest subnormal; `powi` would read 0.
    let tiny = f64::from_bits(16);
    let rows = [
        [Complex64::new(f64::MAX, f64::MAX), Complex64::new(1.0, 0.0)],
        [Complex64::new(tiny, tiny), Complex64::new(tiny / 4.0, 0.0)],
    ];
    for ones in rows {
        let one = Complex64::ONE;
        let mut site = HostSite {
            left: 1,
            right: 2,
            elements: Cow::Owned(vec![one, ones[0], one, ones[1]]),
        };
        site.project(1);
        let norm: f64 = site.elements.iter().map(Complex64::norm_sqr).sum();
        assert!((norm - 1.0).abs() < 1e-15, "{ones:?}: {norm}");
    }
}
