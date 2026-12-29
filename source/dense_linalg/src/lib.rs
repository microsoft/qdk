// Copyright (c) Microsoft Corporation.
// Licensed under the MIT License.

//! Dense complex matrices with a checked thin singular value decomposition
//! (SVD), and the product, thin QR and LQ decompositions, adjoint and norms
//! that go with it.
//!
//! General SVDs have returned factors that do not give back the matrix,
//! without reporting a failure, on rank-deficient matrices with repeated
//! singular values. [`Svd::of`] either answers factors checked against the
//! matrix or reports a failure ([`SvdError`]). Everything runs on the
//! calling thread, in pure Rust, so the crate builds for WebAssembly.
//!
//! The SVD of a matrix of rank 1, whose one singular value is 5:
//!
//! ```
//! use dense_linalg::{Matrix, Svd};
//! use num_complex::Complex64;
//!
//! // (3, 4)ᵀ·(1, 0, 0): column-major, one column after the other.
//! let x = |re| Complex64::new(re, 0.0);
//! let zero = x(0.0);
//! let a = Matrix::new(2, 3, vec![x(3.0), x(4.0), zero, zero, zero, zero]);
//! let svd = Svd::of(a.view()).expect("a rank-1 matrix passes the checks");
//! assert_eq!(svd.singular_values.len(), 1);
//! assert!((svd.singular_values[0] - 5.0).abs() < 1e-14);
//! ```
//!
//! The crate's `docs/algorithms.md` gives the SVD's steps, and its Terms
//! define each word of numerical linear algebra the crate uses.

pub(crate) mod kernels;
mod lq;
mod matrix;
mod norms;
mod qr;
mod scaling;
pub(crate) mod svd;

pub use self::lq::Lq;
pub use self::matrix::{Matrix, MatrixRef};
pub use self::norms::{norm, norm_divided_by, squared_norm};
pub use self::qr::Qr;
pub use self::svd::{Svd, SvdError};

#[cfg(test)]
mod test_utils;
