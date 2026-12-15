// Copyright (c) Microsoft Corporation.
// Licensed under the MIT License.

//! What a resumer answers a [`QirMachine`] with ([`QirOutcome`]): for
//! each call of a batch that writes a result, the value it gives that
//! result ([`QirReadout`]).
//!
//! The machine runs no quantum call, so it learns each result from them.

#[cfg(doc)]
use super::{QirCall, QirMachine};

/// The outcome of a call that writes a result ([`QirCall::result`]): the
/// value the call gives the result.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct QirOutcome {
    /// The result the call writes.
    pub result: u32,
    /// The value it gives the result.
    pub value: QirReadout,
}

/// The value a call gives the result it writes.
///
/// Non-exhaustive so that a new kind of readout can be added without
/// breaking resumers: for instance a device's failed readout that is not a
/// loss, which no target reports today.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum QirReadout {
    /// The readout `Zero`; for a loss check, the qubit is not lost.
    Zero,
    /// The readout `One`; for a loss check, the qubit is lost.
    One,
    /// A lost qubit's readout: the result holds `Loss`, which QIR reads as
    /// `Zero` and a loss check (`READ_LOSS`) as lost.
    Loss,
}
