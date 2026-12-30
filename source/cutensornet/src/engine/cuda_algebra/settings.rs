// Copyright (c) Microsoft Corporation.
// Licensed under the MIT License.

//! The algebra's fixed settings: the device, the SVD algorithm, the
//! rounding a split's report may carry and the share of rounding's size a
//! split may drop, and how the contractions of a move
//! of the center find and keep their paths. No caller tunes them. The SVD
//! algorithm was chosen by measurement on an A100, given below. The gate
//! split's algorithm and the path settings come from the GPU prototype of
//! this algebra, and were not measured here.
//!
//! A gate split runs cuTensorNet's reduced algorithm
//! (`CUTENSORNET_GATE_SPLIT_ALGO_REDUCED`, described in `gate_split.rs`):
//! its SVD is of the small core alone, not of the whole gated pair. The
//! native calls fix it (`TensorCalls::gate_split_workspace_sizes`), so no
//! setting here holds it.

use crate::engine::native_calls::tensor_calls::SvdSetting;

/// The CUDA device every algebra runs on. A process that runs on another
/// device selects it with `CUDA_VISIBLE_DEVICES`.
pub(super) const DEVICE_ORDINAL: i32 = 0;

/// The SVD algorithm of every gate split: LAPACK's `gesvd`, through
/// cuSOLVER.
///
/// GESVDR cannot apply a discarded-weight cutoff, which every split asks
/// for. GESVDP ran in 0.39 to 0.88 of GESVD's time at bonds 8 to 512, but
/// its factors were off by 2.2e-7 on rank-deficient splits, where the
/// canonical MPS's tests ask for 1e-10. It also failed with
/// `CUSOLVER_ERROR` (status 25) within 26 s of an H₂ shot and at the 24th
/// step of an 8-site polyene (cuTensorNet 2.13.0, CUDA 12.9, on an A100).
pub(super) const SVD_ALGORITHM: SvdSetting = SvdSetting::AlgorithmGesvd;

/// How far below zero a gate split's reported discarded weight may lie and
/// still be read as zero, nothing discarded. cuTensorNet reports the
/// weight rounded: a split that discarded nothing reported -2.2e-16 on an
/// A100, as one minus a retained fraction rounded above 1 would.
///
/// It is a constant, far above that rounding, and still refuses a negative
/// weight of any real size, a library fault. For scale: summing `k`
/// squares, in any order, rounds by about `k·ε` at worst, 9.1e-13 at
/// `k` = 4,096 (a pair whose outer bonds are 2,048), still below it.
/// cuTensorNet does not document how it computes the weight, so this is a
/// check of its reports, not a bound the library promises.
pub(super) const DISCARDED_WEIGHT_TOLERANCE: f64 = 1e-12;

/// The share of the squared singular values a gate split may drop beyond
/// its cutoff as values of rounding's size. `GateSplitCall::cutoff`'s
/// contract allows that much: it is `canonical_mps`'s conformance kit's
/// allowance (`ROUNDING_SHARE` in its `conformance/gate_split.rs`), which
/// the kit keeps private, so it is written again here and must stay equal
/// to it. The split's numerical-rank threshold is capped by it
/// (`gate_split.rs`).
pub(super) const ROUNDING_SHARE: f64 = 1e-20;

/// The device memory, in bytes, the path search of a contraction may plan
/// for (1 GiB). A pairwise contraction of two sites needs far less, so the
/// limit never shapes the path.
pub(super) const PATH_WORKSPACE_LIMIT: u64 = 1 << 30;

/// The prepared contraction networks kept, one per shape
/// (`contraction.rs`), before all are released and the cache starts again.
/// The bound keeps a run of ever new shapes from holding native objects
/// without limit.
pub(super) const NETWORKS_KEPT: usize = 512;
