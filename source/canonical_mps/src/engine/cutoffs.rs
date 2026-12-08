// Copyright (c) Microsoft Corporation.
// Licensed under the MIT License.

//! The engine's default cutoff and its operator rank cutoff, with their
//! reasons.

/// The cutoff of [`CanonicalMpsEngine::new`](super::CanonicalMpsEngine::new),
/// a fraction of a split's weight
/// ([`with_cutoff`](super::CanonicalMpsEngine::with_cutoff)).
///
/// It is not zero because a cutoff of zero keeps every value above
/// rounding's size, those just above it included, which grows the bonds and
/// the time. Measured on the CPU, with fusion, on an Ising quench of 16
/// qubits, depth 20, with `χ` 256: the largest bond at rest was 254 against
/// 138 at this cutoff, and the run took about 2.7 times as long.
pub const DEFAULT_CUTOFF: f64 = 1e-14;

/// The relative size at or below which a singular value of a window's
/// operator, a `rows × cols` matrix, counts as rounding when the operator
/// is factored into a matrix product operator ([`mpo`](super::mpo)): the
/// factoring drops the values at or below it times the largest.
///
/// It exists because [`Svd::of`](dense_linalg::Svd::of) trims the values
/// its rank-revealing QR finds to be rounding, but a pivoted QR is not
/// perfectly rank-revealing: a few such values may stay, and would grow
/// the operator's bond, and with it every bond of the span before its
/// splits. The current implementation scales `f64::EPSILON` by the longer
/// side, as the SVD's own trim does, so that what it drops is rounding and
/// the retained weight need not count it.
pub(super) fn operator_rank_cutoff(rows: usize, cols: usize) -> f64 {
    #[expect(clippy::cast_precision_loss, reason = "a matrix's side, far below 2⁵³")]
    let longer_side = rows.max(cols) as f64;
    longer_side * f64::EPSILON
}
