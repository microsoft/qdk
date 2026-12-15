// Copyright (c) Microsoft Corporation.
// Licensed under the MIT License.

//! [`DefectiveFakeAlgebra`]: the CPU algebra with one rule of the
//! contract broken, so that the kit's tests can show which case catches
//! each fault.
//!
//! Its tensors are shared buffers that a drop fills with NaN, as a backend
//! frees its memory, so that a duplicate that shares its source's storage
//! shows; its reads copy, and refuse a read past a tensor's end with an
//! error, so that the kit's own reads are checked to stay within bounds.

use crate::CpuAlgebra;
use crate::CpuAlgebraError;
use crate::site_algebra::{
    CentreSide, GateSplitCall, GateSplitOutcome, QrMoveCall, QrMoveOutcome, SiteAlgebra,
};
use dense_linalg::{Lq, Matrix, Qr};
use num_complex::Complex64;
use std::borrow::Cow;
use std::cell::RefCell;
use std::rc::Rc;

/// The rule a [`DefectiveFakeAlgebra`] breaks, each as a backend might.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Defect {
    /// A read returns one element fewer than asked.
    ShortRead,
    /// A read returns as many elements as asked, its first one negated.
    AlteredRead,
    /// A duplicate holds its source's elements rotated by one.
    ShiftedDuplicate,
    /// A duplicate shares its source's storage.
    AliasedDuplicate,
    /// An upload and a duplicate each hold one zero more than their
    /// elements, so that a read of one more answers it.
    StorageHeldPastItsEnd,
    /// A split reads the two-site gate transposed.
    TransposedGate,
    /// A split sums the pair over only the bond indices below the smaller
    /// of `θ`'s sides, as a backend that takes the pair's bond to be at
    /// most those sides would.
    BondContractionCutShort,
    /// A split keeps the smallest values within its bond, not the largest.
    SmallestValuesKept,
    /// A split absorbs the kept values without dividing them by their
    /// norm.
    UnnormalisedValues,
    /// A split that truncates gives a product about 1e-5 off its truncated
    /// SVD, as an SVD converged only that far would: the first kept
    /// value's index on the centre's site scaled by 1 + 1e-5, the site then
    /// renormalised. Its norm, isometry, bond and retained fraction stay
    /// right.
    RoughlyConvergedTruncatedSvd,
    /// A capped split, or one at a cutoff above zero, that keeps the whole
    /// smaller side of `θ` turns the phase of its centre's qubit One by
    /// 1e-6: a product about 1e-6 off `θ/‖θ‖`, its norm, isometry, bond and
    /// retained fraction right. A split without cap or cutoff is right.
    PhaseOffOnAFullBond,
    /// As [`Defect::PhaseOffOnAFullBond`], but on a split that keeps every
    /// value (a retained fraction of exactly 1) with a bond below `θ`'s
    /// smaller side, as a backend's path for a `θ` of lower rank might, cap
    /// or none.
    PhaseOffOnARankDeficientFullSpectrum,
    /// A split ignores its cap.
    CapIgnored,
    /// A split reports a bond of zero.
    ZeroBond,
    /// A split whose bond is smaller than its cap and the pair's bond pads
    /// it with zeros to the smaller of those two: it bounds the bond by the
    /// pair's bond, not by `θ`'s sides.
    BondPaddedToThePairsBond,
    /// A split absorbs the values on the side away from the centre.
    CentreOnTheWrongSide,
    /// A split at a cutoff above zero scales the first bond index of the
    /// site away from the centre by 2 and that of the centre's site by
    /// ½: the product is unchanged, the isometry lost.
    BondScaledAtAPositiveCutoff,
    /// A split at a cutoff above zero returns sites of NaN, with the bond
    /// and the retained fraction right.
    NanSitesAtAPositiveCutoff,
    /// A split drops up to twice its cutoff's share.
    CutoffDoubled,
    /// A split takes a cutoff of zero as 1e-12.
    SmallValuesDroppedAtCutoffZero,
    /// A split reports the square root of its retained fraction.
    RootOfTheRetainedFraction,
    /// A split that drops nothing reports a retained fraction one rounding
    /// below 1.
    RetainedFractionBelowOne,
    /// A split that drops nothing reports a retained fraction two roundings
    /// above 1.
    RetainedFractionAboveOne,
    /// A split at a cutoff above zero reports a retained fraction of NaN,
    /// with the sites and the bond right.
    NanFractionAtAPositiveCutoff,
    /// A split that meets a tail of exactly its cutoff's share drops it,
    /// and reports the retained fraction of keeping it.
    TieTakenOneWayReportedTheOther,
    /// A move zeroes the last column of the left site and the last row of
    /// the right one.
    TruncatingMove,
    /// A move applies its one-site gate to the site the centre reaches.
    GateOnTheWrongSite,
    /// A move reports the pair's bond unchanged.
    MoveBondUnchanged,
    /// A move doubles the site the centre leaves and halves the other.
    FactorLeftOnTheLeavingSite,
    /// A move toward the side it holds inverts the remaining factor to get
    /// the isometry, as a QR (or LQ) by Cholesky does: where the site it
    /// leaves has lower rank than its side, the isometry's columns (rows,
    /// moving left) past the rank are NaN.
    NanIsometryBelowFullRank(CentreSide),
    /// A move toward the side it holds returns sites of NaN when the site
    /// it leaves has an exactly zero bond slice (a zero column moving
    /// right, a zero row moving left), as a QR that divides each column by
    /// its norm would.
    NanOnAZeroBondSlice(CentreSide),
    /// As [`Defect::NanOnAZeroBondSlice`], but only for a zero slice past
    /// the first bond index, as a QR whose first step alone handles a zero
    /// column would: the slice a projection on One leaves on a Bell pair.
    NanOnALaterZeroBondSlice(CentreSide),
    /// As [`Defect::NanOnAZeroBondSlice`], but only for a zero slice neither
    /// first nor last, as a QR whose first and last steps alone handle a
    /// zero column would.
    NanOnAMiddleZeroBondSlice(CentreSide),
    /// A move toward the side it holds returns sites of NaN when the site it
    /// leaves has two zero bond slices or more, while one is handled, as a
    /// QR that completes a single missing column would.
    NanOnSeveralZeroBondSlices(CentreSide),
    /// A move toward the side it holds returns sites of NaN when the site it
    /// leaves, gated, is of lower rank than its side yet has no exactly zero
    /// row or column, as a QR that detects rank deficiency only by zeros
    /// would.
    NanOnALowerRankWithoutZeros(CentreSide),
    /// A move toward the side it holds returns sites of NaN when every
    /// element of the leaving site's qubit Zero is zero, as after a
    /// projection on One, while a projection on Zero takes the CPU move.
    NanAfterAProjectionOnOne(CentreSide),
    /// A move fails.
    MoveFails,
    /// A split or a move zeroes its left input.
    InputsOverwritten,
    /// A split holds its new sites padded with zeros to the smaller of its
    /// cap and `θ`'s sides, not to its bond, and a move holds each new site
    /// with one zero more.
    SitesHeldPastTheirEnd,
}

/// The CPU algebra with `defect`, or with none.
pub(super) struct DefectiveFakeAlgebra {
    defect: Option<Defect>,
}

impl DefectiveFakeAlgebra {
    /// The CPU algebra with no defect, on [`DefectiveTensor`]s.
    pub(super) fn faithful() -> Self {
        Self { defect: None }
    }

    /// The CPU algebra with `defect`.
    pub(super) fn with(defect: Defect) -> Self {
        Self {
            defect: Some(defect),
        }
    }

    fn has(&self, defect: Defect) -> bool {
        self.defect == Some(defect)
    }

    /// Zeroes `input` if the defect is [`Defect::InputsOverwritten`].
    fn overwrite_if_defective(&self, input: &DefectiveTensor) {
        if self.has(Defect::InputsOverwritten) {
            input.0.borrow_mut().fill(Complex64::ZERO);
        }
    }

    /// The CPU algebra's split of `call` at `settings`, which may differ
    /// from the call's own: the pair summed over the first
    /// `settings.bond_summed` bond indices.
    fn split_at(
        call: &GateSplitCall<'_, DefectiveTensor>,
        settings: &SplitSettings,
    ) -> Result<GateSplitOutcome<Vec<Complex64>>, DefectiveError> {
        let (bond, summed) = (call.bond, settings.bond_summed);
        let left = call.left.values()[..2 * call.left_extent * summed].to_vec();
        let right: Vec<Complex64> = (call.right.values().chunks_exact(bond))
            .flat_map(|column| column[..summed].to_vec())
            .collect();
        let inner = GateSplitCall {
            left: &left,
            right: &right,
            left_extent: call.left_extent,
            bond: summed,
            right_extent: call.right_extent,
            gate: settings.gate,
            max_extent: settings.max_extent,
            cutoff: settings.cutoff,
            centre: settings.centre,
        };
        Ok(CpuAlgebra.gate_split(&inner)?)
    }

    /// The settings a split of `call` runs at: the call's own, or those
    /// the defect misreads them as.
    fn split_settings_as_read(&self, call: &GateSplitCall<'_, DefectiveTensor>) -> SplitSettings {
        let mut settings = SplitSettings {
            gate: call.gate,
            max_extent: call.max_extent,
            cutoff: call.cutoff,
            centre: call.centre,
            bond_summed: call.bond,
        };
        match self.defect {
            Some(Defect::TransposedGate) => {
                settings.gate = std::array::from_fn(|i| call.gate[(i % 4) * 4 + i / 4]);
            }
            Some(Defect::BondContractionCutShort) => {
                let sides = (2 * call.left_extent).min(2 * call.right_extent);
                settings.bond_summed = call.bond.min(sides);
            }
            Some(Defect::CapIgnored) => settings.max_extent = usize::MAX,
            Some(Defect::CentreOnTheWrongSide) => settings.centre = other_side(call.centre),
            Some(Defect::CutoffDoubled) => settings.cutoff = (2.0 * call.cutoff).min(0.9),
            Some(Defect::SmallValuesDroppedAtCutoffZero) => {
                settings.cutoff = call.cutoff.max(1e-12);
            }
            Some(Defect::TieTakenOneWayReportedTheOther) => {
                settings.cutoff = (call.cutoff * (1.0 + 1e-6)).min(1.0 - f64::EPSILON / 2.0);
            }
            _ => {}
        }
        settings
    }

    /// Alters `outcome`, the split of `call` at `settings`, as the defect
    /// does after the split.
    #[expect(
        clippy::float_cmp,
        reason = "the defects alter a retained fraction of exactly 1"
    )]
    fn alter_split_outcome(
        &self,
        call: &GateSplitCall<'_, DefectiveTensor>,
        settings: &SplitSettings,
        outcome: &mut GateSplitOutcome<Vec<Complex64>>,
    ) -> Result<(), DefectiveError> {
        let rows = 2 * call.left_extent;
        let cols = 2 * call.right_extent;
        match self.defect {
            Some(Defect::SmallestValuesKept) => {
                let untruncated = SplitSettings {
                    max_extent: usize::MAX,
                    cutoff: 0.0,
                    ..*settings
                };
                let full = Self::split_at(call, &untruncated)?;
                keep_the_smallest_values(outcome, &full, rows, cols, settings.centre);
            }
            Some(Defect::UnnormalisedValues) => {
                let scale = outcome.retained_fraction.sqrt();
                for x in centre_site(outcome, settings.centre) {
                    *x *= scale;
                }
            }
            Some(Defect::RoughlyConvergedTruncatedSvd)
                if call.max_extent != usize::MAX || call.cutoff > 0.0 =>
            {
                move_the_first_kept_value(outcome, rows, settings.centre);
            }
            Some(Defect::PhaseOffOnAFullBond)
                if outcome.bond == rows.min(cols)
                    && (call.max_extent != usize::MAX || call.cutoff > 0.0) =>
            {
                turn_the_centres_one(outcome, call.left_extent, settings.centre);
            }
            Some(Defect::PhaseOffOnARankDeficientFullSpectrum)
                if outcome.bond < rows.min(cols) && outcome.retained_fraction == 1.0 =>
            {
                turn_the_centres_one(outcome, call.left_extent, settings.centre);
            }
            Some(Defect::RootOfTheRetainedFraction) => {
                outcome.retained_fraction = outcome.retained_fraction.sqrt();
            }
            Some(Defect::RetainedFractionBelowOne) if outcome.retained_fraction == 1.0 => {
                outcome.retained_fraction = 1.0 - f64::EPSILON;
            }
            Some(Defect::RetainedFractionAboveOne) if outcome.retained_fraction == 1.0 => {
                outcome.retained_fraction = 1.0 + 2.0 * f64::EPSILON;
            }
            Some(Defect::NanFractionAtAPositiveCutoff) if call.cutoff > 0.0 => {
                outcome.retained_fraction = f64::NAN;
            }
            Some(Defect::NanSitesAtAPositiveCutoff) if call.cutoff > 0.0 => {
                let nan = Complex64::new(f64::NAN, f64::NAN);
                outcome.left.fill(nan);
                outcome.right.fill(nan);
            }
            Some(Defect::BondScaledAtAPositiveCutoff) if call.cutoff > 0.0 => {
                scale_the_first_bond_index(outcome, rows, settings.centre);
            }
            Some(Defect::TieTakenOneWayReportedTheOther) => {
                let kept = SplitSettings {
                    cutoff: call.cutoff * (1.0 - 1e-6),
                    ..*settings
                };
                let other = Self::split_at(call, &kept)?;
                outcome.retained_fraction = other.retained_fraction;
            }
            Some(Defect::SitesHeldPastTheirEnd) => {
                let capacity = settings.max_extent.min(rows).min(cols);
                outcome.left.resize(rows * capacity, Complex64::ZERO);
                outcome.right.resize(capacity * cols, Complex64::ZERO);
            }
            Some(Defect::ZeroBond) => outcome.bond = 0,
            Some(Defect::BondPaddedToThePairsBond) => {
                pad_bond(outcome, rows, settings.max_extent.min(call.bond));
            }
            _ => {}
        }
        Ok(())
    }

    /// Alters `outcome`, the move of `call`, as the defect does after the
    /// move.
    fn alter_move_outcome(
        &self,
        call: &QrMoveCall<'_, DefectiveTensor>,
        outcome: &mut QrMoveOutcome<Vec<Complex64>>,
    ) {
        let (l, r) = (call.left_extent, call.right_extent);
        let k = outcome.bond;
        match self.defect {
            Some(Defect::TruncatingMove) if k > 1 => {
                outcome.left[2 * l * (k - 1)..].fill(Complex64::ZERO);
                for j in 0..2 * r {
                    outcome.right[k * j + k - 1] = Complex64::ZERO;
                }
            }
            Some(Defect::MoveBondUnchanged) => outcome.bond = call.bond,
            Some(Defect::FactorLeftOnTheLeavingSite) => {
                let (leaving, reached) = match call.centre {
                    CentreSide::Right => (&mut outcome.left, &mut outcome.right),
                    CentreSide::Left => (&mut outcome.right, &mut outcome.left),
                };
                for x in leaving {
                    *x *= 2.0;
                }
                for x in reached {
                    *x *= 0.5;
                }
            }
            Some(Defect::SitesHeldPastTheirEnd) => {
                outcome.left.push(Complex64::ZERO);
                outcome.right.push(Complex64::ZERO);
            }
            Some(Defect::NanIsometryBelowFullRank(side)) if side == call.centre => {
                nan_isometry_past_the_rank(call, outcome);
            }
            Some(Defect::NanOnAZeroBondSlice(side))
                if side == call.centre && !zero_bond_slices(call).is_empty() =>
            {
                let nan = Complex64::new(f64::NAN, f64::NAN);
                outcome.left.fill(nan);
                outcome.right.fill(nan);
            }
            Some(Defect::NanOnALaterZeroBondSlice(side))
                if side == call.centre && zero_bond_slices(call).iter().any(|&j| j > 0) =>
            {
                let nan = Complex64::new(f64::NAN, f64::NAN);
                outcome.left.fill(nan);
                outcome.right.fill(nan);
            }
            Some(Defect::NanOnAMiddleZeroBondSlice(side))
                if side == call.centre
                    && (zero_bond_slices(call).iter()).any(|&j| j > 0 && j + 1 < call.bond) =>
            {
                let nan = Complex64::new(f64::NAN, f64::NAN);
                outcome.left.fill(nan);
                outcome.right.fill(nan);
            }
            Some(Defect::NanOnSeveralZeroBondSlices(side))
                if side == call.centre && zero_bond_slices(call).len() >= 2 =>
            {
                let nan = Complex64::new(f64::NAN, f64::NAN);
                outcome.left.fill(nan);
                outcome.right.fill(nan);
            }
            Some(Defect::NanOnALowerRankWithoutZeros(side))
                if side == call.centre && of_lower_rank_without_zeros(call) =>
            {
                let nan = Complex64::new(f64::NAN, f64::NAN);
                outcome.left.fill(nan);
                outcome.right.fill(nan);
            }
            Some(Defect::NanAfterAProjectionOnOne(side))
                if side == call.centre && leaves_no_zero_value(call) =>
            {
                let nan = Complex64::new(f64::NAN, f64::NAN);
                outcome.left.fill(nan);
                outcome.right.fill(nan);
            }
            _ => {}
        }
    }
}

/// A split's gate, cap, cutoff and centre, as a [`DefectiveFakeAlgebra`]
/// reads them, and the number of the pair's bond indices it sums over.
#[derive(Clone, Copy)]
struct SplitSettings {
    gate: [Complex64; 16],
    max_extent: usize,
    cutoff: f64,
    centre: CentreSide,
    bond_summed: usize,
}

/// A [`DefectiveFakeAlgebra`]'s tensor: a buffer the tensor's duplicates may
/// share, filled with NaN when the tensor is dropped.
pub(super) struct DefectiveTensor(Rc<RefCell<Vec<Complex64>>>);

impl DefectiveTensor {
    fn new(values: Vec<Complex64>) -> Self {
        Self(Rc::new(RefCell::new(values)))
    }

    fn values(&self) -> Vec<Complex64> {
        self.0.borrow().clone()
    }
}

impl Drop for DefectiveTensor {
    fn drop(&mut self) {
        self.0.borrow_mut().fill(Complex64::new(f64::NAN, f64::NAN));
    }
}

/// Why a [`DefectiveFakeAlgebra`]'s call failed.
#[derive(Debug, thiserror::Error)]
pub(super) enum DefectiveError {
    #[error(transparent)]
    Cpu(#[from] CpuAlgebraError),
    #[error("a read of {len} elements of a tensor of {held}")]
    ReadPastTheEnd { len: usize, held: usize },
    #[error("the move failed")]
    MoveFailed,
}

impl SiteAlgebra for DefectiveFakeAlgebra {
    type Tensor = DefectiveTensor;
    type Error = DefectiveError;

    fn upload(&self, values: &[Complex64]) -> Result<Self::Tensor, Self::Error> {
        let mut stored = values.to_vec();
        if self.has(Defect::StorageHeldPastItsEnd) {
            stored.push(Complex64::ZERO);
        }
        Ok(DefectiveTensor::new(stored))
    }

    fn read<'t>(
        &self,
        tensor: &'t Self::Tensor,
        len: usize,
    ) -> Result<Cow<'t, [Complex64]>, Self::Error> {
        let values = tensor.0.borrow();
        if len > values.len() {
            return Err(DefectiveError::ReadPastTheEnd {
                len,
                held: values.len(),
            });
        }
        let len = if self.has(Defect::ShortRead) {
            len.saturating_sub(1)
        } else {
            len
        };
        let mut read = values[..len].to_vec();
        if self.has(Defect::AlteredRead)
            && let Some(first) = read.first_mut()
        {
            *first = -*first;
        }
        Ok(Cow::Owned(read))
    }

    fn duplicate(&self, tensor: &Self::Tensor, len: usize) -> Result<Self::Tensor, Self::Error> {
        if self.has(Defect::AliasedDuplicate) {
            return Ok(DefectiveTensor(Rc::clone(&tensor.0)));
        }
        let mut copy = tensor.0.borrow()[..len].to_vec();
        if self.has(Defect::ShiftedDuplicate) {
            copy.rotate_left(1);
        }
        if self.has(Defect::StorageHeldPastItsEnd) {
            copy.push(Complex64::ZERO);
        }
        Ok(DefectiveTensor::new(copy))
    }

    fn gate_split(
        &self,
        call: &GateSplitCall<'_, Self::Tensor>,
    ) -> Result<GateSplitOutcome<Self::Tensor>, Self::Error> {
        let settings = self.split_settings_as_read(call);
        let mut outcome = Self::split_at(call, &settings)?;
        self.overwrite_if_defective(call.left);
        self.alter_split_outcome(call, &settings, &mut outcome)?;
        Ok(GateSplitOutcome {
            left: DefectiveTensor::new(outcome.left),
            right: DefectiveTensor::new(outcome.right),
            bond: outcome.bond,
            retained_fraction: outcome.retained_fraction,
        })
    }

    fn qr_move(
        &self,
        call: &QrMoveCall<'_, Self::Tensor>,
    ) -> Result<QrMoveOutcome<Self::Tensor>, Self::Error> {
        if self.has(Defect::MoveFails) {
            return Err(DefectiveError::MoveFailed);
        }
        let (l, m, r) = (call.left_extent, call.bond, call.right_extent);
        let (mut left, mut right) = (call.left.values(), call.right.values());
        let mut gate = call.gate;
        if self.has(Defect::GateOnTheWrongSite)
            && let Some(g) = gate.take()
        {
            match call.centre {
                CentreSide::Right => apply_one(&mut right, m, r, &g),
                CentreSide::Left => apply_one(&mut left, l, m, &g),
            }
        }
        let inner = QrMoveCall {
            left: &left,
            right: &right,
            left_extent: l,
            bond: m,
            right_extent: r,
            gate,
            centre: call.centre,
        };
        let mut outcome = CpuAlgebra
            .qr_move(&inner)
            .expect("the CPU algebra's moves never fail");
        self.overwrite_if_defective(call.left);
        self.alter_move_outcome(call, &mut outcome);
        Ok(QrMoveOutcome {
            left: DefectiveTensor::new(outcome.left),
            right: DefectiveTensor::new(outcome.right),
            bond: outcome.bond,
        })
    }
}

fn other_side(centre: CentreSide) -> CentreSide {
    match centre {
        CentreSide::Left => CentreSide::Right,
        CentreSide::Right => CentreSide::Left,
    }
}

/// The site of `outcome` that holds the centre.
fn centre_site(
    outcome: &mut GateSplitOutcome<Vec<Complex64>>,
    centre: CentreSide,
) -> &mut Vec<Complex64> {
    match centre {
        CentreSide::Left => &mut outcome.left,
        CentreSide::Right => &mut outcome.right,
    }
}

/// Replaces `outcome`'s sites, of bond `k`, with the `k` smallest values'
/// columns and rows of `full`, the untruncated split of `n` values: the
/// left site's last `k` columns (`rows` each) and the right site's last
/// `k` rows (of `cols` columns). Then the centre's site is normalised.
fn keep_the_smallest_values(
    outcome: &mut GateSplitOutcome<Vec<Complex64>>,
    full: &GateSplitOutcome<Vec<Complex64>>,
    rows: usize,
    cols: usize,
    centre: CentreSide,
) {
    let (n, k) = (full.bond, outcome.bond);
    outcome.left = full.left[rows * (n - k)..].to_vec();
    outcome.right = (0..cols)
        .flat_map(|j| full.right[n * j + n - k..n * (j + 1)].iter().copied())
        .collect();
    let site = centre_site(outcome, centre);
    let norm = site.iter().map(Complex64::norm_sqr).sum::<f64>().sqrt();
    for x in site {
        *x /= norm;
    }
}

/// Multiplies the elements of `outcome`'s centre site whose qubit is One by
/// the phase `exp(i·1e-6)`: a change of the state, not a global phase. The
/// centre on the left is `[left_extent, 2, bond]`, on the right
/// `[bond, 2, right_extent]`.
fn turn_the_centres_one(
    outcome: &mut GateSplitOutcome<Vec<Complex64>>,
    left_extent: usize,
    centre: CentreSide,
) {
    let run = match centre {
        CentreSide::Left => left_extent,
        CentreSide::Right => outcome.bond,
    };
    let phase = Complex64::from_polar(1.0, 1e-6);
    for (at, x) in centre_site(outcome, centre).iter_mut().enumerate() {
        if (at / run) % 2 == 1 {
            *x *= phase;
        }
    }
}

/// Scales the first bond index of `outcome`'s centre site by 1 + 1e-5,
/// then divides that site by the norm it gained, so that the product moves
/// by about 1e-5 among the kept values while its norm and the other site
/// stay as they were. The left site's columns have `rows` elements.
fn move_the_first_kept_value(
    outcome: &mut GateSplitOutcome<Vec<Complex64>>,
    rows: usize,
    centre: CentreSide,
) {
    let bond = outcome.bond;
    let site = centre_site(outcome, centre);
    let norm_of = |site: &[Complex64]| site.iter().map(Complex64::norm_sqr).sum::<f64>().sqrt();
    let before = norm_of(site);
    let first_index: Vec<usize> = match centre {
        CentreSide::Left => (0..rows).collect(),
        CentreSide::Right => (0..site.len()).step_by(bond).collect(),
    };
    for at in first_index {
        site[at] *= 1.0 + 1e-5;
    }
    let after = norm_of(site);
    for x in site.iter_mut() {
        *x *= before / after;
    }
}

/// Scales the first bond index of `outcome`'s sites, `L·D` and `D⁻¹·R`,
/// with `D = diag(2, 1, …)` when the centre is on the right and its
/// inverse when on the left: the product is unchanged, the isometry lost.
/// The left site's columns have `rows` elements.
fn scale_the_first_bond_index(
    outcome: &mut GateSplitOutcome<Vec<Complex64>>,
    rows: usize,
    centre: CentreSide,
) {
    let (left_scale, right_scale) = match centre {
        CentreSide::Right => (2.0, 0.5),
        CentreSide::Left => (0.5, 2.0),
    };
    for x in &mut outcome.left[..rows] {
        *x *= left_scale;
    }
    for x in outcome.right.iter_mut().step_by(outcome.bond) {
        *x *= right_scale;
    }
}

/// Pads `outcome`'s bond with zeros up to `padded`, when that is larger:
/// zero columns after the left site's (`rows` each), zero rows below the
/// right site's.
fn pad_bond(outcome: &mut GateSplitOutcome<Vec<Complex64>>, rows: usize, padded: usize) {
    let kept = outcome.bond;
    if padded > kept {
        outcome.left.resize(rows * padded, Complex64::ZERO);
        outcome.right = (outcome.right.chunks_exact(kept))
            .flat_map(|column| {
                let zeros = std::iter::repeat_n(Complex64::ZERO, padded - kept);
                column.iter().copied().chain(zeros)
            })
            .collect();
        outcome.bond = padded;
    }
}

/// Whether every element of the qubit's value Zero is zero in the site
/// `call` leaves, as after a projection on One: in the layout, the first
/// run of each `2·left_extent` (moving right) or `2·bond` (moving left).
fn leaves_no_zero_value(call: &QrMoveCall<'_, DefectiveTensor>) -> bool {
    let (site, run) = match call.centre {
        CentreSide::Right => (call.left.values(), call.left_extent),
        CentreSide::Left => (call.right.values(), call.bond),
    };
    (site.chunks_exact(2 * run)).all(|block| block[..run].iter().all(|x| *x == Complex64::ZERO))
}

/// The bond indices at which the site `call` leaves has an exactly zero
/// slice: zero columns of the left site's `(2·l) × m` matrix moving right,
/// zero rows of the right site's `m × (2·r)` one moving left.
fn zero_bond_slices(call: &QrMoveCall<'_, DefectiveTensor>) -> Vec<usize> {
    let (l, m, r) = (call.left_extent, call.bond, call.right_extent);
    let zero = |x: &Complex64| *x == Complex64::ZERO;
    match call.centre {
        CentreSide::Right => {
            let left = call.left.values();
            (0..m)
                .filter(|&j| left[2 * l * j..2 * l * (j + 1)].iter().all(zero))
                .collect()
        }
        CentreSide::Left => {
            let right = call.right.values();
            (0..m)
                .filter(|&row| (0..2 * r).all(|column| zero(&right[row + m * column])))
                .collect()
        }
    }
}

/// Sets to NaN each column (row, moving left) `j` of the isometry in
/// `outcome`, the move of `call`, whose remaining factor's diagonal entry
/// `j` is zero to rounding: the columns a QR by Cholesky, which divides by
/// that entry, cannot give.
fn nan_isometry_past_the_rank(
    call: &QrMoveCall<'_, DefectiveTensor>,
    outcome: &mut QrMoveOutcome<Vec<Complex64>>,
) {
    let (l, m, r) = (call.left_extent, call.bond, call.right_extent);
    let k = outcome.bond;
    let nan = Complex64::new(f64::NAN, f64::NAN);
    let (mut left, mut right) = (call.left.values(), call.right.values());
    match call.centre {
        CentreSide::Right => {
            if let Some(gate) = &call.gate {
                apply_one(&mut left, l, m, gate);
            }
            let remainder = Qr::of(Matrix::new(2 * l, m, left).view()).r;
            for j in short_of_full_rank(&remainder, k) {
                outcome.left[2 * l * j..2 * l * (j + 1)].fill(nan);
            }
        }
        CentreSide::Left => {
            if let Some(gate) = &call.gate {
                apply_one(&mut right, m, r, gate);
            }
            let remainder = Lq::of(Matrix::new(m, 2 * r, right).view()).l;
            for j in short_of_full_rank(&remainder, k) {
                for column in 0..2 * r {
                    outcome.right[j + k * column] = nan;
                }
            }
        }
    }
}

/// Whether the site `call` leaves, gated, is of lower rank than its side
/// while the site as given has no exactly zero row or column: the rank
/// deficiency a QR cannot see by looking for zeros.
fn of_lower_rank_without_zeros(call: &QrMoveCall<'_, DefectiveTensor>) -> bool {
    let (l, m, r) = (call.left_extent, call.bond, call.right_extent);
    let (mut site, rows, cols) = match call.centre {
        CentreSide::Right => (call.left.values(), 2 * l, m),
        CentreSide::Left => (call.right.values(), m, 2 * r),
    };
    let zero = |x: &Complex64| *x == Complex64::ZERO;
    let zero_column = (site.chunks_exact(rows)).any(|column| column.iter().all(zero));
    let zero_row = (0..rows).any(|row| (0..cols).all(|column| zero(&site[row + rows * column])));
    if zero_column || zero_row {
        return false;
    }
    if let Some(gate) = &call.gate {
        match call.centre {
            CentreSide::Right => apply_one(&mut site, l, m, gate),
            CentreSide::Left => apply_one(&mut site, m, r, gate),
        }
    }
    let k = rows.min(cols);
    let remainder = match call.centre {
        CentreSide::Right => Qr::of(Matrix::new(rows, cols, site).view()).r,
        CentreSide::Left => Lq::of(Matrix::new(rows, cols, site).view()).l,
    };
    !short_of_full_rank(&remainder, k).is_empty()
}

/// The indices `j < k` whose diagonal entry of `remainder` is at most
/// 1e-12 of the largest: zero to rounding.
fn short_of_full_rank(remainder: &Matrix, k: usize) -> Vec<usize> {
    let rows = remainder.rows();
    let diagonal: Vec<f64> = (0..k)
        .map(|j| remainder.elements()[j + rows * j].norm())
        .collect();
    let largest = diagonal.iter().copied().fold(0.0, f64::max);
    (0..k).filter(|&j| diagonal[j] <= 1e-12 * largest).collect()
}

/// Applies the one-site `gate` (`G[s, p]` at `2s + p`) to the site of
/// extents `[left, 2, right]`.
fn apply_one(site: &mut [Complex64], left: usize, right: usize, gate: &[Complex64; 4]) {
    for b in 0..right {
        for a in 0..left {
            let at = |s: usize| a + left * (s + 2 * b);
            let (zero, one) = (site[at(0)], site[at(1)]);
            site[at(0)] = gate[0] * zero + gate[1] * one;
            site[at(1)] = gate[2] * zero + gate[3] * one;
        }
    }
}
