// Copyright (c) Microsoft Corporation.
// Licensed under the MIT License.

//! The engine's default cutoff and its operator rank cutoff, with their
//! reasons.

/// The cutoff of [`CanonicalMpsEngine::new`](super::CanonicalMpsEngine::new).
/// A split drops singular values whose squares sum to at most this
/// fraction of all their squares.
/// [`with_cutoff`](super::CanonicalMpsEngine::with_cutoff) states the
/// bounds, and what a smaller or larger cutoff trades.
///
/// A cutoff of zero keeps every value above rounding's size, those just
/// above it included. That grows the bonds and the time. Measured on the
/// CPU, with fusion (as [`new`](super::CanonicalMpsEngine::new) makes the
/// engine), on an Ising quench of 16 qubits, depth 20, with `χ` 256: the
/// largest bond at rest was 254 against 138 at this cutoff, and the run
/// took about 2.7 times as long.
pub const DEFAULT_CUTOFF: f64 = 1e-14;

/// The relative size at or below which a singular value of a window's
/// operator is rounding, when the operator, a `rows × cols` matrix, is
/// factored into a matrix product operator ([`mpo`](super::mpo)):
/// `max(rows, cols) · ε`, with `ε` = [`f64::EPSILON`]. The factoring drops
/// the values at or below it times the largest.
///
/// [`Svd::of`](dense_linalg::Svd::of) already trims the values its
/// rank-revealing QR finds to be rounding, with a tolerance of this size.
/// A pivoted QR is not perfectly rank-revealing, so a few such values may
/// stay; this cutoff drops them, so that they do not grow the operator's
/// bond, and with it every bond of the span before its splits. It drops
/// nothing larger: a genuine part of the operator, such as a two-qubit
/// rotation by an angle of `1e-12`, is kept at any cutoff of the engine,
/// `0` included. So what the retained weight does not count is rounding.
pub(super) fn operator_rank_cutoff(rows: usize, cols: usize) -> f64 {
    #[expect(clippy::cast_precision_loss, reason = "a matrix's side, far below 2⁵³")]
    let longer_side = rows.max(cols) as f64;
    longer_side * f64::EPSILON
}
