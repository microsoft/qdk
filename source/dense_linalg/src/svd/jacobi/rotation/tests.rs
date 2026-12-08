// Copyright (c) Microsoft Corporation.
// Licensed under the MIT License.

//! The tests of `Rotation` (`svd::jacobi::rotation`), on hand-made pairs:
//! at any coupling, a subnormal or an infinite one included, a rotation's
//! phase makes the pair's inner product real and positive, and the
//! rotation is unitary.

use super::{ColumnPair, Rotation, phase_making_product_real};
use crate::scaling::largest_part;
use num_complex::Complex64;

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

/// A rotation's phase `φ` makes the pair's inner product `z = w_p† w_q`
/// real and positive, and the rotation is unitary, whatever the coupling
/// it was found from. Both read `φ`: `z·φ` must be `|z|`, and, applied to
/// the one-entry columns `w_p = 0`, `w_q = 1`, the rotation leaves
/// `|−s·φ|² + |c·φ|² = |φ|²`, which must be 1. Each is checked to within
/// `4ε`, `z` divided by its largest part, so that a subnormal `z` is
/// checked to rounding too. One row per inner product `z`:
///
/// - `1 + i`, a normal coupling;
/// - `t + it` and `3t + it`, `t` the smallest subnormal: the coupling,
///   rounded to a subnormal, is `t` or `3t`, and dividing the product by
///   it would give a phase of modulus `√2` or `√10 / 3`;
/// - `m + im`, `m = 0.8·f64::MAX`: the coupling overflows to infinity, and
///   dividing the product by it would give a phase of 0.
#[test]
fn a_rotation_makes_the_product_real_and_is_unitary_at_any_coupling() {
    let t = f64::from_bits(1);
    let m = 0.8 * f64::MAX;
    let rows = [
        ("1 + i", (1.0, 1.0)),
        ("t + it", (t, t)),
        ("3t + it", (3.0 * t, t)),
        ("m + im", (m, m)),
    ];
    for (scenario, (re, im)) in rows {
        let pair = pair_with_product(re, im);
        let product = Complex64::new(re, im);
        let scaled = product / largest_part(&[product]);
        let made_real = scaled * phase_making_product_real(&pair);
        assert!(
            (made_real - scaled.norm()).norm() <= 4.0 * f64::EPSILON * scaled.norm(),
            "{scenario}: the phase turns the product into {made_real}, \
             not its modulus {}",
            scaled.norm()
        );
        let rotation = Rotation::making_orthogonal(&pair);
        let mut columns = [0.0, 0.0, 1.0, 0.0];
        rotation.apply(&mut columns, 1, 0, 1);
        let norm_sqr = columns.iter().map(|x| x * x).sum::<f64>();
        assert!(
            (norm_sqr - 1.0).abs() <= 4.0 * f64::EPSILON,
            "{scenario}: the turned columns' squared norm is {norm_sqr}"
        );
    }
}
