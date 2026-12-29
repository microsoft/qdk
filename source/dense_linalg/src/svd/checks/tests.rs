// Copyright (c) Microsoft Corporation.
// Licensed under the MIT License.

//! The tests of the checks every SVD answer passes (`svd::checks`): an
//! answer that is not finite, does not give back the matrix or has singular
//! vectors that are not orthonormal fails the SVD, at any scale, and one
//! within the bounds, rounding's, is taken. The answers are a real SVD's,
//! spoiled.

use crate::test_utils::{matrix, naive_product, times_power_of_two};
use crate::{Matrix, MatrixRef, Svd, SvdError, kernels::DefaultKernels, svd::checks::checked};
use crate::{norm, norm_divided_by};
use num_complex::Complex64;

/// The SVD of `a` with its first entry of one factor (U, the singular
/// values, or V†, by `factor`) made NaN, the others finite: in a
/// vector's entry, its real part, or its `imaginary` part.
fn spoiled(a: MatrixRef<'_>, factor: usize, imaginary: bool) -> Svd {
    let Svd {
        u,
        mut singular_values,
        v_adjoint,
    } = Svd::of(a).expect("SVD");
    let spoil = |m: Matrix, spoils: bool| {
        let mut elements = m.elements().to_vec();
        if spoils {
            elements[0] = if imaginary {
                Complex64::new(elements[0].re, f64::NAN)
            } else {
                Complex64::new(f64::NAN, elements[0].im)
            };
        }
        Matrix::new(m.rows(), m.cols(), elements)
    };
    if factor == 1 {
        singular_values[0] = f64::NAN;
    }
    Svd {
        u: spoil(u, factor == 0),
        singular_values,
        v_adjoint: spoil(v_adjoint, factor == 2),
    }
}

/// The SVD of `a` with its largest singular value raised by `scale`
/// times the bound of an SVD's reconstruction error, LAPACK's ratio of
/// 50 written out rather than read from the module, so that a change of
/// the bound shows: the factors stay finite and orthonormal, and the
/// product's error is that much.
fn off_by(a: MatrixRef<'_>, scale: f64) -> Svd {
    let mut svd = Svd::of(a).expect("SVD");
    let norm = a
        .elements()
        .iter()
        .map(Complex64::norm_sqr)
        .sum::<f64>()
        .sqrt();
    #[expect(clippy::cast_precision_loss, reason = "a matrix dimension")]
    let size = a.rows().max(a.cols()) as f64;
    svd.singular_values[0] += scale * 50.0 * size * f64::EPSILON * norm;
    svd
}

/// The SVD of `a` with U's columns (or, when `on_v_adjoint`, V†'s rows)
/// scaled by `s` and the singular values divided by `s`, so the product
/// is still `a`, up to rounding, but `‖U†U − I‖` (or `‖V†V − I‖`) is
/// `scale` times the bound of an SVD's orthonormality test, LAPACK's
/// ratio of 50 written out rather than read from the module.
fn not_orthonormal(a: MatrixRef<'_>, on_v_adjoint: bool, scale: f64) -> Svd {
    let Svd {
        u,
        singular_values,
        v_adjoint,
    } = Svd::of(a).expect("SVD");
    #[expect(clippy::cast_precision_loss, reason = "matrix dimensions")]
    let (size, k) = (a.rows().max(a.cols()) as f64, singular_values.len() as f64);
    // `s²·I − I` has the norm `(s² − 1)·√k`.
    let s = (1.0 + scale * 50.0 * size * f64::EPSILON / k.sqrt()).sqrt();
    let scaled = |m: Matrix, by: f64| {
        let elements = m.elements().iter().map(|x| x * by).collect();
        Matrix::new(m.rows(), m.cols(), elements)
    };
    let (on_u, on_v) = if on_v_adjoint { (1.0, s) } else { (s, 1.0) };
    Svd {
        u: scaled(u, on_u),
        singular_values: singular_values.iter().map(|x| x / s).collect(),
        v_adjoint: scaled(v_adjoint, on_v),
    }
}

/// The SVD of `a` with U's first two columns (or, when `on_v_adjoint`,
/// V†'s first two rows) mixed by `M = I + δ·K`, with
/// `K = i·[[0, 1], [−1, 0]]` when `imaginary`, else `[[0, 1], [1, 0]]`,
/// so that `U†U − I` (or `V†V − I`), `M†M − I`, is `2δ·K` to first
/// order: off the diagonal, imaginary or real, of norm `scale` times the
/// bound of an SVD's orthonormality test, LAPACK's ratio of 50 written
/// out. The product moves by `δ·√(s₀² + s₁²)`, under half the
/// reconstruction's bound at `scale` 1.25.
fn skewed(a: MatrixRef<'_>, on_v_adjoint: bool, scale: f64, imaginary: bool) -> Svd {
    let Svd {
        u,
        singular_values,
        v_adjoint,
    } = Svd::of(a).expect("SVD");
    let (rows, cols, rank) = (a.rows(), a.cols(), singular_values.len());
    #[expect(clippy::cast_precision_loss, reason = "a matrix dimension")]
    let size = rows.max(cols) as f64;
    // `2δ·K` has the norm `2√2·δ`.
    let delta = scale * 50.0 * size * f64::EPSILON / (2.0 * 2_f64.sqrt());
    // U·M adds `to_first` times column 1 to column 0, and `to_second`
    // times column 0 to column 1; M·V† the conjugates, to the rows.
    let (to_first, to_second) = if imaginary {
        (Complex64::new(0.0, -delta), Complex64::new(0.0, delta))
    } else {
        (Complex64::new(delta, 0.0), Complex64::new(delta, 0.0))
    };
    let mut u = u.elements().to_vec();
    let mut v = v_adjoint.elements().to_vec();
    if on_v_adjoint {
        mix_first_two_rows(&mut v, rank, to_first.conj(), to_second.conj());
    } else {
        mix_first_two_columns(&mut u, rows, to_first, to_second);
    }
    Svd {
        u: Matrix::new(rows, rank, u),
        singular_values,
        v_adjoint: Matrix::new(rank, cols, v),
    }
}

/// `U·M` on the `rows`-row column-major `u`: adds `to_first` times column
/// 1 to column 0, and `to_second` times column 0 to column 1.
fn mix_first_two_columns(
    u: &mut [Complex64],
    rows: usize,
    to_first: Complex64,
    to_second: Complex64,
) {
    for i in 0..rows {
        let (first, second) = (u[i], u[i + rows]);
        u[i] = first + to_first * second;
        u[i + rows] = second + to_second * first;
    }
}

/// `M·V†` on the `rows`-row column-major `v`: adds `to_first` times row 1
/// to row 0, and `to_second` times row 0 to row 1, in each column.
fn mix_first_two_rows(v: &mut [Complex64], rows: usize, to_first: Complex64, to_second: Complex64) {
    for column in v.chunks_exact_mut(rows) {
        let (first, second) = (column[0], column[1]);
        column[0] = first + to_first * second;
        column[1] = second + to_second * first;
    }
}

/// `svd` with its singular values times `2^exponent`.
fn values_times_power_of_two(svd: Svd, exponent: i32) -> Svd {
    Svd {
        singular_values: (svd.singular_values.iter())
            .map(|s| s * 2_f64.powi(exponent))
            .collect(),
        ..svd
    }
}

/// A 5 × 3 matrix of norm about 1600, far from 1, so that a bound
/// that drops its scale by the norm shows.
fn large() -> Matrix {
    let a = matrix(5, 3, 7);
    let elements = a.elements().iter().map(|x| x * 1000.0).collect();
    Matrix::new(5, 3, elements)
}

/// An SVD with a NaN in one factor, in an entry's real or imaginary
/// part, as faer 0.24's own SVD returned on some finite matrices: the
/// SVD fails rather than answer it.
#[test]
fn refuses_an_svd_that_is_not_finite() {
    let a = matrix(5, 3, 7);
    for (factor, imaginary) in [(0, false), (0, true), (1, false), (2, false), (2, true)] {
        let answer = Some(spoiled(a.view(), factor, imaginary));
        let error = checked::<DefaultKernels>(a.view(), answer).expect_err("not finite");
        assert_eq!(
            error,
            SvdError::FailedChecks { rows: 5, cols: 3 },
            "factor {factor}, imaginary {imaginary}"
        );
    }
}

/// An SVD whose factors are finite but whose product is not the
/// matrix, as faer 0.24's divide and conquer returned without reporting
/// it: the SVD fails, its error saying that the factors failed the
/// checks. An error just under the bound, rounding's of a large matrix,
/// is taken. The same at 2^-700 (entries near 1e-208) and 2^700 (near
/// 5e213), where `‖A‖²` underflows to 0 or overflows, of a complex
/// matrix, of its real part, and of its real part times `i`: the check
/// is relative to the largest entry, whichever part holds it.
#[test]
fn refuses_factors_that_do_not_give_back_the_matrix() {
    type Part = fn(Complex64) -> Complex64;
    let parts: [(&str, Part); 3] = [
        ("complex", |x| x),
        ("real", |x| Complex64::new(x.re, 0.0)),
        ("imaginary", |x| Complex64::new(0.0, x.re)),
    ];
    let complex = large();
    for (kind, part) in parts {
        let elements = complex.elements().iter().copied().map(part);
        let a = Matrix::new(5, 3, elements.collect());
        for exponent in [0, -700, 700] {
            let scaled = |svd| values_times_power_of_two(svd, exponent);
            let a_scaled = times_power_of_two(&a, exponent);
            let under = scaled(off_by(a.view(), 0.9));
            let under_values = under.singular_values.clone();
            let over = Some(scaled(off_by(a.view(), 1.1)));
            let taken = checked::<DefaultKernels>(a_scaled.view(), Some(under))
                .unwrap_or_else(|_| panic!("{kind}, 2^{exponent}: an error under the bound"));
            assert_eq!(taken.singular_values, under_values, "{kind}, 2^{exponent}");
            let error = checked::<DefaultKernels>(a_scaled.view(), over)
                .expect_err(&format!("{kind}, 2^{exponent}: an error over the bound"));
            assert_eq!(
                error,
                SvdError::FailedChecks { rows: 5, cols: 3 },
                "{kind}, 2^{exponent}"
            );
        }
    }
}

/// The reconstruction's ratio is ours, `‖E‖_F / (max(m, n) · ε · ‖A‖_F)`,
/// not LAPACK's `‖E‖₁ / (n · ε · ‖A‖₁)` (`zbdt01`), both against 50.
/// `A = t·[[M, 0], [3.4·10⁶, 0], [0, M]]`, `t` the smallest subnormal and
/// `M = 1.2·10¹³`, so that `M·t` keeps about 43 bits. Its larger singular
/// value, about `(M + 0.48)·t`, is stored as `M·t`, and the error sits in
/// column 0. Divided by `M·t`, ours is about 42.43 and LAPACK's about 90.
/// The SVD answers.
#[test]
fn measures_the_reconstruction_in_the_frobenius_norm_over_the_larger_side() {
    let (m, t) = (12_000_000_000_000_f64, f64::from_bits(1));
    let entries = [m, 3_400_000.0, 0.0, 0.0, 0.0, m].map(|x| Complex64::new(x * t, 0.0));
    let a = Matrix::new(3, 2, entries.into());
    let svd = Svd::of(a.view()).expect("our ratio is under 50");
    assert_eq!(svd.singular_values, [m * t, m * t]);
    let scale = m * t;
    let error = error_at_scale(&a, &svd, scale);
    let ours = norm(error.elements()) / (3.0 * f64::EPSILON * norm_divided_by(a.elements(), scale));
    let a_at_scale = Matrix::new(3, 2, a.elements().iter().map(|x| x / scale).collect());
    let lapacks = one_norm(&error) / (2.0 * f64::EPSILON * one_norm(&a_at_scale));
    assert!((ours - 42.43).abs() < 0.01, "ours: {ours}");
    assert!((lapacks - 90.0).abs() < 0.01, "LAPACK's: {lapacks}");
}

/// `A / scale − U·diag(S / scale)·V†`, the reconstruction's error at a
/// common scale.
fn error_at_scale(a: &Matrix, svd: &Svd, scale: f64) -> Matrix {
    let mut us = svd.u.clone();
    let values: Vec<f64> = svd.singular_values.iter().map(|s| s / scale).collect();
    us.multiply_columns_by(&values);
    let product = naive_product(us.view(), svd.v_adjoint.view());
    let elements = a.elements().iter().zip(product.elements());
    Matrix::new(
        a.rows(),
        a.cols(),
        elements.map(|(x, y)| x / scale - y).collect(),
    )
}

/// `‖m‖₁`, the largest sum of moduli of a column.
fn one_norm(m: &Matrix) -> f64 {
    let columns = m.elements().chunks(m.rows());
    columns
        .map(|column| column.iter().map(|x| x.norm()).sum::<f64>())
        .fold(0.0, f64::max)
}

/// An SVD whose factors give back the matrix but whose U or V† is not
/// orthonormal. A caller keeping them as a basis relies on it. The
/// deviation of `U†U − I` (or `V†V − I`) is real on the diagonal, or
/// imaginary or real off it. The SVD fails rather than take it. A
/// deviation just under the bound, rounding's, is taken.
#[test]
fn refuses_singular_vectors_that_are_not_orthonormal() {
    type Deviation = fn(MatrixRef<'_>, bool, f64) -> Svd;
    let a = large();
    let deviations: [(&str, Deviation); 3] = [
        ("real, on the diagonal", not_orthonormal),
        ("imaginary, off the diagonal", |a, on_v_adjoint, scale| {
            skewed(a, on_v_adjoint, scale, true)
        }),
        ("real, off the diagonal", |a, on_v_adjoint, scale| {
            skewed(a, on_v_adjoint, scale, false)
        }),
    ];
    for (kind, deviated) in deviations {
        for on_v_adjoint in [false, true] {
            let under = Some(deviated(a.view(), on_v_adjoint, 0.8));
            let over = Some(deviated(a.view(), on_v_adjoint, 1.25));
            let taken = checked::<DefaultKernels>(a.view(), under)
                .unwrap_or_else(|_| panic!("{kind}: under the bound, V† {on_v_adjoint}"));
            assert_eq!(
                taken.singular_values,
                deviated(a.view(), on_v_adjoint, 0.8).singular_values
            );
            let error = checked::<DefaultKernels>(a.view(), over)
                .expect_err(&format!("{kind}: over the bound, V† {on_v_adjoint}"));
            assert_eq!(
                error,
                SvdError::FailedChecks { rows: 5, cols: 3 },
                "{kind}: V† {on_v_adjoint}"
            );
        }
    }
}

/// An SVD that reports a failure, as the rotations do when they still
/// turn after their last sweep: the SVD fails, its error saying that it
/// did not converge.
#[test]
fn fails_when_the_svd_reports_a_failure() {
    let a = matrix(5, 3, 7);
    let error = checked::<DefaultKernels>(a.view(), None).expect_err("a failure");
    assert_eq!(error, SvdError::DidNotConverge { rows: 5, cols: 3 });
}

/// The zero matrix is given back only by an exactly zero product, as in
/// LAPACK's `zbdt01`. Rows: the value 0 (taken); 2⁻⁵³⁸ and the smallest
/// subnormal, whose product's squares underflow to 0 (refused).
#[test]
fn takes_only_an_exactly_zero_product_for_the_zero_matrix() {
    let zero = Matrix::new(3, 3, vec![Complex64::new(0.0, 0.0); 9]);
    let unit = |n: usize| {
        let mut elements = vec![Complex64::new(0.0, 0.0); n];
        elements[0] = Complex64::new(1.0, 0.0);
        elements
    };
    let answer = |value: f64| {
        Some(Svd {
            u: Matrix::new(3, 1, unit(3)),
            singular_values: vec![value],
            v_adjoint: Matrix::new(1, 3, unit(3)),
        })
    };
    let taken = checked::<DefaultKernels>(zero.view(), answer(0.0)).expect("0, taken");
    assert_eq!(taken.singular_values, [0.0]);
    let smallest_subnormal = f64::from_bits(1);
    for value in [2_f64.powi(-538), smallest_subnormal] {
        let error = checked::<DefaultKernels>(zero.view(), answer(value))
            .expect_err(&format!("{value:e}: refused"));
        assert_eq!(
            error,
            SvdError::FailedChecks { rows: 3, cols: 3 },
            "{value:e}"
        );
    }
}

/// A largest value stored as `f64::MAX` is taken when the factors give
/// back the matrix; stored as infinity, it is refused. Rows: `[f64::MAX]`,
/// whose value is exact, and four `2¹⁰²³`, whose value, `2¹⁰²⁴`, is just
/// above `f64::MAX`; the factors are exact.
#[test]
fn takes_a_value_stored_as_the_largest_f64_and_refuses_infinity() {
    let top = 2_f64.powi(1023);
    let column =
        |rows: usize, entry: f64| Matrix::new(rows, 1, vec![Complex64::new(entry, 0.0); rows]);
    let scenarios = [
        ("[f64::MAX]", column(1, f64::MAX), 1.0),
        ("[2¹⁰²³; 4]", column(4, top), 0.5),
    ];
    for (scenario, a, u_entry) in scenarios {
        let answer = |value: f64| {
            Some(Svd {
                u: column(a.rows(), u_entry),
                singular_values: vec![value],
                v_adjoint: column(1, 1.0),
            })
        };
        let taken = checked::<DefaultKernels>(a.view(), answer(f64::MAX))
            .unwrap_or_else(|_| panic!("{scenario}: f64::MAX, taken"));
        assert_eq!(taken.singular_values, [f64::MAX], "{scenario}");
        let error = checked::<DefaultKernels>(a.view(), answer(f64::INFINITY))
            .expect_err(&format!("{scenario}: infinity, refused"));
        assert_eq!(
            error,
            SvdError::FailedChecks {
                rows: a.rows(),
                cols: 1
            },
            "{scenario}"
        );
    }
}
