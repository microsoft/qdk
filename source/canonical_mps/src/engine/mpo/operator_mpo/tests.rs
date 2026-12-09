// Copyright (c) Microsoft Corporation.
// Licensed under the MIT License.

//! The operator's rank: the singular values a window's operator keeps
//! when it is factored, those above its rank cutoff times the largest,
//! at least one, the rank cutoff being rounding's size.

use super::{OperatorMpo, kept_operator_bond};
use crate::engine::cutoffs::operator_rank_cutoff;
use crate::engine::tests::cry;

/// An operator's singular values, largest first, keep the bond the values
/// above the rank cutoff times the largest give. Each row: the values, the
/// rank cutoff and the bond.
///
/// - `[2, 2.2e-12]` at `1e-12`: the second is above `2e-12`, so 2.
/// - `[2, 2e-12]` at `1e-12`: the second is at the cutoff, `2 · 1e-12`
///   being exactly `2e-12` in `f64`, and at it is dropped, so 1.
/// - `[2, 1.8e-12]` at `1e-12`: the second is above `1e-12` but below
///   `2e-12`, so 1. A cutoff not scaled by the largest would keep it.
/// - `[1, 0.5, 1e-13]` at `1e-12`: the third is below `1e-12`, so 2.
/// - `[0]`: none is above the cutoff, but the bond is at least 1.
/// - `[1, 1e-15]` and `[1, 8e-16]` at the rank cutoff of a 4 × 4 operator,
///   `4ε` (about `8.9e-16`): the first's second value is above it, so 2;
///   the second's is rounding, so 1.
/// - `[1, 2e-15]` at the rank cutoff of a 4 × 16 operator, and of a 16 × 4
///   one: the longer side's, `16ε` (about `3.6e-15`), so 1. The shorter
///   side's, `4ε`, would keep it.
#[test]
fn keeps_the_operator_values_above_the_rank_cutoff_times_the_largest() {
    let of_4_by_4 = operator_rank_cutoff(4, 4);
    let rows: [(&[f64], f64, usize); 9] = [
        (&[2.0, 2.2e-12], 1e-12, 2),
        (&[2.0, 2e-12], 1e-12, 1),
        (&[2.0, 1.8e-12], 1e-12, 1),
        (&[1.0, 0.5, 1e-13], 1e-12, 2),
        (&[0.0], 1e-12, 1),
        (&[1.0, 1e-15], of_4_by_4, 2),
        (&[1.0, 8e-16], of_4_by_4, 1),
        (&[1.0, 2e-15], operator_rank_cutoff(4, 16), 1),
        (&[1.0, 2e-15], operator_rank_cutoff(16, 4), 1),
    ];
    for (values, rank_cutoff, bond) in rows {
        assert_eq!(
            kept_operator_bond(values, rank_cutoff),
            bond,
            "{values:?} at {rank_cutoff:e}"
        );
    }
}

/// A controlled rotation by `1e-12`, as a circuit's small-angle step may
/// apply: its operator keeps a bond of 2, the rank of any controlled
/// rotation, though its second singular value is about `2.5e-13` of the
/// first. Dropping it would leave the rotation alone on the target,
/// controlled by nothing.
#[test]
fn a_controlled_rotation_by_a_tiny_angle_keeps_its_rank() {
    let mpo = OperatorMpo::of(&cry(1e-12), 2).expect("a unitary's SVD");
    assert_eq!(mpo.sites[0].right, 2);
}
