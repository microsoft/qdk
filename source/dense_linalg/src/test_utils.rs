// Copyright (c) Microsoft Corporation.
// Licensed under the MIT License.

//! The helpers the tests of several modules share: deterministic
//! matrices, naive products and adjoints written apart from the code they
//! check, and the SVD's checks and scenarios.

use crate::scaling::largest_part;
use crate::{Matrix, MatrixRef, Svd, norm_divided_by};
use num_complex::Complex64;

/// The complex number `re + i·im`.
pub(crate) fn c(re: f64, im: f64) -> Complex64 {
    Complex64::new(re, im)
}

/// The message of the panic `f` makes; it fails when `f` returns.
pub(crate) fn panic_message(f: impl FnOnce() + std::panic::UnwindSafe) -> String {
    let payload = std::panic::catch_unwind(f).expect_err("a panic");
    match payload.downcast::<String>() {
        Ok(message) => *message,
        Err(payload) => (*payload
            .downcast::<&str>()
            .expect("a panic message is a string"))
        .to_owned(),
    }
}

/// A deterministic pseudo-random `rows × cols` matrix, drawn from
/// [`SplitMix64`] seeded by `seed`.
pub(crate) fn matrix(rows: usize, cols: usize, seed: u64) -> Matrix {
    let mut stream = SplitMix64::new(seed);
    let mut next = move || stream.next_uniform() - 0.5;
    Matrix::from_fn(rows, cols, |_, _| c(next(), next()))
}

/// The reference `SplitMix64` (Steele, Lea and Flood, 2014; Vigna's
/// `splitmix64.c`): the stream of 64-bit values, and of uniforms in
/// [0, 1), that a `u64` seed gives. Copied, so that the tests of a linear
/// algebra crate depend on no simulator crate; the paper fixes the
/// stream, so the copies cannot drift.
struct SplitMix64 {
    state: u64,
}

impl SplitMix64 {
    /// The start of the stream that `seed` gives; any `u64` is a seed.
    fn new(seed: u64) -> Self {
        Self { state: seed }
    }

    /// The next 64-bit value of the stream, any `u64`.
    fn next_u64(&mut self) -> u64 {
        self.state = self.state.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.state;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }

    /// The next value's top 53 bits as a multiple of 2⁻⁵³: a uniform in
    /// [0, 1), whose every value an `f64` holds exactly.
    fn next_uniform(&mut self) -> f64 {
        #[expect(clippy::cast_precision_loss, reason = "53 bits fit an f64")]
        let uniform = (self.next_u64() >> 11) as f64 / (1u64 << 53) as f64;
        uniform
    }
}

/// `a·b` by the textbook triple loop.
pub(crate) fn naive_product(a: MatrixRef<'_>, b: MatrixRef<'_>) -> Matrix {
    Matrix::from_fn(a.rows(), b.cols(), |i, j| {
        (0..a.cols())
            .map(|k| a.elements()[i + a.rows() * k] * b.elements()[k + b.rows() * j])
            .sum()
    })
}

/// The largest modulus of the entries of `a − b`; NaN when any is NaN.
pub(crate) fn distance(a: &Matrix, b: &Matrix) -> f64 {
    assert_eq!((a.rows(), a.cols()), (b.rows(), b.cols()));
    largest_or_nan(
        a.elements()
            .iter()
            .zip(b.elements())
            .map(|(x, y)| (x - y).norm()),
    )
}

/// The largest error of a column of `computed`, relative to the norm of
/// the same column of `a`: `‖computed_j − a_j‖ / ‖a_j‖`, each norm
/// computed in range at any scale. NaN when any is NaN. `a` has no zero
/// column.
pub(crate) fn largest_error_relative_to_each_column(computed: &Matrix, a: &Matrix) -> f64 {
    assert_eq!((computed.rows(), computed.cols()), (a.rows(), a.cols()));
    let rows = a.rows();
    let columns = computed
        .elements()
        .chunks(rows)
        .zip(a.elements().chunks(rows));
    largest_or_nan(columns.map(|(computed_j, a_j)| {
        let difference: Vec<Complex64> = computed_j.iter().zip(a_j).map(|(x, y)| x - y).collect();
        let scale = largest_part(a_j);
        norm_divided_by(&difference, scale) / norm_divided_by(a_j, scale)
    }))
}

/// The largest of `values`, 0 when there are none. Not `f64::max`, which
/// drops a NaN: a NaN must fail the caller's tolerance check.
fn largest_or_nan(values: impl Iterator<Item = f64>) -> f64 {
    values.fold(0.0, |m, d| {
        if m.is_nan() || d.is_nan() {
            f64::NAN
        } else {
            m.max(d)
        }
    })
}

/// The conjugate transpose of `m`.
pub(crate) fn adjoint(m: &Matrix) -> Matrix {
    let e = m.elements();
    Matrix::from_fn(m.cols(), m.rows(), |i, j| e[j + m.rows() * i].conj())
}

/// The `n × n` identity.
pub(crate) fn identity(n: usize) -> Matrix {
    Matrix::from_fn(n, n, |i, j| c(if i == j { 1.0 } else { 0.0 }, 0.0))
}

/// Tall, wide, square and single-row shapes.
pub(crate) const SHAPES: [(usize, usize); 4] = [(6, 4), (4, 6), (5, 5), (1, 3)];

/// Checks that [`Svd::of`] gives a thin SVD of `a`, as [`check_svd_of`]
/// does, and returns its values.
pub(crate) fn check_svd(a: &Matrix) -> Vec<f64> {
    let svd = Svd::of(a.view()).expect("a finite, nonempty matrix has a checked SVD");
    check_svd_of(a, svd)
}

/// Checks that `svd` is a thin SVD of `a`, with `r` values,
/// `1 ≤ r ≤ min(m, n)`, and returns them.
pub(crate) fn check_svd_of(a: &Matrix, svd: Svd) -> Vec<f64> {
    let (rows, cols) = (a.rows(), a.cols());
    let Svd {
        u,
        singular_values,
        v_adjoint,
    } = svd;
    let r = singular_values.len();
    assert!((1..=rows.min(cols)).contains(&r), "{r} values");
    assert!(singular_values.windows(2).all(|w| w[0] >= w[1]));
    let us = Matrix::from_fn(rows, r, |i, j| {
        u.elements()[i + rows * j] * singular_values[j]
    });
    assert!(distance(&naive_product(us.view(), v_adjoint.view()), a) < 1e-13);
    assert!(distance(&naive_product(adjoint(&u).view(), u.view()), &identity(r)) < 1e-13);
    let rows_gram = naive_product(v_adjoint.view(), adjoint(&v_adjoint).view());
    assert!(distance(&rows_gram, &identity(r)) < 1e-13);
    singular_values
}

/// `m` times `2^exponent`, in two steps so that each factor is finite;
/// rounded where the product is subnormal, exact otherwise.
pub(crate) fn times_power_of_two(m: &Matrix, exponent: i32) -> Matrix {
    let factors = [
        2_f64.powi(exponent / 2),
        2_f64.powi(exponent - exponent / 2),
    ];
    let elements = m.elements().iter();
    let scaled = elements.map(|x| x * factors[0] * factors[1]).collect();
    Matrix::new(m.rows(), m.cols(), scaled)
}

/// A random matrix of each of [`SHAPES`] times `2^exponent`.
fn random_of_each_shape(exponent: i32) -> Vec<Matrix> {
    (1..)
        .zip(&SHAPES)
        .map(|(seed, &(rows, cols))| times_power_of_two(&matrix(rows, cols, seed), exponent))
        .collect()
}

/// The zero matrix of each of [`SHAPES`].
fn zero_of_each_shape() -> Vec<Matrix> {
    SHAPES
        .iter()
        .map(|&(rows, cols)| Matrix::new(rows, cols, vec![c(0.0, 0.0); rows * cols]))
        .collect()
}

/// The scenarios, each named, that a QR must decompose from subnormal
/// entries to entries near the top of the normal range, as it scales by
/// the largest entry. Each holds a matrix of each of [`SHAPES`], except
/// the last two, which hold one matrix each:
///
/// - random entries;
/// - the zero matrix, which has no largest entry to scale by, and
///   decomposes with `R = 0`;
/// - random entries with one column `2⁻⁵³³` times the others, which the
///   QR does not scale. With more than one row, its reflector at step 1
///   scales that column, whose squared norm, about `2⁻¹⁰⁶⁶`, is subnormal;
/// - entries all subnormal, about `2⁻¹⁰²⁶`, whose `R` is subnormal too:
///   scaled back, each of its entries is rounded to a subnormal, not
///   flushed to zero;
/// - entries about `2¹⁰¹⁹`, whose squares overflow;
/// - `[t + it, 1]ᵀ`, `t` the smallest subnormal `f64`, which needs no
///   scaling. A reflector that took the phase of `t + it` to be `1 + i`
///   gave back `4/3` in place of the `1`;
/// - the 2 × 2 of entries `0.9·2¹⁰²³`, whose columns' norm is about
///   `0.64·f64::MAX`. A QR that did not scale it overflowed in applying
///   its first reflector to the second column, and gave `R` an infinite
///   entry.
pub(crate) fn scenarios_at_each_scale() -> [(&'static str, Vec<Matrix>); 7] {
    let t = f64::from_bits(1);
    let beside_one = vec![Matrix::new(2, 1, vec![c(t, t), c(1.0, 0.0)])];
    let near_the_top = 0.9 * 2_f64.powi(1023);
    let at_the_top = vec![Matrix::new(2, 2, vec![c(near_the_top, 0.0); 4])];
    [
        ("random entries", random_of_each_shape(0)),
        ("the zero matrix", zero_of_each_shape()),
        ("a column 2⁻⁵³³ times the others", with_a_column_apart()),
        ("entries about 2⁻¹⁰²⁶", random_of_each_shape(-1025)),
        ("entries about 2¹⁰¹⁹", random_of_each_shape(1020)),
        ("[t + it, 1]ᵀ", beside_one),
        ("a 2 × 2 of 0.9·2¹⁰²³", at_the_top),
    ]
}

/// A random matrix of each of [`SHAPES`] with its column 1 `2⁻⁵³³` times
/// the others.
fn with_a_column_apart() -> Vec<Matrix> {
    let small = 2_f64.powi(-533);
    (1..)
        .zip(&SHAPES)
        .map(|(seed, &(rows, cols))| {
            let a = matrix(rows, cols, seed);
            Matrix::from_fn(rows, cols, |i, j| {
                let x = a.elements()[i + rows * j];
                if j == 1 { x * small } else { x }
            })
        })
        .collect()
}

/// The scenarios, each named, where a column is far below the matrix's
/// largest entry, and a QR must keep it to rounding of its own norm. Its
/// reflector sees the column's rows from the diagonal down:
///
/// - `[1, 0; 0, 2⁻⁵⁴⁰; 0, 2⁻⁵⁴⁰]`: column 1's, `[2⁻⁵⁴⁰, 2⁻⁵⁴⁰]`, whose
///   squared norm underflows to 0;
/// - `[(0.3 + 0.4i)·z, 1; (0.8 − 0.6i)·z, 1]`, `z = 2⁻⁵³⁷`: column 0, whose
///   squared norm is subnormal, with few bits;
/// - `[2⁻⁵⁰⁰, 1; 2⁻⁵³⁸, 1]`: column 0, whose squared norm is normal, but
///   whose entry below the diagonal, `2⁻³⁸` of its norm, squares to 0;
/// - `[2⁻⁶⁰⁰, 1; 0, 1]`: column 0, already reduced, whose diagonal entry
///   `R` keeps;
/// - `[2⁶⁰⁰, 0; 0, 2⁻⁴⁰⁰; 0, 2⁻⁴⁰⁰]`, which the QR scales by `2⁻⁶⁰⁰`:
///   column 1's, then `[2⁻¹⁰⁰⁰, 2⁻¹⁰⁰⁰]`;
/// - `[2¹⁰⁰⁰, 0; 0, y; 0, y]`, `y = 2⁻²⁰/1.5`, whose column 1 has norm
///   `0.94·2⁻²⁰`, about 3.8 times the limit `f64::MIN_POSITIVE·2¹⁰⁰⁰`
///   that `Qr::of` states: scaled by `2⁻¹⁰⁰⁰`, its entries stay just
///   above `f64::MIN_POSITIVE`, with all their bits.
pub(crate) fn columns_far_below_the_largest() -> [(&'static str, Matrix); 6] {
    let real = |x: f64| c(x, 0.0);
    let p = |exponent| 2_f64.powi(exponent);
    let z = p(-537);
    [
        (
            "[1, 0; 0, 2⁻⁵⁴⁰; 0, 2⁻⁵⁴⁰]",
            Matrix::new(
                3,
                2,
                [1.0, 0.0, 0.0, 0.0, p(-540), p(-540)].map(real).into(),
            ),
        ),
        (
            "[(0.3 + 0.4i)·2⁻⁵³⁷, 1; (0.8 − 0.6i)·2⁻⁵³⁷, 1]",
            Matrix::new(
                2,
                2,
                vec![c(0.3, 0.4) * z, c(0.8, -0.6) * z, real(1.0), real(1.0)],
            ),
        ),
        (
            "[2⁻⁵⁰⁰, 1; 2⁻⁵³⁸, 1]",
            Matrix::new(2, 2, [p(-500), p(-538), 1.0, 1.0].map(real).into()),
        ),
        (
            "[2⁻⁶⁰⁰, 1; 0, 1]",
            Matrix::new(2, 2, [p(-600), 0.0, 1.0, 1.0].map(real).into()),
        ),
        (
            "[2⁶⁰⁰, 0; 0, 2⁻⁴⁰⁰; 0, 2⁻⁴⁰⁰]",
            Matrix::new(
                3,
                2,
                [p(600), 0.0, 0.0, 0.0, p(-400), p(-400)].map(real).into(),
            ),
        ),
        (
            "[2¹⁰⁰⁰, 0; 0, 2⁻²⁰/1.5; 0, 2⁻²⁰/1.5]",
            Matrix::new(
                3,
                2,
                [p(1000), 0.0, 0.0, 0.0, p(-20) / 1.5, p(-20) / 1.5]
                    .map(real)
                    .into(),
            ),
        ),
    ]
}
