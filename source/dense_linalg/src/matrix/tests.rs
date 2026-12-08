// Copyright (c) Microsoft Corporation.
// Licensed under the MIT License.

//! The tests of the matrices (`matrix`): column-major, holding exactly
//! `rows·cols` elements, with their product and adjoint.

use crate::test_utils::{SHAPES, c, distance, matrix, naive_product, panic_message};
use crate::{Matrix, MatrixRef};
use num_complex::Complex64;

/// A matrix built element by element calls its function column by column,
/// and stores the elements in that order.
#[test]
fn from_fn_lays_entries_out_column_major() {
    let index = [0.0, 1.0, 2.0];
    let column_major = [(0, 0), (1, 0), (0, 1), (1, 1), (0, 2), (1, 2)];
    let mut calls = Vec::new();
    let m = Matrix::from_fn(2, 3, |i, j| {
        calls.push((i, j));
        c(index[i], index[j])
    });
    assert_eq!(calls, column_major, "the order of the calls");
    let expected = column_major.map(|(i, j)| c(index[i], index[j]));
    assert_eq!(m.elements(), expected);
}

/// A matrix holds exactly `rows·cols` elements, and every way to make one
/// that does not is refused, naming the shape and the fault. One row per
/// way:
///
/// - five elements, owned or borrowed, are not a 2 × 3 matrix;
/// - `2⁶³ × 2` on a 64-bit target (`2³¹ × 2` on 32 bits) has more elements
///   than `usize` counts: owned or borrowed, built element by element
///   (before its first element is computed), or as the product of two
///   empty matrices, `2⁶³ × 0` and `0 × 2`. Unchecked, the count would
///   wrap to 0, which an empty vector matches.
#[test]
fn a_matrix_is_refused_unless_it_holds_rows_times_cols_elements() {
    type Row = (&'static str, fn(), Vec<String>);
    let huge = format!("{} × 2", 1_usize << (usize::BITS - 1));
    let five = ["a 2 × 3 matrix"].map(String::from).to_vec();
    let overflow = vec![huge, "usize".to_string()];
    let rows: [Row; 6] = [
        (
            "five elements, owned",
            || {
                let _ = Matrix::new(2, 3, vec![c(0.0, 0.0); 5]);
            },
            five.clone(),
        ),
        (
            "five elements, borrowed",
            || {
                let elements = [c(0.0, 0.0); 5];
                let _ = MatrixRef::new(2, 3, &elements);
            },
            five,
        ),
        (
            "an overflowing count, owned",
            || {
                let _ = Matrix::new(1 << (usize::BITS - 1), 2, Vec::new());
            },
            overflow.clone(),
        ),
        (
            "an overflowing count, borrowed",
            || {
                let _ = MatrixRef::new(1 << (usize::BITS - 1), 2, &[]);
            },
            overflow.clone(),
        ),
        (
            "an overflowing count, from_fn",
            || {
                let _ = Matrix::from_fn(1 << (usize::BITS - 1), 2, |_, _| {
                    panic!("no element is computed")
                });
            },
            overflow.clone(),
        ),
        (
            "an overflowing count, product",
            || {
                let huge = 1 << (usize::BITS - 1);
                let _ = Matrix::product(MatrixRef::new(huge, 0, &[]), MatrixRef::new(0, 2, &[]));
            },
            overflow,
        ),
    ];
    for (name, build, named) in rows {
        let message = panic_message(build);
        for part in named {
            assert!(message.contains(&part), "{name}: {part} named: {message}");
        }
    }
}

/// The product of two matrices sums each row of the first times each column
/// of the second, as the naive product does, to rounding, on tall, wide,
/// square and single-row shapes.
#[test]
fn a_product_sums_rows_times_columns() {
    for (seed, &(rows, cols)) in (1..).zip(&SHAPES) {
        let a = matrix(rows, cols, seed);
        let b = matrix(cols, 3, seed + 10);
        let product = Matrix::product(a.view(), b.view());
        assert!(distance(&product, &naive_product(a.view(), b.view())) < 1e-14);
    }
}

/// Each entry of a product is within `2n·ε·(Σₖ |a_ik|·|b_kj| +
/// f64::MIN_POSITIVE)` of the exact one, for `n` terms, even where they
/// cancel. One row per scenario, each a row times a column, with its exact
/// product, exactly stored:
///
/// - `[x, x]·[x, −x]ᵀ` with `x = 2⁵¹¹`, below the limit that
///   [`squared_norm`](crate::squared_norm) states for a square: the terms
///   are `±2¹⁰²²`, and their moduli sum to `2¹⁰²³`; the product is 0;
/// - `[2⁵¹², 2⁵¹²]·[y, y]ᵀ` with `y = (1 − 2⁻⁴⁰)·2⁵¹¹`: terms of one sign,
///   whose sum, the product, is `(1 − 2⁻⁴⁰)·2¹⁰²⁴`, just below `f64::MAX`
///   with the bound;
/// - `[2¹⁰⁰⁰, 2¹⁰⁰⁰]·[2⁻¹⁰⁰⁰, −2⁻¹⁰⁰⁰]ᵀ`, entries far above that limit,
///   whose terms are `±1`; 0;
/// - 32 terms, each entry `t·(1 + 0.1i)` with `t² = f64::MAX / 128`, of
///   alternating signs in the column: the moduli sum to
///   `1.01 · f64::MAX / 4`, and the entry keeps the rounding of the
///   products that cancel; 0;
/// - `[2⁻⁵²⁰]·[2⁻⁵²⁰]`: `2⁻¹⁰⁴⁰`, subnormal;
/// - `[2⁻⁵²⁰, 2⁻⁵²⁰]·[(1 + 2⁻³⁰)·2⁻⁵²⁰, −2⁻⁵²⁰]ᵀ`: subnormal terms that
///   cancel to `2⁻¹⁰⁷⁰`, subnormal;
/// - `[2⁻⁵³⁷, 2⁻⁵³⁷]·[1.5·2⁻⁵³⁷, 3.5·2⁻⁵³⁷]ᵀ`: terms of `1.5` and `3.5`
///   times `2⁻¹⁰⁷⁴`, the smallest subnormal, each rounded up by half of it
///   (to even), in any order and with or without fused multiply-adds. The
///   entry, `6·2⁻¹⁰⁷⁴`, is `2⁻¹⁰⁷⁴` from the exact `5·2⁻¹⁰⁷⁴`: within the
///   bound only by its `f64::MIN_POSITIVE` term.
#[test]
fn a_product_entry_is_within_the_bound_relative_to_its_terms_moduli() {
    let row_times_column = |row: Vec<Complex64>, column: Vec<Complex64>| {
        let n = row.len();
        (Matrix::new(1, n, row), Matrix::new(n, 1, column))
    };
    let alternating = |n: usize, entry: Complex64| {
        (0..n)
            .map(|k| if k % 2 == 0 { entry } else { -entry })
            .collect()
    };
    let real = |x: f64| c(x, 0.0);
    let x = real(2_f64.powi(511));
    let y = real((1.0 - 2_f64.powi(-40)) * 2_f64.powi(511));
    let t = (f64::MAX / 128.0).sqrt();
    let tiny = 2_f64.powi(-520);
    let rows = [
        (
            "x = 2⁵¹¹",
            row_times_column(vec![x; 2], alternating(2, x)),
            0.0,
        ),
        (
            "y near 2⁵¹¹, a sum near f64::MAX",
            row_times_column(vec![real(2_f64.powi(512)); 2], vec![y; 2]),
            (1.0 - 2_f64.powi(-40)) * 2_f64.powi(1023) * 2.0,
        ),
        (
            "2¹⁰⁰⁰ by 2⁻¹⁰⁰⁰",
            row_times_column(
                vec![real(2_f64.powi(1000)); 2],
                alternating(2, real(2_f64.powi(-1000))),
            ),
            0.0,
        ),
        (
            "32 terms t·(1 + 0.1i)",
            row_times_column(vec![c(t, 0.1 * t); 32], alternating(32, c(t, 0.1 * t))),
            0.0,
        ),
        (
            "2⁻⁵²⁰ by 2⁻⁵²⁰",
            row_times_column(vec![real(tiny)], vec![real(tiny)]),
            tiny * tiny,
        ),
        (
            "subnormal terms cancelling to 2⁻¹⁰⁷⁰",
            row_times_column(
                vec![real(tiny); 2],
                vec![real((1.0 + 2_f64.powi(-30)) * tiny), real(-tiny)],
            ),
            tiny * 2_f64.powi(-550),
        ),
        (
            "subnormal terms each rounded by half a step",
            row_times_column(
                vec![real(2_f64.powi(-537)); 2],
                vec![real(1.5 * 2_f64.powi(-537)), real(3.5 * 2_f64.powi(-537))],
            ),
            5.0 * 2_f64.powi(-537) * 2_f64.powi(-537),
        ),
    ];
    for (scenario, (a, b), exact) in rows {
        let terms = u32::try_from(a.cols()).map(f64::from).expect("few terms");
        let moduli_sum: f64 = (a.view().elements().iter())
            .zip(b.view().elements())
            .map(|(x, y)| x.norm() * y.norm())
            .sum();
        let bound = 2.0 * terms * f64::EPSILON * (moduli_sum + f64::MIN_POSITIVE);
        assert!(
            moduli_sum + bound < f64::MAX,
            "{scenario}: precondition, within the product's limit"
        );
        let product = Matrix::product(a.view(), b.view());
        let error = distance(&product, &Matrix::new(1, 1, vec![real(exact)]));
        assert!(error <= bound, "{scenario}: {product:?}, bound {bound:e}");
    }
}

/// A 2 × 3 matrix cannot multiply a 2 × 3 matrix: the product panics
/// rather than read past the first one's columns, naming both shapes.
#[test]
fn a_product_of_mismatched_shapes_panics() {
    let message = panic_message(|| {
        let a = matrix(2, 3, 1);
        let _ = Matrix::product(a.view(), a.view());
    });
    assert_eq!(
        message.matches("2 × 3").count(),
        2,
        "both shapes are named: {message}"
    );
    assert!(message.contains("product"), "the fault is named: {message}");
}

/// A matrix without elements stays empty, whatever its dimensions, and
/// returns at once: each row's result and its shape. The product of
/// `0 × 2⁶³` and `2⁶³ × 0` is `0 × 0`, and of `2⁶³ × 0` and `0 × 0` is
/// `2⁶³ × 0`; built element by element, `0 × 2⁶³` visits none of its
/// columns; the adjoint of `2⁶³ × 0` has `2⁶³` empty columns; the columns
/// of `0 × 3`, and the rows of `0 × 2⁶³`, multiplied by values, have no
/// element to multiply.
#[test]
fn an_empty_matrix_of_any_size_stays_empty() {
    let huge = 1 << (usize::BITS - 1);
    let empty = |rows, cols| MatrixRef::new(rows, cols, &[]);
    let rows = [
        (
            "a product to 0 × 0",
            Matrix::product(empty(0, huge), empty(huge, 0)),
            (0, 0),
        ),
        (
            "a product to 2⁶³ × 0",
            Matrix::product(empty(huge, 0), empty(0, 0)),
            (huge, 0),
        ),
        (
            "from_fn",
            Matrix::from_fn(0, huge, |_, _| unreachable!("no element")),
            (0, huge),
        ),
        ("adjoint", empty(huge, 0).adjoint(), (0, huge)),
        (
            "columns multiplied",
            multiplied(Matrix::new(0, 3, Vec::new()), |m| {
                m.multiply_columns_by(&[1.0, 2.0, 3.0]);
            }),
            (0, 3),
        ),
        (
            "rows multiplied",
            multiplied(Matrix::new(0, huge, Vec::new()), |m| {
                m.multiply_rows_by(&[]);
            }),
            (0, huge),
        ),
    ];
    for (name, matrix, shape) in rows {
        assert_eq!((matrix.rows(), matrix.cols()), shape, "{name}");
        assert!(matrix.elements().is_empty(), "{name}");
    }
}

/// The adjoint of a 2 × 3 matrix is its conjugate transpose, 3 × 2.
#[test]
fn the_adjoint_is_the_conjugate_transpose() {
    let a = matrix(2, 3, 1);
    let adjoint = a.view().adjoint();
    assert_eq!((adjoint.rows(), adjoint.cols()), (3, 2));
    for i in 0..3 {
        for j in 0..2 {
            assert_eq!(
                adjoint.elements()[i + 3 * j],
                a.elements()[j + 2 * i].conj()
            );
        }
    }
}

/// `m`, after `multiply` has changed it.
fn multiplied(mut m: Matrix, multiply: impl FnOnce(&mut Matrix)) -> Matrix {
    multiply(&mut m);
    m
}

/// Multiplying the columns by values multiplies column `j` by `values[j]`
/// (`m·diag(values)`), and multiplying the rows multiplies row `i` by
/// `values[i]` (`diag(values)·m`), each element exactly once. On a 2 × 3
/// matrix, its columns by 2, 3 and 5, its rows by 7 and 11.
#[test]
fn multiplying_columns_or_rows_by_values_multiplies_each_by_its_own() {
    let (column_values, row_values) = ([2.0, 3.0, 5.0], [7.0, 11.0]);
    let a = matrix(2, 3, 1);
    let columns = multiplied(a.clone(), |m| m.multiply_columns_by(&column_values));
    let rows = multiplied(a.clone(), |m| m.multiply_rows_by(&row_values));
    for (j, column_value) in column_values.into_iter().enumerate() {
        for (i, row_value) in row_values.into_iter().enumerate() {
            let at = i + 2 * j;
            let x = a.elements()[at];
            assert_eq!(columns.elements()[at], x * column_value, "({i}, {j})");
            assert_eq!(rows.elements()[at], x * row_value, "({i}, {j})");
        }
    }
}

/// Multiplying the columns or rows of a 2 × 3 matrix by a number of values
/// other than its columns or rows panics, naming the shape and the count,
/// rather than leave some unmultiplied.
#[test]
fn multiplying_by_a_value_count_other_than_the_columns_or_rows_panics() {
    let rows: [(&str, fn(), &str); 2] = [
        (
            "the columns by 2 values",
            || matrix(2, 3, 1).multiply_columns_by(&[1.0, 2.0]),
            "2 values",
        ),
        (
            "the rows by 3 values",
            || matrix(2, 3, 1).multiply_rows_by(&[1.0, 2.0, 3.0]),
            "3 values",
        ),
    ];
    for (scenario, multiply, count) in rows {
        let message = panic_message(multiply);
        assert!(
            message.contains("2 × 3"),
            "{scenario}: the shape: {message}"
        );
        assert!(message.contains(count), "{scenario}: the count: {message}");
    }
}
