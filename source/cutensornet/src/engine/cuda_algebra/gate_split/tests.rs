// Copyright (c) Microsoft Corporation.
// Licensed under the MIT License.

//! The CUDA algebra's gate split: a report its library could not have made,
//! a cutoff its caller may not ask for, and the values of rounding's size
//! it drops at a cutoff of 0, within the share the contract allows. The
//! report's check is tested
//! directly, at each of its edges; a split is tested once, for reading its
//! report through it. The split's math, and its factors' lengths at the
//! bond kept, are the contract's, checked by the conformance kit
//! (`the_cuda_algebra_conforms`). The split's zero extents are refused as
//! a move's are, tested with them (`cuda_algebra/tests.rs`). The release of
//! what a failed split made is `call_scope/tests.rs`'s.

use super::*;
use crate::engine::{
    cuda_algebra::{
        settings::{DISCARDED_WEIGHT_TOLERANCE, ROUNDING_SHARE},
        tests::{ExpectedRefusal, Split, is_an_invalid_call, one_qubit_split, random_pair, upload},
    },
    tests::algebra_on_the_fake as algebra,
};
use canonical_mps::site_algebra::SiteAlgebra;

/// A split's report: the bond kept, the values its SVD had, the weight it
/// discarded.
fn report(reduced_extent: i64, full_extent: i64, discarded_weight: f64) -> SvdTruncation {
    SvdTruncation {
        reduced_extent,
        full_extent,
        discarded_weight,
    }
}

/// A library's report of a split is checked before the algebra reads the
/// factors: a report it could not have made is refused as invalid, rather
/// than read past the factors or returned as a retained fraction outside
/// `(0, 1]`. Cases, each on a split that may keep at most 4 values: a bond
/// of none or more than that (though no more than the SVD had); a bond
/// above the values the SVD had; a weight just below the tolerance, or
/// further, of 1, or NaN.
#[test]
fn an_impossible_split_report_is_refused() {
    let below_the_tolerance = (-DISCARDED_WEIGHT_TOLERANCE).next_down();
    for (case, truncation) in [
        ("no bond", report(-1, 8, 0.0)),
        ("no bond", report(0, 8, 0.0)),
        ("a bond above the largest", report(5, 8, 0.0)),
        ("a bond above the full extent", report(3, 2, 0.0)),
        (
            "a weight below the tolerance",
            report(2, 4, below_the_tolerance),
        ),
        ("a weight below the tolerance", report(2, 4, -1e-3)),
        ("a weight of 1", report(2, 4, 1.0)),
        ("a weight that is NaN", report(2, 4, f64::NAN)),
    ] {
        let checked = checked_truncation(truncation, 4);
        assert!(
            matches!(checked, Err(CudaAlgebraError::InvalidNativeResult { .. })),
            "{case}, {truncation:?}: {checked:?}"
        );
    }
}

/// A report the library could have made is read as it says, at each edge
/// of what it may say, on a split that may keep at most 4 values: a bond
/// of 1, and of 4 with the SVD's every value kept; a weight of 0, and just
/// below 1.
#[test]
fn a_possible_split_report_is_read_as_it_says() {
    let almost_all = 1.0_f64.next_down();
    for (truncation, read) in [
        (report(1, 8, 0.0), (1, 0.0)),
        (report(4, 4, 0.0), (4, 0.0)),
        (report(2, 4, almost_all), (2, almost_all)),
    ] {
        let checked = checked_truncation(truncation, 4);
        assert_eq!(checked.ok(), Some(read), "{truncation:?}");
    }
}

/// A weight rounded below zero is read as nothing discarded, up to the
/// tolerance. The rows: the report an A100 gave for a split that
/// discarded nothing, a representative negative report, and the
/// acceptance boundary, the tolerance itself.
#[test]
fn a_weight_rounded_below_zero_is_read_as_nothing_discarded() {
    let observed_on_an_a100 = -2.220_446_049_250_313e-16;
    let representative_negative_report = -4096.0 * f64::EPSILON;
    for discarded_weight in [
        observed_on_an_a100,
        representative_negative_report,
        -DISCARDED_WEIGHT_TOLERANCE,
    ] {
        let checked = checked_truncation(report(2, 4, discarded_weight), 4);
        assert_eq!(checked.ok(), Some((2, 0.0)), "{discarded_weight:e}");
    }
}

/// A split asked to keep at most 4 values checks its library's report
/// against that bound, and returns the bond reported and the share of the
/// weight not discarded: a report of a bond of 5 is refused, and one of a
/// bond of 2, discarding a quarter of the weight, returns 2 and 3/4.
#[test]
fn a_split_reads_its_report_against_the_bond_it_may_keep() {
    let refused = split_reported_as(report(5, 8, 0.0));
    assert!(
        matches!(refused, Err(CudaAlgebraError::InvalidNativeResult { .. })),
        "{refused:?}"
    );
    let kept = split_reported_as(report(2, 4, 0.25)).expect("a report the library could make");
    assert_eq!(kept, (2, 0.75));
}

/// Splits a random pair of `[2, 2, 2]` sites, keeping at most 4 values,
/// its library reporting `truncation`: the bond kept and the retained
/// fraction, or the split's failure.
fn split_reported_as(truncation: SvdTruncation) -> Result<(usize, f64), CudaAlgebraError> {
    let (algebra, libraries) = algebra();
    let (a, b) = random_pair(2, 2, 2, 17);
    libraries.misreport_truncation(truncation);
    let split = Split {
        max_extent: 4,
        ..Split::untruncated(&a, &b, [2, 2, 2])
    };
    split
        .on(&algebra)
        .map(|kept| (kept.bond, kept.retained_fraction))
}

/// At a cutoff of 0, cuTensorNet's discarded-weight cutoff drops nothing,
/// and its SVD gives values of rounding's size where `θ`'s exact ones are
/// zero, as the fake's does. So the split also asks cuTensorNet to drop
/// the values below `θ`'s numerical-rank threshold, and at a cutoff of 0
/// its bond is `θ`'s rank, not the most it may keep. The rows are
/// normalized pairs `[2, m, 2]` under the identity gate, whose `θ` has
/// known singular values ([`pair_of_spectrum`]), so its rank is `m`, below
/// the most the split may keep (4): `[1]` (rank 1) and `[0.8, 0.6]`
/// (rank 2).
#[test]
fn a_split_at_a_cutoff_of_0_keeps_a_rank_deficient_pairs_rank() {
    let (algebra, _libraries) = algebra();
    for spectrum in [&[1.0][..], &[0.8, 0.6]] {
        let m = spectrum.len();
        let (a, b) = pair_of_spectrum(2, 2, spectrum);
        let split = Split {
            gate: identity_gate(),
            ..Split::untruncated(&a, &b, [2, m, 2])
        };
        let kept = split.on(&algebra).expect("the split runs");
        assert_eq!(kept.bond, m, "{spectrum:?}");
    }
}

/// A pair `[left, 2, bond]` and `[bond, 2, right]`, `bond` the
/// spectrum's length (at most `2·left` and `2·right`), whose product `θ`
/// has `spectrum` for its singular values. Read as a `2·left × bond`
/// matrix, A's columns are the first `bond` unit vectors; read as a
/// `bond × 2·right` matrix, B holds the spectrum on its diagonal. A
/// spectrum whose squares sum to 1 makes a normalized state.
fn pair_of_spectrum(
    left: usize,
    right: usize,
    spectrum: &[f64],
) -> (Vec<Complex64>, Vec<Complex64>) {
    let bond = spectrum.len();
    let mut site_a = vec![Complex64::ZERO; left * 2 * bond];
    let mut site_b = vec![Complex64::ZERO; bond * 2 * right];
    for (index, &value) in spectrum.iter().enumerate() {
        site_a[index + 2 * left * index] = Complex64::ONE;
        site_b[index + bond * index] = Complex64::new(value, 0.0);
    }
    (site_a, site_b)
}

/// The two-qubit identity, row-major.
fn identity_gate() -> [Complex64; 16] {
    std::array::from_fn(|entry| {
        if entry % 5 == 0 {
            Complex64::ONE
        } else {
            Complex64::ZERO
        }
    })
}

/// Whatever its cutoff, a split drops the values below its numerical-rank
/// threshold, and the contract lets it drop no more than
/// `ROUNDING_SHARE` of the squares so. A split of `n` values keeps the
/// largest, so it drops at most `n - 1`, each below the threshold `c`
/// times the largest, a share below `(n - 1)·c²`: the threshold keeps that
/// within `ROUNDING_SHARE`. The rows, each with its `n`, the least of
/// `2l`, `2r` and `4m`, partition the pairs: small, where `max(2l, 2r)·ε`
/// is within the share (`[4, 3, 2]`, `n` = 4); very tall
/// (`[2¹⁸, 4, 2]`, `n` = 4, where `2¹⁹·ε = 2⁻³³` would let three values of
/// `3·2⁻³⁵` of the largest go, 2.3e-20 of the squares); and very large
/// (`[4096, 2048, 4096]`, `n` = 8,192, where `8192·ε` would give
/// 2.7e-20). The fake's split cannot run the last two in a test: its dense
/// SVD would factor a matrix of side 2¹⁹, and one of side 8,192.
#[test]
fn the_numerical_rank_threshold_drops_at_most_roundings_share() {
    for (pair, values) in [
        ([4, 3, 2], 4.0),
        ([1 << 18, 4, 2], 4.0),
        ([4096, 2048, 4096], 8192.0),
    ] {
        let threshold = numerical_rank_cutoff(pair);
        let dropped_at_most = values - 1.0;
        assert!(
            dropped_at_most * threshold * threshold <= ROUNDING_SHARE,
            "{pair:?}: a threshold of {threshold:e} over {values} values"
        );
    }
}

/// A split asks cuTensorNet for the capped threshold, not only computes
/// it: on a very tall pair `[2¹⁸, 4, 2]`, where the cap binds (4 values,
/// a cap of `√(ROUNDING_SHARE / 4)` = 5e-11, below `2¹⁹·ε` = 2⁻³³), the
/// relative cutoff its SVD configuration receives is
/// [`numerical_rank_cutoff`]'s. The fake cannot run a split this tall, so
/// the split is stopped once configured, at the workspace's sizing.
#[test]
fn a_split_asks_cutensornet_for_the_capped_numerical_rank_threshold() {
    let (algebra, libraries) = algebra();
    let pair = [1 << 18, 4, 2];
    let threshold = numerical_rank_cutoff(pair);
    assert!(threshold < 2.0_f64.powi(-33), "precondition: the cap binds");
    let (a, b) = pair_of_spectrum(pair[0], pair[2], &[1.0, 0.0, 0.0, 0.0]);
    libraries.fail("gate_split_workspace_sizes", 1);
    let split = Split {
        gate: identity_gate(),
        ..Split::untruncated(&a, &b, pair)
    };
    assert!(split.on(&algebra).is_err(), "precondition: stopped");
    assert_eq!(libraries.relative_cutoffs(), [threshold]);
}

/// A cutoff is the largest share of the squared singular values a split
/// may drop, which `GateSplitCall`'s contract asks in `[0, 1)`. A split
/// asked for another is a defect of its caller, refused before it makes
/// any native object, the refusal naming the cutoff. The refused rows
/// partition the cutoffs outside the range: below 0 (the largest such), 1,
/// above 1, and NaN. A split at either edge of the range, 0 and the
/// largest cutoff below 1, runs.
#[test]
fn a_cutoff_not_in_0_to_1_is_refused() {
    let (algebra, libraries) = algebra();
    let (a, b) = random_pair(1, 1, 1, 5);
    let (left, right) = (upload(&algebra, &a), upload(&algebra, &b));
    let split_at = |cutoff| Split {
        cutoff,
        ..one_qubit_split(&a, &b)
    };
    let refusal = ExpectedRefusal::before_any_native_object(&libraries, is_an_invalid_call);
    for (case, cutoff) in [
        ("below 0", 0.0_f64.next_down()),
        ("1", 1.0),
        ("above 1", 1.5),
        ("NaN", f64::NAN),
    ] {
        let refused = refusal.assert_refuses(case, || {
            algebra
                .gate_split(&split_at(cutoff).call(&left, &right))
                .map(drop)
        });
        assert!(
            refused.to_string().contains("cutoff"),
            "{case}: the refusal names the cutoff: {refused}"
        );
    }
    for cutoff in [0.0, 1.0_f64.next_down()] {
        let split = algebra.gate_split(&split_at(cutoff).call(&left, &right));
        assert!(split.is_ok(), "{cutoff:e}: {split:?}");
    }
}
