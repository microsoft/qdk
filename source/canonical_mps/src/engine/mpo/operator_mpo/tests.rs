// Copyright (c) Microsoft Corporation.
// Licensed under the MIT License.

//! The operator's rank: the singular values a window's operator keeps
//! when it is factored, those above its rank cutoff times the largest,
//! at least one, the rank cutoff being rounding's size.

use super::{OperatorMpo, kept_operator_bond};
use crate::engine::cutoffs::operator_rank_cutoff;
use crate::engine::tests::cry;

/// An operator's singular values, largest first, keep the bond the values
/// above the rank cutoff times the largest give, at least 1. Each row: the
/// values, the rank cutoff and the bond. The rows partition the smaller
/// values against the cutoff times the largest:
///
/// - above it (`[2, 2.2e-12]` at `1e-12`: 2), exactly at it (`[2, 2e-12]`:
///   dropped, 1), between the cutoff and the cutoff times the largest
///   (`[2, 1.8e-12]`: 1), and below it among several (`[1, 0.5, 1e-13]`:
///   2);
/// - none above it (`[0]`: 1);
/// - at the rank cutoff of an operator, square (4 × 4, `4ε`: `[1, 1e-15]`
///   keeps 2, `[1, 8e-16]` 1) or not (4 × 16 and 16 × 4, the longer side's
///   `16ε`: `[1, 2e-15]` keeps 1).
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
/// rotation, though its second singular value is far below the first.
#[test]
fn a_controlled_rotation_by_a_tiny_angle_keeps_its_rank() {
    let mpo = OperatorMpo::of(&cry(1e-12), 2).expect("a unitary's SVD");
    assert_eq!(mpo.sites[0].right, 2);
}
