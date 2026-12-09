# dense_linalg: dense complex matrices with a checked SVD

The QDK's matrix product state (MPS) simulators truncate a state by the
singular values of small dense complex matrices, many thousands of times per
run, and keep the singular vectors as an orthonormal basis.
[Terms](docs/algorithms.md#terms) defines each word of linear algebra used
here. This crate gives the simulators a singular value decomposition (SVD)
they can trust, and its truncation, with the product, thin QR and LQ
decompositions, adjoint and norms they also need. Today `canonical_mps` uses
it, for its CPU backend's operations and its engine's computations on the
host. It has three parts:

- **[The checked SVD](#the-checked-svd):** [`Svd::of`](src/svd.rs) either
  answers factors checked against the matrix, or reports a failure
  ([`SvdError`](src/svd.rs)); `Svd::truncated` keeps its largest values.
- **[Matrices, products, decompositions and norms](#matrices-products-decompositions-and-norms):**
  [`Matrix`, `MatrixRef`](src/matrix.rs), [`Qr`](src/qr.rs),
  [`Lq`](src/lq.rs) and [the norms](src/norms.rs).
- **[The kernels](#the-kernels):** matrixmultiply's product and the crate's
  own QRs, behind the crate-private trait [`Kernels`](src/kernels.rs).

**The problem.** The matrices met in MPS simulations are rank-deficient
most of the time, with repeated singular values. General SVDs have returned
factors that do not give back the matrix on them, without reporting a
failure ([`svd.rs`](src/svd.rs)'s header gives the cases). A simulator that
acts on such factors truncates the wrong state, silently.

**The approach.** The SVD's rules are the crate's own, written once:

- a trim that reduces the matrix to full rank, leaving out rounding;
- one-sided Jacobi rotations, which rotate the columns until orthogonal, or
  report a failure after a cap of sweeps;
- checks on every answer, as LAPACK's SVD tests check.

The steps that set the crate's speed (the products and the QR
decompositions) sit behind one crate-private trait. So replacing their
implementation changes none of the SVD's rules.

[`docs/algorithms.md`](docs/algorithms.md) explains, after those Terms, the
SVD's steps and the kernels.

## The checked SVD

[`Svd::of`](src/svd.rs) answers `a = u·diag(s)·v†` with `r` values,
`1 ≤ r ≤ min(rows, cols)`, nonincreasing:

- **Checked factors.** `u·diag(s)·v†` gives back `a`, and `u` and `v` are
  orthonormal, up to rounding error that grows modestly with the matrix's
  size, as LAPACK's SVD tests check ([`svd/checks.rs`](src/svd/checks.rs)).
  Otherwise it fails with an [`SvdError`](src/svd.rs).
- **Rounding left out.** Values of rounding's size, relative to the
  largest, may be left out. The zero matrix gives one value, 0.
- **Wide range.** It answers while the largest singular value is in
  `f64`'s normal range, and beyond it refuses an answer rounding has
  spoiled.

[`svd.rs`](src/svd.rs)'s header gives the steps, and
[The checked SVD](docs/algorithms.md#the-checked-svd) explains them.

`Svd::truncated(k)` keeps the first `k` values, `u`'s first `k` columns and
`v†`'s first `k` rows, each element as it was: for instance, the
truncation an MPS simulator applies between two sites. It panics unless
`1 ≤ k ≤ r`.

The SVD of a matrix of rank 1, whose one singular value is 5 (the crate's
doctest):

```rust
use dense_linalg::{Matrix, Svd};
use num_complex::Complex64;

// (3, 4)ᵀ·(1, 0, 0): column-major, one column after the other.
let x = |re| Complex64::new(re, 0.0);
let zero = x(0.0);
let a = Matrix::new(2, 3, vec![x(3.0), x(4.0), zero, zero, zero, zero]);
let svd = Svd::of(a.view()).expect("a rank-1 matrix passes the checks");
assert_eq!(svd.singular_values.len(), 1);
assert!((svd.singular_values[0] - 5.0).abs() < 1e-14);
```

## Matrices, products, decompositions and norms

- [`Matrix`](src/matrix.rs) owns a dense complex matrix, column-major.
  [`MatrixRef`](src/matrix.rs) borrows one. `Matrix::product(a, b)` is
  `a·b`, within the bound [its doc](src/matrix.rs) states, and
  `MatrixRef::adjoint` the conjugate transpose.
  `Matrix::multiply_columns_by` and `multiply_rows_by` multiply each column
  or row by its own value, as `u·diag(s)` and `diag(s)·v†` do.
- [`Qr::of`](src/qr.rs) is the thin QR decomposition `a = q·r` of a finite
  matrix. Each column comes back to rounding of its own norm, even far
  below the largest entry, within the limit [its doc](src/qr.rs) states. It
  cannot fail and, like `Matrix::product`, does not check its answer.
- [`Lq::of`](src/lq.rs) is the thin LQ decomposition `a = l·q`, with `q`'s
  rows orthonormal: the QR of `a†`, read back, each row to rounding of its
  own norm.
- [`norm`, `squared_norm` and `norm_divided_by`](src/norms.rs) give a
  vector's norm, or a matrix's Frobenius norm, from its elements.
  `norm_divided_by` stays in range at any scale.

## The kernels

The crate computes its products and QR decompositions through the
crate-private trait [`Kernels`](src/kernels.rs). Its implementation,
[`kernels/matrixmultiply_householder.rs`](src/kernels/matrixmultiply_householder.rs),
takes the product from matrixmultiply; its header says why. The QRs are
the crate's own Householder reflections.
[The kernels](docs/algorithms.md#the-kernels-matrixmultiplys-product-and-the-householder-qrs)
says what each keeps that the SVD relies on.

## Tests

Each module with behaviour of its own has its tests beside it, in its
folder's `tests.rs` (for instance
[`src/svd/tests.rs`](src/svd/tests.rs)), through the crate's public items
where they can be, and on hand-made inputs for the SVD's and the kernels'
parts. They cover random, rank-deficient, degenerate and graded matrices,
largest singular values across `f64`'s normal range and beyond it, and
the errors.

## Platforms

| Platform               | Builds                | Tests run |
| ---------------------- | --------------------- | --------- |
| Linux, macOS, Windows  | Yes                   | Yes       |
| WebAssembly (`wasm32`) | Yes (not built in CI) | No        |

Each computation runs on the calling thread, in pure Rust.
