// Copyright (c) Microsoft Corporation.
// Licensed under the MIT License.

//! The tests of `Rotation` (`svd::jacobi::rotation`), on hand-made pairs:
//! a rotation is unitary at any coupling, a subnormal one included.

use super::{ColumnPair, Rotation};

/// The pair of two columns of squared norm 1 whose inner product is
/// `(re, im)`, as the rotations read it.
fn pair_with_product(re: f64, im: f64) -> ColumnPair {
    ColumnPair {
        p_norm_sqr: 1.0,
        q_norm_sqr: 1.0,
        inner_product: (re, im),
        coupling: re.hypot(im),
    }
}

/// A rotation is unitary, so the columns it turns keep their Frobenius
/// norm, whatever the coupling it was found from. Applied to the
/// one-entry columns `w_p = 0`, `w_q = 1`, it leaves
/// `|−s·φ|² + |c·φ|² = |φ|²`, which must be 1 to within `4ε`. One row per
/// inner product `w_p† w_q`:
///
/// - `1 + i`, a normal coupling;
/// - `t + it` and `3t + it`, `t` the smallest subnormal: the coupling,
///   rounded to a subnormal, is `t` or `3t`, and dividing the product by
///   it would give a phase of modulus `√2` or `√10 / 3`.
#[test]
fn a_rotation_is_unitary_at_any_coupling() {
    let t = f64::from_bits(1);
    let rows = [
        ("1 + i", (1.0, 1.0)),
        ("t + it", (t, t)),
        ("3t + it", (3.0 * t, t)),
    ];
    for (scenario, (re, im)) in rows {
        let rotation = Rotation::making_orthogonal(&pair_with_product(re, im));
        let mut columns = [0.0, 0.0, 1.0, 0.0];
        rotation.apply(&mut columns, 1, 0, 1);
        let norm_sqr = columns.iter().map(|x| x * x).sum::<f64>();
        assert!(
            (norm_sqr - 1.0).abs() <= 4.0 * f64::EPSILON,
            "{scenario}: the turned columns' squared norm is {norm_sqr}"
        );
    }
}
