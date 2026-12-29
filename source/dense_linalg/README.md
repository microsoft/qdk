# dense_linalg: dense complex matrices with a checked SVD

The QDK's matrix product state (MPS) simulators truncate a state by the
singular values of small dense complex matrices, many thousands of times per
run, and keep the singular vectors as an orthonormal basis. This crate gives
them a singular value decomposition (SVD) they can trust, and its
truncation, with the product, thin QR and LQ decompositions, adjoint and
norms they also need. Its intended first consumer is `canonical_mps`.
[Terms](docs/algorithms.md#terms) defines the words of linear algebra used
here.

**The problem.** The matrices met in MPS simulations are often
rank-deficient, with repeated singular values. General SVDs have returned
factors that do not give back such a matrix, without reporting a failure. A
simulator acting on them truncates the wrong state, silently.

**The approach** ([the steps](docs/algorithms.md#the-checked-svd)):

- a column-pivoted QR trims the matrix to full rank, leaving out only
  rounding;
- one-sided Jacobi rotations factor what is left, or report a failure after
  a cap of sweeps;
- every answer is checked against the matrix.

## The checked SVD

[`Svd::of`](src/svd.rs) answers `a = u·diag(s)·v†` with
`1 ≤ r ≤ min(m, n)` nonincreasing values, or an [`SvdError`](src/svd.rs).
Its doc states each guarantee exactly; in short:

- **Checked factors:** the factors give back `a`, and the singular vectors
  are orthonormal, each to within a bound that grows with the matrix's size,
  evaluated at the scale [its doc](src/svd.rs) states. The bound's factor,
  50, is the threshold LAPACK's SVD tests use.
- **Only rounding left out:** it drops only rows of the pivoted QR's `R`
  whose joint norm is within `max(m, n) · ε` (`ε = f64::EPSILON`) times its
  largest row's.
- **Wide range:** it answers down to subnormal entries while its largest
  singular value is in `f64`'s normal range.

`Svd::truncated(k)` keeps the first `k` values and their vectors. A caller
multiplying the values into a factor does so at the checks' scale, as
[its doc](src/svd.rs) shows.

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

## Matrices, decompositions and norms

- [`Matrix` and `MatrixRef`](src/matrix.rs): a dense complex matrix, owned
  or borrowed, column-major, with its product and adjoint.
- [`Qr::of`](src/qr.rs) and [`Lq::of`](src/lq.rs): the thin QR and LQ
  decompositions, by Householder reflections. They are not checked.
- [`norm`, `squared_norm` and `norm_divided_by`](src/norms.rs). The last
  stays in range for a positive divisor near the largest modulus, and 1 for
  the zero vector.

The products and QRs sit behind the crate-private trait
[`Kernels`](src/kernels.rs), so replacing their implementation changes none
of the SVD's rules.

## Tests

Each module's tests sit beside it, in its folder's `tests.rs` (for instance
[`src/svd/tests.rs`](src/svd/tests.rs)). They cover random, rank-deficient,
degenerate and graded matrices, entries from subnormal to near `f64::MAX`,
the trim, the truncation and the errors.

## Platforms

| Platform               | Builds                | Tests run |
| ---------------------- | --------------------- | --------- |
| Linux, macOS, Windows  | Yes                   | Yes       |
| WebAssembly (`wasm32`) | Yes (not built in CI) | No        |

Each computation runs on the calling thread, in pure Rust.
