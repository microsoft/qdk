// Copyright (c) Microsoft Corporation.
// Licensed under the MIT License.

//! What the CPU algebra's gate split promises beyond `SiteAlgebra`'s
//! contract: it reports a failed SVD, and a pair multiplied by a power of
//! two gives the same outcome, to rounding, while the product of the
//! sites and the gate neither overflows nor loses digits to underflow.

use crate::cpu_algebra::tests::c;
use crate::site_algebra::conformance::inputs::{identity_gate, random};
use crate::site_algebra::{CentreSide, GateSplitCall, SiteAlgebra};
use crate::{CpuAlgebra, CpuAlgebraError};
use dense_linalg::SvdError;
use num_complex::Complex64;

/// A pair with a value that is not finite, as a fault upstream could leave:
/// the split reports the SVD's failure, with the gated pair's shape, rather
/// than spreading the value through the state. The rows: a NaN among
/// random values, and a NaN alone among zeros, whose largest part reads 0
/// and so takes the path of a zero pair.
#[test]
fn a_split_whose_svd_fails_reports_the_failure() {
    let (l, m, r) = (2, 3, 1);
    let mut random_with_nan = random(2 * l, m, 22).elements().to_vec();
    random_with_nan[1] = c(f64::NAN, 0.0);
    let mut nan_alone = vec![c(0.0, 0.0); 2 * l * m];
    nan_alone[1] = c(f64::NAN, 0.0);
    let b = random(m, 2 * r, 23).elements().to_vec();
    for a in [random_with_nan, nan_alone] {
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
            CpuAlgebraError::Svd(SvdError::FailedChecks { rows: 4, cols: 2 }),
            "{a:?}"
        );
    }
}

/// A gated pair of a norm far from 1, as a caller outside the engine may
/// pass: the pair multiplied by a power of two gives the outcome of the
/// pair itself, to rounding. The split keeps only the ratios of the pair's
/// singular values, and dividing by a power of two keeps the pair's
/// digits, so its scale cannot matter beyond rounding. The scales are the
/// smallest `f64`, 2⁻¹⁰⁷⁴, whose singular values the SVD alone could not
/// check, and 2¹⁰²³, whose largest singular value, √5 times larger, it
/// could not store. The pair's elements are 0, ±1 and ±i times the scale,
/// all exact, and its right site is the identity, so the gated pair is the
/// left site, computed without overflow or loss to underflow at either
/// scale.
#[test]
fn a_split_gives_the_same_outcome_at_any_power_of_two_scale() {
    let at_one = split_of_scaled_pair(1.0);
    for scale in [f64::from_bits(1), f64::from_bits(2046 << 52)] {
        let scaled = split_of_scaled_pair(scale);
        assert_eq!(scaled.0, at_one.0, "the bond at scale {scale:e}");
        let sites = scaled.1.iter().chain(&scaled.2);
        let sites_at_one = at_one.1.iter().chain(&at_one.2);
        for (x, y) in sites.zip(sites_at_one) {
            assert!(
                (x - y).norm() <= ROUNDING,
                "at scale {scale:e}: {x} for {y}"
            );
        }
        let fraction = (scaled.3 - at_one.3).abs();
        assert!(fraction <= ROUNDING, "at scale {scale:e}: {scaled:?}");
    }
}

/// How far an element of a new site, or the retained fraction, may move
/// with the pair's scale: a few roundings of the elements, which are near
/// 1.
const ROUNDING: f64 = 1e-14;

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
