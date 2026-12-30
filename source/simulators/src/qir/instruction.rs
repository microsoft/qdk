// Copyright (c) Microsoft Corporation.
// Licensed under the MIT License.

//! The quantum instructions of QIR that a [`QirMachine`] runs
//! ([`QirInstruction`]).
//!
//! They exist so that a resumer can tell the calls of a batch apart
//! ([`QirCall::instruction`]) by QIR's own names, without the bytecode's
//! opcodes and operation ids.

use std::fmt;

use qsc_data_structures::measurement::{JointMeasurementBasis, MeasurementBasis};

use super::QirGate;
#[cfg(doc)]
use super::{QirCall, QirMachine, QirProgram};

/// A QIR instruction of the machine: what a [`QirCall`] does, apart from
/// its qubits, results and parameters. These are the quantum instructions
/// of QIR's Adaptive Profile that a [`QirProgram`] runs, each named by its
/// QIR mnemonic ([`mnemonic`](Self::mnemonic)).
///
/// The identity (`i`, operation 0) is not one. A program using it is
/// refused when built. No producer emits it: Q#'s `I` compiles to
/// nothing, and an explicit wait is `move`. Run as nothing, it would skip
/// the GPU simulator's idle noise. If a producer emits it, it is to be
/// added as an instruction charged with idle noise, as `move` is. Nor are
/// `ccx`, which the passes decompose first, and `correlated_noise`, which
/// no resumer runs yet: a program using either is refused too.
///
/// Non-exhaustive so that such an instruction can be added without
/// breaking resumers, alongside its [`QirCall`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum QirInstruction {
    /// A unitary gate.
    Gate(QirGate),
    /// `mx`, `my` or `mz`: measures a qubit in the X, Y or Z basis into a
    /// result.
    Measure(MeasurementBasis),
    /// `mresetz`: measures a qubit in the Z basis into a result, then
    /// resets it to |0⟩. It has no X or Y form, as the bytecode has no
    /// operation for one.
    MeasureReset,
    /// `mxx`, `myy`, `mzz` or `mzy`: measures the joint observable of two
    /// qubits, the product of a Pauli on each (the first letter on the
    /// first qubit), into a result, without measuring either qubit alone.
    /// The QDK compiles them from Q#'s intrinsics of the same names.
    JointMeasure(JointMeasurementBasis),
    /// `reset`: resets a qubit to |0⟩.
    Reset,
    /// `move`: moves a qubit, which a noisy simulator may charge with idle
    /// noise or loss; it changes no state otherwise.
    Move,
    /// `peek_loss`: writes into a result whether a qubit is lost.
    PeekLoss,
    /// `readout_noise`: flips the readout a result holds, with a
    /// probability for each value.
    ReadoutNoise,
}

impl QirInstruction {
    /// Its QIR mnemonic: the name of its QIR function less the prefix
    /// (`__quantum__qis__`, or `__quantum__rt__` for `readout_noise`) and
    /// any `__body`, as `mz`, `cx` or `peek_loss`.
    #[must_use]
    pub fn mnemonic(self) -> &'static str {
        match self {
            Self::Gate(gate) => gate.mnemonic(),
            Self::Measure(MeasurementBasis::X) => "mx",
            Self::Measure(MeasurementBasis::Y) => "my",
            Self::Measure(MeasurementBasis::Z) => "mz",
            Self::MeasureReset => "mresetz",
            Self::JointMeasure(JointMeasurementBasis::XX) => "mxx",
            Self::JointMeasure(JointMeasurementBasis::YY) => "myy",
            Self::JointMeasure(JointMeasurementBasis::ZZ) => "mzz",
            Self::JointMeasure(JointMeasurementBasis::ZY) => "mzy",
            Self::Reset => "reset",
            Self::Move => "move",
            Self::PeekLoss => "peek_loss",
            Self::ReadoutNoise => "readout_noise",
        }
    }
}

impl fmt::Display for QirInstruction {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.mnemonic())
    }
}
