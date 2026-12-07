// Copyright (c) Microsoft Corporation.
// Licensed under the MIT License.

//! The promise of [`singular_values`]: the values of the matrix, each to a
//! small multiple of ε‖X‖ on the small matrices here, whatever their shape
//! and however their values are spread; and a NaN value, not a hang, for a
//! matrix with a NaN. Then the two rules its steps rely on: the phase
//! factor they turn by is a unit, and so a pair rotation keeps the pair's
//! norm, even where the numbers are subnormal or near overflow.

use super::{PairRotation, phase_factor, singular_values};
use num_complex::Complex64;

/// The entries of the `size` × `size` unitary D·H·D', H the Hadamard
/// matrix scaled by 1/√size and D, D' diagonal phases set by `twist`, so
/// that its entries are complex. `size` is a power of two: H is
/// Sylvester's, whose entry's sign is the parity of `row & col`, and it is
/// unitary only at those sizes.
fn unitary(size: usize, twist: f64) -> Vec<Vec<Complex64>> {
    let scale = 1.0 / f64::from(u32::try_from(size).expect("a small size")).sqrt();
    let phase = |index: usize, factor: f64| {
        Complex64::from_polar(
            1.0,
            twist * factor * f64::from(u32::try_from(index).expect("small")),
        )
    };
    (0..size)
        .map(|row| {
            (0..size)
                .map(|col| {
                    let sign = if (row & col).count_ones() % 2 == 0 {
                        1.0
                    } else {
                        -1.0
                    };
                    phase(row, 1.0) * phase(col, 0.7) * (sign * scale)
                })
                .collect()
        })
        .collect()
}

/// The rows of U·diag(`values`)·V, U the `values.len()`-square unitary and
/// V the first `values.len()` rows of the `width`-square one: a matrix
/// whose singular values are `values`, exactly up to the rounding of its
/// entries.
fn matrix_with_values(values: &[f64], width: usize) -> Vec<Vec<Complex64>> {
    let (u, v) = (unitary(values.len(), 0.3), unitary(width, 1.1));
    (0..values.len())
        .map(|row| {
            (0..width)
                .map(|col| {
                    values
                        .iter()
                        .enumerate()
                        .map(|(k, &value)| u[row][k] * value * v[k][col])
                        .sum()
                })
                .collect()
        })
        .collect()
}

/// The product of two matrices given as rows.
fn product(left: &[Vec<Complex64>], right: &[Vec<Complex64>]) -> Vec<Vec<Complex64>> {
    let width = right.first().map_or(0, Vec::len);
    left.iter()
        .map(|row| {
            (0..width)
                .map(|col| row.iter().zip(right).map(|(a, b)| a * b[col]).sum())
                .collect()
        })
        .collect()
}

/// [`matrix_with_values`], mixed on both sides by one more unitary each,
/// so that its singular vectors have no structure the triangularization
/// can align with: the sweeps, not the triangularization, then separate
/// the close values.
fn mixed_matrix_with_values(values: &[f64], width: usize) -> Vec<Vec<Complex64>> {
    let matrix = matrix_with_values(values, width);
    product(
        &product(&unitary(values.len(), 1.9), &matrix),
        &unitary(width, 2.3),
    )
}

/// The transpose of a matrix given as rows: its columns, as rows.
fn transposed(rows: &[Vec<Complex64>]) -> Vec<Vec<Complex64>> {
    let width = rows.first().map_or(0, Vec::len);
    (0..width)
        .map(|col| rows.iter().map(|row| row[col]).collect())
        .collect()
}

/// The values above rounding's level, largest first, and any NaN value.
fn values_above_rounding(rows: Vec<Vec<Complex64>>) -> Vec<f64> {
    let mut values: Vec<f64> = singular_values(rows)
        .expect("a test's matrix fits in memory")
        .into_iter()
        .filter(|&value| value > 1e-14 || value.is_nan())
        .collect();
    values.sort_by(|a, b| b.total_cmp(a));
    values
}

/// Each value is the matrix's, to 1e-14, a small multiple of ε for
/// matrices of norm about 1. The rows:
///
/// - values spread over nine orders, one of them zero, on a wide matrix
///   (4 × 8) and its transpose (8 × 4): rank deficiency and either side
///   the longer;
/// - every value equal (an 8 × 8 unitary scaled by 1/√8), the spectrum of
///   a state of maximal entanglement, on which the sweeps alone converged
///   slowly;
/// - pairs of values 1e-7 apart, on a matrix mixed so that the
///   triangularization leaves each pair's columns far from orthogonal:
///   the sweeps must run until each pair is orthogonal to working
///   precision, since an overlap left at a fraction f of the columns'
///   norms moves such a pair's values by about f times their size;
/// - the zero matrix, which has no value above zero;
/// - the wide spread matrix with a row of zeros before each of its rows,
///   which leaves its values as they are;
/// - a row with a NaN entry: the computation ends, with a NaN value,
///   where a row taken for zeros would give none;
/// - two equal rows (z, s), s = 1/√2 and z = (1 + i)·2⁻¹⁰⁷⁴, whose
///   first entry's parts are the least subnormal: rank 1, its value
///   √2·‖(z, s)‖ = 1 to rounding. It is the cut of H on site 0 and
///   [[z, 1], [1, −z̄]] on site 1, applied to |00⟩ (s·z rounds to z); the
///   reflection's phase, taken as z / |z| with |z| rounded to 2⁻¹⁰⁷⁴, was
///   1 + i, not a unit, so the first row kept a tail and the rank read 2.
#[test]
fn the_values_are_the_matrix_singular_values() {
    let zero = Complex64::new(0.0, 0.0);
    let least_subnormal = f64::from_bits(1);
    let s = std::f64::consts::FRAC_1_SQRT_2;
    let subnormal_row = vec![
        Complex64::new(least_subnormal, least_subnormal),
        Complex64::new(s, 0.0),
    ];
    let spread = matrix_with_values(&[0.8, 0.6, 1e-9, 0.0], 8);
    let interleaved = spread
        .iter()
        .flat_map(|row| [vec![zero; 8], row.clone()])
        .collect();
    let flat = matrix_with_values(&[1.0 / 8f64.sqrt(); 8], 8);
    let clustered_values = [0.5, 0.5 - 1e-7, 0.4, 0.4 - 1e-7, 0.3, 0.2, 0.1, 0.0];
    let clustered = mixed_matrix_with_values(&clustered_values, 8);
    let with_nan = vec![vec![Complex64::new(f64::NAN, 0.0), zero]];
    let rows = [
        ("spread, wide", spread.clone(), vec![0.8, 0.6, 1e-9]),
        ("spread, tall", transposed(&spread), vec![0.8, 0.6, 1e-9]),
        ("flat", flat, vec![1.0 / 8f64.sqrt(); 8]),
        ("clustered", clustered, clustered_values[..7].to_vec()),
        ("zero", vec![vec![zero; 4]; 2], vec![]),
        ("rows of zeros between", interleaved, vec![0.8, 0.6, 1e-9]),
        ("a NaN", with_nan, vec![f64::NAN]),
        (
            "equal rows, a subnormal entry",
            vec![subnormal_row; 2],
            vec![1.0],
        ),
    ];
    for (scenario, matrix, expected) in rows {
        let values = values_above_rounding(matrix);
        assert_eq!(values.len(), expected.len(), "{scenario}: {values:?}");
        for (value, want) in values.iter().zip(&expected) {
            let agree = (value - want).abs() < 1e-14 || (value.is_nan() && want.is_nan());
            assert!(agree, "{scenario}: {values:?}");
        }
    }
}

/// The phase factor of z is the unit number with z's argument, to
/// rounding, and 1 for zero, at every scale of z's parts. The rows, with
/// m = 2⁻¹⁰⁷⁴ the least subnormal:
///
/// - (1 + i)·m, whose modulus rounds to m, so z / |z| would be 1 + i;
/// - m + 3i·m, the parts unequal subnormals: (1 + 3i) / √10;
/// - 3 + 4i, a normal number: 0.6 + 0.8i;
/// - (1 + i)·[`f64::MAX`], whose modulus overflows, so z / |z| would be 0;
/// - −[`f64::MAX`], a real number at the limit: −1;
/// - zero, whose argument is taken as 0: 1.
#[test]
fn a_phase_factor_is_the_unit_number_with_its_argument() {
    let m = f64::from_bits(1);
    let diagonal = Complex64::new(1.0, 1.0) / 2f64.sqrt();
    let rows = [
        ("least subnormal parts", Complex64::new(m, m), diagonal),
        (
            "unequal subnormal parts",
            Complex64::new(m, 3.0 * m),
            Complex64::new(1.0, 3.0) / 10f64.sqrt(),
        ),
        ("normal", Complex64::new(3.0, 4.0), Complex64::new(0.6, 0.8)),
        (
            "near overflow",
            Complex64::new(f64::MAX, f64::MAX),
            diagonal,
        ),
        (
            "negative, at the limit",
            Complex64::new(-f64::MAX, 0.0),
            Complex64::new(-1.0, 0.0),
        ),
        ("zero", Complex64::new(0.0, 0.0), Complex64::new(1.0, 0.0)),
    ];
    for (scenario, z, expected) in rows {
        let factor = phase_factor(z);
        assert!((factor - expected).norm() < 1e-15, "{scenario}: {factor}");
    }
}

/// A pair rotation keeps the pair's total squared norm, as a unitary map
/// does, even where the columns' overlap has subnormal parts. The columns
/// x = (2⁻⁵³⁷) and y = ((1 + i)·2⁻⁵³⁷) have squared norms 2⁻¹⁰⁷⁴ and
/// 2⁻¹⁰⁷³ and overlap xᴴy = (1 + i)·2⁻¹⁰⁷⁴, whose modulus rounds to
/// 2⁻¹⁰⁷⁴: a phase taken as overlap / |overlap| was 1 − i, of modulus √2.
/// The rotation is applied to the pair scaled by 2⁵³⁷, x = (1) and
/// y = (1 + i), so that the norms it returns are normal numbers: 1 + 2.
#[test]
fn a_pair_rotation_keeps_the_pair_norm_when_the_overlap_is_subnormal() {
    let least_subnormal = f64::from_bits(1);
    let overlap = Complex64::new(least_subnormal, least_subnormal);
    let rotation =
        PairRotation::orthogonalizing(least_subnormal, 2.0 * least_subnormal, overlap, 1)
            .expect("the columns are not orthogonal: their overlap is not zero");
    let mut x = [Complex64::new(1.0, 0.0)];
    let mut y = [Complex64::new(1.0, 1.0)];
    let (alpha, beta) = rotation.apply(&mut x, &mut y);
    assert!((alpha + beta - 3.0).abs() < 1e-14, "{alpha} + {beta}");
}
