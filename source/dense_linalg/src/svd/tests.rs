// Copyright (c) Microsoft Corporation.
// Licensed under the MIT License.

//! The tests of `svd`.

/// The SVD gives back the matrix with orthonormal factors and
/// nonincreasing values, and leaves out only the values of rounding.
mod decomposition {
    use crate::test_utils::{SHAPES, check_svd, matrix, naive_product};
    use crate::{Matrix, Qr, Svd};
    use num_complex::Complex64;

    /// Random matrices of every shape up to 128 × 128, complex and one
    /// real, come back with one value per column of the smaller side. From
    /// 48 columns or rows, they are full rank and far from orthogonal, as
    /// the splits of deep circuits are.
    #[test]
    fn gives_back_every_shape_with_orthonormal_factors() {
        let larger = [(128, 128), (64, 128), (96, 48), (48, 96), (2, 2)];
        let mut cases: Vec<Matrix> = (1..)
            .zip(SHAPES.iter().chain(&larger))
            .map(|(seed, &(rows, cols))| matrix(rows, cols, seed))
            .collect();
        let a = matrix(64, 64, 2);
        cases.push(Matrix::from_fn(64, 64, |i, j| {
            Complex64::new(a.elements()[i + 64 * j].re, 0.0)
        }));
        for a in cases {
            let (rows, cols) = (a.rows(), a.cols());
            let values = check_svd(&a);
            assert_eq!(values.len(), rows.min(cols), "{rows} × {cols}");
        }
    }

    /// Rank-deficient matrices, as an MPS simulation meets them all the
    /// time, come back with exactly `rank` values: `U·diag(√½, …, 0, …)·V`
    /// gives √½ `rank` times; a product of `rows × rank` and `rank × cols`
    /// factors gives `rank` values (128 × 128 of rank 64: a split at bond
    /// 64); the zero matrix gives one value, 0; and
    /// [`with_small_genuine_entries`] gives √½ twice, where a count of
    /// elimination pivots finds rank 3.
    #[test]
    fn gives_back_a_rank_deficient_matrix_with_exactly_its_rank_values() {
        for (rows, cols) in [(4, 3), (3, 4)] {
            let zero = Matrix::from_fn(rows, cols, |_, _| Complex64::new(0.0, 0.0));
            assert_eq!(check_svd(&zero), [0.0], "{rows} × {cols}");
        }
        let half = 0.5_f64.sqrt();
        let mut products = Vec::new();
        for (seed, case) in (0_u64..60).zip(0_usize..) {
            let n = 2 + case % 15;
            let rank = 1 + (case / 15) % n;
            let values = check_svd(&with_repeated_value(n, rank, half, seed));
            assert_eq!(values.len(), rank, "n {n}, rank {rank}: {values:?}");
            assert!(
                values.iter().all(|s| (s - half).abs() < 1e-13),
                "n {n}, rank {rank}: {values:?}"
            );
            let (rows, cols) = (n + case % 3, n + (case / 3) % 3);
            products.push((rows, cols, rank, 3 * seed + 1, 3 * seed + 2));
        }
        let values = check_svd(&with_small_genuine_entries(1e-8));
        assert_eq!(values.len(), 2, "small genuine entries: {values:?}");
        assert!(
            values.iter().all(|s| (s - half).abs() < 1e-13),
            "small genuine entries: {values:?}"
        );
        // faer 0.24.4's default SVD diagonalizes by divide and conquer from
        // size 128. On this product it returned a spurious singular value
        // of 2.4e-4 where the matrix has 0, and an entry error of 4e-5,
        // without reporting a failure.
        products.push((128, 128, 64, 1, 101));
        for (rows, cols, rank, left_seed, right_seed) in products {
            let product = naive_product(
                matrix(rows, rank, left_seed).view(),
                matrix(rank, cols, right_seed).view(),
            );
            let values = check_svd(&product);
            assert_eq!(
                values.len(),
                rank,
                "{rows} × {cols}, rank {rank}: {values:?}"
            );
        }
    }

    /// The SVD leaves out only the values within `max(m, n) · ε` times the
    /// largest, at any scale: on a diagonal 6 × 5 matrix of values 1 and
    /// one small value, 0.9 · 6ε is left out and 1.1 · 6ε kept, at scales
    /// 1, 1e-100 and 1e100.
    #[test]
    fn leaves_out_small_values_only_within_the_tolerance() {
        let tolerance = 6.0 * f64::EPSILON;
        for exponent in [0, -100, 100] {
            let scale = 10f64.powi(exponent);
            for (small, kept) in [(0.9, 4), (1.1, 5)] {
                let a = Matrix::from_fn(6, 5, |i, j| {
                    let value = if i != j {
                        0.0
                    } else if i == 4 {
                        small * tolerance
                    } else {
                        1.0
                    };
                    Complex64::new(value * scale, 0.0)
                });
                let values = if exponent == 0 {
                    check_svd(&a)
                } else {
                    Svd::of(a.view()).expect("SVD").singular_values
                };
                assert_eq!(
                    values.len(),
                    kept,
                    "small value {small} × 6ε, scale {scale}: {values:?}"
                );
            }
        }
    }

    /// `U·diag(value, …, value, 0, …)·V`, `n × n`, with `rank` copies of
    /// `value` and random unitary `U` and `V` drawn from `seed`.
    fn with_repeated_value(n: usize, rank: usize, value: f64, seed: u64) -> Matrix {
        let u = Qr::of(matrix(n, n, 2 * seed + 1).view()).q;
        let v = Qr::of(matrix(n, n, 2 * seed + 2).view()).q;
        let diagonal = Matrix::from_fn(n, n, |i, j| {
            Complex64::new(if i == j && i < rank { value } else { 0.0 }, 0.0)
        });
        naive_product(naive_product(u.view(), diagonal.view()).view(), v.view())
    }

    /// `(u₁·v₁ᵀ + u₂·v₂ᵀ)/√2`, 4 × 4, with orthonormal pairs
    /// `u₁ = (.36, .48, .48, .64)`, `u₂ = (−.8, 0, .6, 0)`,
    /// `v₁ = (.6, .8, 0, 0)` and `v₂ = (−.8t, .6t, √(1 − t²), 0)`: singular
    /// values √½ twice and 0 twice. With `t` = 1e-8, elimination with
    /// partial pivoting meets a genuine pivot of −9.4e-9, which magnifies
    /// rounding into a third pivot of about 3e-9.
    fn with_small_genuine_entries(t: f64) -> Matrix {
        let left = [[0.36, 0.48, 0.48, 0.64], [-0.8, 0.0, 0.6, 0.0]];
        let right = [
            [0.6, 0.8, 0.0, 0.0],
            [-0.8 * t, 0.6 * t, (1.0 - t * t).sqrt(), 0.0],
        ];
        let half = 0.5_f64.sqrt();
        Matrix::from_fn(4, 4, |i, j| {
            let entry: f64 = left.iter().zip(&right).map(|(u, v)| u[i] * v[j]).sum();
            Complex64::new(entry * half, 0.0)
        })
    }
}

/// What [`Svd::of`](crate::Svd::of) refuses, and how its errors read.
mod errors {
    use crate::test_utils::{matrix, panic_message};
    use crate::{Matrix, Svd, SvdError};
    use num_complex::Complex64;

    /// Each error names the matrix's shape and its own failure.
    #[test]
    fn errors_name_the_shape_and_the_failure() {
        let did_not_converge = SvdError::DidNotConverge { rows: 6, cols: 4 }.to_string();
        let failed_checks = SvdError::FailedChecks { rows: 6, cols: 4 }.to_string();
        for (message, failure) in [(&did_not_converge, "converge"), (&failed_checks, "check")] {
            assert!(message.contains("6 × 4"), "the shape is named: {message}");
            assert!(
                message.contains(failure),
                "the failure is named ({failure}): {message}"
            );
        }
    }

    /// A matrix with no rows or no columns has no singular value: the
    /// SVD panics, naming the shape, rather than answer an empty one.
    #[test]
    fn panics_on_a_matrix_without_elements() {
        for (rows, cols) in [(0, 3), (3, 0)] {
            let message = panic_message(|| {
                let _ = Svd::of(Matrix::new(rows, cols, Vec::new()).view());
            });
            assert!(
                message.contains(&format!("{rows} × {cols}")),
                "the shape is named: {message}"
            );
            assert!(message.contains("empty"), "the fault is named: {message}");
        }
    }

    /// A NaN or infinite entry, real or imaginary, first or last, fails
    /// the checks, on matrices of every shape and on one zero but for the
    /// entry (largest finite entry 0).
    #[test]
    fn fails_on_a_matrix_with_an_entry_that_is_not_finite() {
        let not_finite = [
            Complex64::new(f64::NAN, 0.0),
            Complex64::new(0.0, f64::NAN),
            Complex64::new(f64::INFINITY, 0.0),
            Complex64::new(0.0, f64::NEG_INFINITY),
        ];
        let zero = Matrix::from_fn(6, 4, |_, _| Complex64::new(0.0, 0.0));
        let cases = [(6, 4), (4, 6), (64, 64), (1, 1)]
            .map(|(rows, cols)| matrix(rows, cols, 1))
            .into_iter()
            .chain([zero]);
        for a in cases {
            let (rows, cols) = (a.rows(), a.cols());
            for entry in not_finite {
                for at in [0, rows * cols - 1] {
                    let mut elements = a.elements().to_vec();
                    elements[at] = entry;
                    let a = Matrix::new(rows, cols, elements);
                    let error = Svd::of(a.view())
                        .expect_err(&format!("{entry} at {at} of {rows} × {cols}"));
                    assert_eq!(
                        error,
                        SvdError::FailedChecks { rows, cols },
                        "{entry} at {at} of {rows} × {cols}"
                    );
                }
            }
        }
    }
}

/// The SVD gives the values, to rounding, of the matrices on which
/// general SVDs have failed: degenerate, graded.
mod accuracy {
    use crate::test_utils::{adjoint, check_svd, matrix, naive_product};
    use crate::{Matrix, Qr};
    use num_complex::Complex64;

    /// A degenerate pair, as an MPS simulation meets them: the upper
    /// bidiagonal `[[1, 0, 0], [0, d, ε], [0, 0, d + ulp]]`, `d` = 0.928…,
    /// on which faer 0.24.4's QR algorithm reported no convergence. The SVD
    /// gives the pair to rounding, with and without a phase on each row
    /// (which keeps the values and makes the products complex).
    #[test]
    fn decomposes_degenerate_pairs_to_rounding() {
        let (d, d_next) = (9.282_350_173_388_935e-1, 9.282_350_173_388_936e-1);
        let coupling = f64::EPSILON;
        let entries = [(0, 0, 1.0), (1, 1, d), (1, 2, coupling), (2, 2, d_next)];
        let [larger, smaller] = upper_triangular_values(d, coupling, d_next);
        let expected = [1.0, larger, smaller];
        for phase in [0.0, 0.7] {
            let values = check_svd(&with_row_phases(3, &entries, phase));
            assert_eq!(values.len(), 3, "phase {phase}");
            for (value, expected) in values.iter().zip(expected) {
                assert!(
                    (value - expected).abs() <= 2.0 * f64::EPSILON,
                    "phase {phase}: {values:?} vs {expected}"
                );
            }
        }
    }

    /// The `n × n` matrix of these `(row, column, value)` entries, row `r`
    /// times `e^{i·phase·r}`.
    fn with_row_phases(n: usize, entries: &[(usize, usize, f64)], phase: f64) -> Matrix {
        let mut elements = vec![Complex64::new(0.0, 0.0); n * n];
        for &(row, col, value) in entries {
            #[expect(clippy::cast_precision_loss, reason = "a row index")]
            let row_phase = Complex64::from_polar(1.0, phase * row as f64);
            elements[row + n * col] = row_phase * value;
        }
        Matrix::new(n, n, elements)
    }

    /// The singular values of `[[a, b], [0, e]]`, larger first.
    fn upper_triangular_values(a: f64, b: f64, e: f64) -> [f64; 2] {
        let sum = (a + e).hypot(b);
        let difference = (a - e).hypot(b);
        [f64::midpoint(sum, difference), (sum - difference) / 2.0]
    }

    /// `U·diag(s)·V†` of size 128 with `s` from 1 down to 1e-14
    /// geometrically, on which a one-sided Jacobi without the trim does not
    /// converge in 30 sweeps: every value comes back to rounding of the
    /// largest.
    #[test]
    fn decomposes_a_graded_spectrum_down_to_1e_14() {
        let n = 128;
        #[expect(clippy::cast_precision_loss, reason = "an index")]
        let spectrum: Vec<f64> = (0..n)
            .map(|i| 10_f64.powf(-14.0 * i as f64 / (n - 1) as f64))
            .collect();
        let u = Qr::of(matrix(n, n, 3).view()).q;
        let v = Qr::of(matrix(n, n, 4).view()).q;
        let diagonal = Matrix::from_fn(n, n, |i, j| {
            Complex64::new(if i == j { spectrum[i] } else { 0.0 }, 0.0)
        });
        let a = naive_product(
            naive_product(u.view(), diagonal.view()).view(),
            adjoint(&v).view(),
        );
        let values = check_svd(&a);
        for (i, &expected) in spectrum.iter().enumerate() {
            let value = values.get(i).copied().unwrap_or(0.0);
            assert!(
                (value - expected).abs() < 1e-13,
                "value {i}: {value} vs {expected}"
            );
        }
    }
}

/// The pivoted-QR trim's steps, on hand-made `R` matrices and row norms.
mod trim {
    use crate::Matrix;
    use crate::svd::{count_within_tolerance, row_norms, rows_kept_by_trim, trim_tolerance};
    use crate::test_utils::c;

    /// Each row of `R` is measured by its norm from the diagonal on, not
    /// by its diagonal entry: row 2 has the smaller pivot but the larger
    /// norm.
    ///
    /// ```text
    ///   row 0   3    4i    0     0      norm √(9 + 16)       = 5
    ///   row 1   0    0.75  0     0      norm                 = 0.75
    ///   row 2   0    0     0.6   0.8    norm √(0.36 + 0.64)  = 1
    /// ```
    #[test]
    fn measures_a_row_by_its_norm_not_its_pivot() {
        let r = Matrix::from_fn(3, 4, |i, j| match (i, j) {
            (0, 0) => c(3.0, 0.0),
            (0, 1) => c(0.0, 4.0),
            (1, 1) => c(0.75, 0.0),
            (2, 2) => c(0.6, 0.0),
            (2, 3) => c(0.8, 0.0),
            _ => c(0.0, 0.0),
        });
        let norms = row_norms(&r);
        for (row, (norm, expected)) in norms.iter().zip([5.0, 0.75, 1.0]).enumerate() {
            assert!(
                (norm - expected).abs() <= f64::EPSILON,
                "row {row}: {norms:?}"
            );
        }
    }

    /// The tolerance is `max(m, n) · ε` times the largest row norm,
    /// wherever that row sits: norms 1, 4 and 2 with larger side 6 give
    /// `24ε` (exact).
    #[test]
    fn measures_the_trims_tolerance_against_the_largest_row() {
        assert_eq!(trim_tolerance(&[1.0, 4.0, 2.0], 6), 24.0 * f64::EPSILON);
    }

    /// The shortest rows are left out while their joint (Frobenius) norm
    /// stays within the tolerance. The rows partition the cases: one row
    /// within (0.9) or not (1.1) a tolerance of 1; two rows each within but
    /// jointly not (0.8 twice, 1.13); four rows jointly at exactly 1 (0.5
    /// four times, exact squares); zero rows at a tolerance of 0.
    #[test]
    fn leaves_out_the_shortest_rows_while_jointly_within_the_tolerance() {
        let cases: [(&[f64], f64, usize); 5] = [
            (&[0.9, 2.0], 1.0, 1),
            (&[1.1, 2.0], 1.0, 0),
            (&[0.8, 0.8, 2.0], 1.0, 1),
            (&[0.5, 0.5, 0.5, 0.5, 2.0], 1.0, 4),
            (&[0.0, 0.0, 2.0], 0.0, 2),
        ];
        for (norms, tolerance, left_out) in cases {
            let shortest_first: Vec<usize> = (0..norms.len()).collect();
            assert_eq!(
                count_within_tolerance(&shortest_first, norms, tolerance),
                left_out,
                "norms {norms:?}, tolerance {tolerance}"
            );
        }
    }

    /// The trim leaves out the shortest rows wherever the pivoting put
    /// them, and answers the rows kept in increasing order. The diagonal
    /// is in the order a blocked pivoting gave on an MPS simulation of H₂:
    /// 1.9e-16 (rounding) before 1.3e-9, then 0; the tolerance `4ε`
    /// (8.9e-16) leaves out rows 1 and 3.
    #[test]
    fn leaves_out_the_shortest_rows_wherever_the_pivoting_put_them() {
        let diagonal = [1.0, 1.9e-16, 1.3e-9, 0.0];
        let r = Matrix::from_fn(4, 4, |i, j| c(if i == j { diagonal[i] } else { 0.0 }, 0.0));
        assert_eq!(rows_kept_by_trim(&r, 4), [0, 2]);
    }
}

/// The factoring of the rows the trim keeps.
mod factor {
    use crate::kernels::{Kernels, PivotedQr};
    use crate::svd::{adjoint_of_kept_rows, factor};
    use crate::test_utils::{adjoint, c, distance, naive_product};
    use crate::{Matrix, MatrixRef, Qr};
    use num_complex::Complex64;

    /// `W` is the adjoint of the kept rows of `R·Pᵀ`, in the matrix's
    /// column order, stored split complex. Here `forward = [2, 0, 1]`, rows
    /// 0 and 2 kept, giving the columns `[2, −3i, 1−i]` and `[0, 6+i, 0]`:
    ///
    /// ```text
    ///   R = [ 1+i  2   3i  ]     R·Pᵀ, row 0 = [ 2  3i   1+i ]
    ///       [ 0    4   5   ]     R·Pᵀ, row 2 = [ 0  6−i  0   ]
    ///       [ 0    0   6−i ]
    /// ```
    #[test]
    fn puts_the_kept_rows_in_the_matrixs_column_order_as_adjoint_columns() {
        let r = Matrix::new(
            3,
            3,
            vec![
                c(1.0, 1.0),
                c(0.0, 0.0),
                c(0.0, 0.0),
                c(2.0, 0.0),
                c(4.0, 0.0),
                c(0.0, 0.0),
                c(0.0, 3.0),
                c(5.0, 0.0),
                c(6.0, -1.0),
            ],
        );
        let w = adjoint_of_kept_rows(&r, &[2, 0, 1], &[0, 2]);
        let expected = [
            [2.0, 0.0, 1.0, 0.0, -3.0, -1.0],
            [0.0, 6.0, 0.0, 0.0, 1.0, 0.0],
        ];
        assert_eq!(w, expected.concat());
    }

    /// A fake of the [`Kernels`] whose column-pivoted QR answers its input
    /// as `R`, with `Q` and `P` the identity, so that the trim's choice of
    /// rows shows in [`factor`]'s factors directly.
    struct FakeKernels;

    impl Kernels for FakeKernels {
        type Q = ();

        fn product(_: MatrixRef<'_>, _: MatrixRef<'_>) -> Matrix {
            unreachable!("`factor` takes no product")
        }

        fn qr(_: MatrixRef<'_>) -> Qr {
            unreachable!("`factor` takes no thin QR")
        }

        fn pivoted_qr(a: MatrixRef<'_>) -> PivotedQr<()> {
            PivotedQr {
                r: Matrix::new(a.rows(), a.cols(), a.elements().to_vec()),
                forward: (0..a.cols()).collect(),
                q: (),
            }
        }

        /// `Q_kept·x` for `Q = I`.
        fn q_kept_times(
            qr: &PivotedQr<()>,
            kept: &[usize],
            x: &[Complex64],
            rank: usize,
        ) -> Vec<Complex64> {
            let rows = qr.r.rows();
            let mut product = vec![c(0.0, 0.0); rows * rank];
            for j in 0..rank {
                for (at, &i) in kept.iter().enumerate() {
                    product[i + rows * j] = x[at + kept.len() * j];
                }
            }
            product
        }
    }

    /// The factors give back `B = R` less the rows the trim leaves out,
    /// even one before the last row kept: row 1, of norm `1.4e-20`, is
    /// within the tolerance (`3ε` times row 0's norm, 1.15); rows 0 and 2
    /// are not.
    #[test]
    fn gives_back_the_matrix_less_the_rows_the_trim_leaves_out() {
        let rows = [
            [c(1.0, 0.0), c(0.0, 0.5), c(0.25, 0.0)],
            [c(0.0, 0.0), c(1e-20, 0.0), c(1e-20, 0.0)],
            [c(0.0, 0.0), c(0.0, 0.0), c(0.5, 0.5)],
        ];
        let b = Matrix::from_fn(3, 3, |i, j| rows[i][j]);
        let svd = factor::<FakeKernels>(b.view()).expect("the rotations converge");
        let rank = svd.singular_values.len();
        assert_eq!(rank, 2, "precondition: the trim leaves out row 1 alone");
        let mut us = Matrix::new(3, rank, svd.left_vectors);
        us.multiply_columns_by(&svd.singular_values);
        let v = Matrix::new(3, rank, svd.right_vectors);
        let product = naive_product(us.view(), adjoint(&v).view());
        let kept = Matrix::from_fn(3, 3, |i, j| if i == 1 { c(0.0, 0.0) } else { rows[i][j] });
        assert!(distance(&product, &kept) < 1e-15, "{product:?}");
    }
}

/// The SVD answers at any scale while its largest singular value is in
/// `f64`'s normal range, short of rounding at its top, and beyond it
/// refuses values whose rounding breaks the checks' bound.
mod scale {
    use crate::test_utils::{
        c, check_svd, check_svd_of, matrix, naive_product, times_power_of_two,
    };
    use crate::{Matrix, Svd, SvdError};

    /// Matrices whose entries are near 1e-300, 1e-160, 1e160 or 1e300,
    /// whose squared column norms would underflow or overflow: the
    /// factors, with the values scaled back by the same power of two, are
    /// an SVD of the matrix at scale 1.
    #[test]
    fn decomposes_matrices_at_extreme_scales() {
        let rank_3 = naive_product(matrix(8, 3, 5).view(), matrix(3, 8, 6).view());
        for (case, a) in [matrix(6, 4, 1), matrix(4, 6, 2), rank_3]
            .iter()
            .enumerate()
        {
            let at_one = check_svd(a);
            for exponent in [-1000, -530, 530, 1000] {
                let values = values_scaled_back(a, exponent, &format!("case {case}"));
                assert_eq!(values.len(), at_one.len(), "case {case}, 2^{exponent}");
                for (value, expected) in values.iter().zip(&at_one) {
                    assert!(
                        (value - expected).abs() < 1e-13,
                        "case {case}, 2^{exponent}: {values:?} vs {at_one:?}"
                    );
                }
            }
        }
    }

    /// The singular values of `a` times `2^exponent`, scaled back, once
    /// checked with the factors to be an SVD of `a`.
    fn values_scaled_back(a: &Matrix, exponent: i32, case: &str) -> Vec<f64> {
        let svd = Svd::of(times_power_of_two(a, exponent).view())
            .unwrap_or_else(|_| panic!("{case}, 2^{exponent}: SVD"));
        let back = |s: &f64| s * 2_f64.powi(-exponent);
        check_svd_of(
            a,
            Svd {
                singular_values: svd.singular_values.iter().map(back).collect(),
                ..svd
            },
        )
    }

    /// The rows partition finite matrices by where the largest value
    /// falls: inside at the bottom (subnormal entries `(1+i)·2⁻¹⁰²³`,
    /// normal value: answered); outside at the bottom (values far into
    /// the subnormals: refused); inside at the top (`[2¹⁰²³, 2¹⁰²³]`:
    /// answered); at the edge (`2¹⁰²⁴` to within `ε`: `f64::MAX` or
    /// refused, as rounding goes); outside at the top (refused).
    #[test]
    fn answers_while_the_largest_value_is_normal_and_refuses_values_beyond_the_checks_bound() {
        // The outcomes a scenario may have: its one value, or the error.
        type Outcomes = Vec<Result<f64, SvdError>>;
        let at_one = matrix(6, 4, 1);
        assert!(
            check_svd(&at_one)[0] >= 1.1,
            "precondition: a largest value well above 1 at scale 1"
        );
        let filled = |entry: f64| Matrix::new(2, 2, vec![c(entry, entry); 4]);
        let top = 2_f64.powi(1023);
        let outer = Matrix::from_fn(3, 2, |i, j| {
            let u = [c(0.6, 0.8), c(-0.8, 0.6), c(0.0, 0.0)][i];
            let v_conjugate = [c(1.0, 0.0), c(0.0, -1.0)][j];
            u * v_conjugate * top
        });
        let refused = |rows, cols| Err(SvdError::FailedChecks { rows, cols });
        let rows: [(&str, Matrix, Outcomes); 6] = [
            (
                "(1+i)·2⁻¹⁰²³",
                filled(f64::MIN_POSITIVE / 2.0),
                vec![Ok(2_f64.sqrt() * f64::MIN_POSITIVE)],
            ),
            (
                "(1+i)·2⁻¹⁰⁴⁰",
                filled(f64::MIN_POSITIVE * 2_f64.powi(-18)),
                vec![refused(2, 2)],
            ),
            (
                "6 × 4 at 2⁻¹⁰⁶⁰",
                times_power_of_two(&at_one, -1060),
                vec![refused(6, 4)],
            ),
            (
                "[2¹⁰²³, 2¹⁰²³]",
                Matrix::new(2, 1, vec![c(top, 0.0); 2]),
                vec![Ok(2_f64.sqrt() * top)],
            ),
            ("u·v†·2¹⁰²³", outer, vec![Ok(f64::MAX), refused(3, 2)]),
            (
                "6 × 4 at 2¹⁰²⁴",
                times_power_of_two(&at_one, 1024),
                vec![refused(6, 4)],
            ),
        ];
        for (scenario, a, outcomes) in rows {
            assert!(
                a.view().elements().iter().all(|x| x.is_finite()),
                "{scenario}: precondition, finite entries"
            );
            let answer = Svd::of(a.view()).map(|svd| svd.singular_values);
            let is = |outcome: &Result<f64, SvdError>| match (&answer, outcome) {
                (Ok(values), Ok(value)) => {
                    values.len() == 1 && (values[0] - value).abs() <= 1e-13 * value
                }
                (Err(error), Err(expected)) => error == expected,
                _ => false,
            };
            assert!(outcomes.iter().any(is), "{scenario}: {answer:?}");
        }
    }
}

/// A truncated SVD keeps its first values and their vectors.
mod truncation {
    use crate::test_utils::{c, matrix, naive_product, panic_message};
    use crate::{Matrix, Svd, norm_divided_by};

    /// Truncated to each `k`, the SVD keeps `u`'s first `k` columns, the
    /// first `k` values and `v†`'s first `k` rows, unchanged, so that their
    /// product leaves out `√(s_k² + ⋯)` in the Frobenius norm.
    #[test]
    fn keeps_the_first_values_and_their_vectors() {
        let a = matrix(5, 4, 1);
        let svd = Svd::of(a.view()).expect("a random matrix has a checked SVD");
        assert_eq!(
            svd.singular_values.len(),
            4,
            "a random matrix has full rank"
        );
        let (u, v_adjoint) = (svd.u.elements(), svd.v_adjoint.elements());
        for k in 1..=4 {
            let kept = svd.clone().truncated(k);
            assert_eq!(kept.singular_values, svd.singular_values[..k], "k = {k}");
            let first_columns = Matrix::from_fn(5, k, |i, j| u[i + 5 * j]);
            assert_eq!(kept.u, first_columns, "k = {k}: u");
            let first_rows = Matrix::from_fn(k, 4, |i, j| v_adjoint[i + 4 * j]);
            assert_eq!(kept.v_adjoint, first_rows, "k = {k}: v†");
            let mut us = kept.u.clone();
            us.multiply_columns_by(&kept.singular_values);
            let product = naive_product(us.view(), kept.v_adjoint.view());
            let left_out = a
                .elements()
                .iter()
                .zip(product.elements())
                .map(|(x, y)| (x - y).norm_sqr())
                .sum::<f64>()
                .sqrt();
            let dropped = svd.singular_values[k..].iter().map(|s| s * s).sum::<f64>();
            assert!((left_out - dropped.sqrt()).abs() < 1e-13, "k = {k}");
        }
    }

    /// The values multiplied into a factor at the checks' scale keep the
    /// checked accuracy. `a = t·[[0, 2], [2, −3]]`, `t` the smallest
    /// subnormal, has values `4t` and `t`: multiplied in directly, the
    /// product misses `a` by about 24% (precondition); divided first by
    /// `3t`, the largest magnitude of `a`'s parts, it is within the bound
    /// of `a / 3t`. Times `3t`, the first value's product,
    /// `t·[[−0.8, 1.6], [1.6, −3.2]]`, rounds to `t·[[−1, 2], [2, −3]]`,
    /// of rank 2: the doc's warning that the last multiply rounds again.
    #[test]
    fn values_multiplied_in_at_the_checks_scale_keep_the_checked_accuracy() {
        let t = f64::from_bits(1);
        let a = Matrix::new(2, 2, [0.0, 2.0, 2.0, -3.0].map(|x| c(x * t, 0.0)).into());
        let svd = Svd::of(a.view()).expect("a checked SVD");
        assert_eq!(svd.singular_values, [4.0 * t, t]);
        // `‖a / scale − product‖_F / ‖a / scale‖_F`, each norm divided by
        // `unit`, the size of `a / scale`'s entries, so its squares stay
        // normal.
        let relative_error = |product: &Matrix, scale: f64, unit: f64| {
            let difference: Vec<_> = (a.elements().iter().zip(product.elements()))
                .map(|(x, y)| x / scale - y)
                .collect();
            norm_divided_by(&difference, unit) / norm_divided_by(a.elements(), scale * unit)
        };
        let multiplied_in = |svd: &Svd, values: &[f64]| {
            let mut us = svd.u.clone();
            us.multiply_columns_by(values);
            naive_product(us.view(), svd.v_adjoint.view())
        };
        let direct = multiplied_in(&svd, &svd.singular_values);
        assert!(
            relative_error(&direct, 1.0, t) > 0.2,
            "precondition: multiplied in directly, the values lose accuracy"
        );
        let scale = 3.0 * t;
        let over_scale =
            |svd: &Svd| -> Vec<f64> { svd.singular_values.iter().map(|s| s / scale).collect() };
        let at_scale = multiplied_in(&svd, &over_scale(&svd));
        let error = relative_error(&at_scale, scale, 1.0);
        assert!(
            error <= 50.0 * 2.0 * f64::EPSILON,
            "at the checks' scale: {error:e}"
        );
        let first = svd.truncated(1);
        let first_at_scale = multiplied_in(&first, &over_scale(&first));
        let back: Vec<_> = first_at_scale
            .elements()
            .iter()
            .map(|x| x * scale)
            .collect();
        let rounded = [-1.0, 2.0, 2.0, -3.0].map(|x| c(x * t, 0.0));
        assert_eq!(back, rounded, "the last multiply rounds again");
    }

    /// The zero matrix, multiplied in at the doc's scale for it, 1, gives
    /// back zero: its one value, 0, over 1 stays 0, where over the largest
    /// magnitude of its parts, 0, it would be NaN.
    #[test]
    fn the_zero_matrix_multiplied_in_at_scale_one_gives_back_zero() {
        let zero = Matrix::new(1, 2, vec![c(0.0, 0.0); 2]);
        let largest = (zero.elements().iter())
            .map(|x| x.re.abs().max(x.im.abs()))
            .fold(0.0, f64::max);
        let scale = if largest > 0.0 { largest } else { 1.0 };
        let svd = Svd::of(zero.view()).expect("a checked SVD").truncated(1);
        let values: Vec<f64> = svd.singular_values.iter().map(|s| s / scale).collect();
        let mut us = svd.u;
        us.multiply_columns_by(&values);
        assert_eq!(naive_product(us.view(), svd.v_adjoint.view()), zero);
    }

    /// Truncating to no value or more than it has panics, naming both
    /// counts.
    #[test]
    fn truncating_to_no_value_or_more_than_it_has_panics() {
        for k in [0, 5] {
            let message = panic_message(|| {
                let svd = Svd::of(matrix(5, 4, 1).view()).expect("a checked SVD");
                let _ = svd.truncated(k);
            });
            assert!(message.contains("4 singular values"), "k = {k}: {message}");
            assert!(message.contains(&format!("to {k}")), "k = {k}: {message}");
        }
    }
}
