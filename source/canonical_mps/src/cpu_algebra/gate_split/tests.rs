// Copyright (c) Microsoft Corporation.
// Licensed under the MIT License.

//! What the CPU algebra's gate split promises beyond `SiteAlgebra`'s
//! contract: it reports a failed SVD, and its outcome does not depend on
//! the pair's scale.
#![expect(
    clippy::many_single_char_names,
    reason = "the contract's extents l, m, r and sites a, b"
)]

use crate::cpu_algebra::tests::c;
use crate::site_algebra::conformance::inputs::{identity_gate, random};
use crate::site_algebra::{CentreSide, GateSplitCall, SiteAlgebra};
use crate::{CpuAlgebra, CpuAlgebraError};
use dense_linalg::SvdError;
use num_complex::Complex64;

/// A pair with a value that is not finite, as a fault upstream could leave:
/// the split reports the SVD's failure, with the gated pair's shape, rather
/// than spreading the value through the state.
#[test]
fn a_split_whose_svd_fails_reports_the_failure() {
    let (l, m, r) = (2, 3, 1);
    let mut a = random(2 * l, m, 22).elements().to_vec();
    a[1] = c(f64::NAN, 0.0);
    let b = random(m, 2 * r, 23).elements().to_vec();
    let call = GateSplitCall {
        left: &a,
        right: &b,
        left_extent: l,
        bond: m,
        right_extent: r,
        gate: identity_gate(),
        max_extent: usize::MAX,
        cutoff: 0.0,
        centre: CentreSide::Left,
    };
    let error = CpuAlgebra
        .gate_split(&call)
        .expect_err("a value that is not finite");
    assert_eq!(
        error,
        CpuAlgebraError::Svd(SvdError::FailedChecks { rows: 4, cols: 2 })
    );
}

/// A site of a norm far from 1, as a caller outside the engine may pass:
/// the split gives the outcome of the same pair at scale 1, bit for bit.
/// The split keeps only the ratios of the pair's singular values, so its
/// scale cannot matter. The scales are the smallest `f64`, 2⁻¹⁰⁷⁴, whose
/// singular values the SVD alone could not check, and 2¹⁰²³, whose
/// largest singular value, √3 times larger, it could not store. The pair's
/// elements are 0, ±1 and ±i times the scale, all exact.
#[test]
fn a_split_gives_the_same_outcome_at_any_scale() {
    let at_one = split_of_scaled_pair(1.0);
    for scale in [f64::from_bits(1), f64::from_bits(2046 << 52)] {
        assert_eq!(split_of_scaled_pair(scale), at_one, "at scale {scale:e}");
    }
}

/// The bond, sites and retained fraction of the split of a 2 × 2 gated
/// pair whose left site is `scale` times one of 0, ±1 and ±i elements, and
/// whose right site is the identity.
fn split_of_scaled_pair(scale: f64) -> (usize, Vec<Complex64>, Vec<Complex64>, f64) {
    let left = [c(1.0, 1.0), c(1.0, 0.0), c(0.0, 1.0), c(1.0, -1.0)];
    let left: Vec<_> = left.iter().map(|x| x * scale).collect();
    let right = vec![c(1.0, 0.0), c(0.0, 0.0), c(0.0, 0.0), c(1.0, 0.0)];
    let outcome = CpuAlgebra
        .gate_split(&GateSplitCall {
            left: &left,
            right: &right,
            left_extent: 1,
            bond: 2,
            right_extent: 1,
            gate: identity_gate(),
            max_extent: usize::MAX,
            cutoff: 0.0,
            centre: CentreSide::Right,
        })
        .expect("a finite pair, not zero");
    (
        outcome.bond,
        outcome.left,
        outcome.right,
        outcome.retained_fraction,
    )
}
