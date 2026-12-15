// Copyright (c) Microsoft Corporation.
// Licensed under the MIT License.

//! [`MisreportedBondFakeAlgebra`]: a fake backend algebra whose splits, or
//! whose moves of the centre, report a bond outside their contract's
//! bounds, for the tests that the engine fails such a call rather than
//! store it.

use crate::CpuAlgebra;
use crate::CpuAlgebraError;
use crate::site_algebra::{
    GateSplitCall, GateSplitOutcome, QrMoveCall, QrMoveOutcome, SiteAlgebra,
};
use num_complex::Complex64;
use std::borrow::Cow;

/// How a [`MisreportedBondFakeAlgebra`]'s calls misreport their bond.
#[derive(Clone, Copy, Debug)]
pub(crate) enum MisreportedBond {
    /// A bond of 0.
    Zero,
    /// One more than the call kept, its sites padded with zeros, so that
    /// the product is unchanged.
    OnePastWhatItKept,
    /// One less than the call kept, the last bond index of its sites
    /// dropped.
    OneShortOfWhatItKept,
}

/// The calls a [`MisreportedBondFakeAlgebra`] misreports.
#[derive(Clone, Copy, Debug)]
pub(crate) enum MisreportingCall {
    GateSplit,
    QrMove,
}

/// A fake: [`CpuAlgebra`], except that every call of the kind it holds
/// misreports its bond as the [`MisreportedBond`] it holds says.
#[derive(Clone)]
pub(crate) struct MisreportedBondFakeAlgebra(
    pub(crate) MisreportingCall,
    pub(crate) MisreportedBond,
);

impl SiteAlgebra for MisreportedBondFakeAlgebra {
    type Tensor = Vec<Complex64>;
    type Error = CpuAlgebraError;

    fn upload(&self, values: &[Complex64]) -> Result<Self::Tensor, Self::Error> {
        CpuAlgebra.upload(values)
    }

    fn read<'t>(
        &self,
        tensor: &'t Self::Tensor,
        len: usize,
    ) -> Result<Cow<'t, [Complex64]>, Self::Error> {
        CpuAlgebra.read(tensor, len)
    }

    fn duplicate(&self, tensor: &Self::Tensor, len: usize) -> Result<Self::Tensor, Self::Error> {
        CpuAlgebra.duplicate(tensor, len)
    }

    fn gate_split(
        &self,
        call: &GateSplitCall<'_, Self::Tensor>,
    ) -> Result<GateSplitOutcome<Self::Tensor>, Self::Error> {
        let mut outcome = CpuAlgebra.gate_split(call)?;
        if let MisreportingCall::GateSplit = self.0 {
            outcome.bond = misreport(
                self.1,
                2 * call.left_extent,
                outcome.bond,
                [&mut outcome.left, &mut outcome.right],
            );
        }
        Ok(outcome)
    }

    fn qr_move(
        &self,
        call: &QrMoveCall<'_, Self::Tensor>,
    ) -> Result<QrMoveOutcome<Self::Tensor>, Self::Error> {
        let mut outcome = CpuAlgebra.qr_move(call)?;
        if let MisreportingCall::QrMove = self.0 {
            outcome.bond = misreport(
                self.1,
                2 * call.left_extent,
                outcome.bond,
                [&mut outcome.left, &mut outcome.right],
            );
        }
        Ok(outcome)
    }
}

/// The bond `misreported` gives for a pair that kept `kept`, its sites
/// `[left, right]` changed to match: the left site's columns of `rows`
/// elements, the right site's rows.
fn misreport(
    misreported: MisreportedBond,
    rows: usize,
    kept: usize,
    [left, right]: [&mut Vec<Complex64>; 2],
) -> usize {
    match misreported {
        MisreportedBond::Zero => 0,
        MisreportedBond::OnePastWhatItKept => {
            left.resize(rows * (kept + 1), Complex64::ZERO);
            *right = (right.chunks_exact(kept))
                .flat_map(|column| column.iter().copied().chain([Complex64::ZERO]))
                .collect();
            kept + 1
        }
        MisreportedBond::OneShortOfWhatItKept => {
            left.truncate(rows * (kept - 1));
            *right = (right.chunks_exact(kept))
                .flat_map(|column| column[..kept - 1].to_vec())
                .collect();
            kept - 1
        }
    }
}
