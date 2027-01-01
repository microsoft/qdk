// Copyright (c) Microsoft Corporation.
// Licensed under the MIT License.

//! The quantum calls a [`QirMachine`] yields in its batches ([`QirCall`]).
//!
//! They are where the machine and a resumer meet: a resumer reads a
//! batch's calls, runs them on its quantum state, and answers each call
//! that writes a result ([`QirOutcome`]). They are the machine's own
//! types, not the bytecode's, so that a resumer depends on QIR's
//! instructions only ([`QirInstruction`]), not on how the bytecode encodes
//! them. They name the qubits and results of the program by their
//! indices, as its bytecode does.

use std::fmt;

use qsc_data_structures::measurement::{JointMeasurementBasis, MeasurementBasis};

use super::{QirGate, QirInstruction};
#[cfg(doc)]
use super::{QirMachine, QirOutcome, QirProgram};

/// A call of a [`QirInstruction`], as a [`QirMachine`] yields it in a
/// batch. Its qubits and result are indices below the program's
/// [`qubits`](QirProgram::qubits) and results.
/// A call that writes a result ([`result`](Self::result)) is answered by
/// one [`QirOutcome`].
///
/// It displays as its mnemonic and operands, as `cx(qubit 0, qubit 1)` or
/// `mz(qubit 0, result 0)`, so that a batch reads well when debugging.
///
/// Non-exhaustive so that a new kind of call can be added without breaking
/// resumers: for instance correlated noise on any number of qubits, which
/// the machine does not run today.
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub enum QirCall {
    /// A unitary gate on its qubits, in the order of its matrix's operands
    /// ([`QirGate::matrix_at`]): the second is `None` for a one-qubit gate.
    /// In a call the machine makes, a two-qubit gate's qubits differ. The
    /// angle is `Some` for a rotation and `None` for any other gate, as
    /// [`QirGate::matrix_at`] takes it.
    Gate {
        gate: QirGate,
        qubits: (u32, Option<u32>),
        angle: Option<f64>,
    },
    /// `mx`, `my` or `mz`, as `basis` says, of `qubit` into `result`.
    Measure {
        basis: MeasurementBasis,
        qubit: u32,
        result: u32,
    },
    /// `mresetz` of `qubit` into `result`.
    MeasureReset { qubit: u32, result: u32 },
    /// `mxx`, `myy`, `mzz` or `mzy`, as `basis` says, of `qubits` into
    /// `result`: `basis`'s first letter acts on the first qubit. In a call
    /// the machine makes, the two qubits differ.
    JointMeasure {
        basis: JointMeasurementBasis,
        qubits: (u32, u32),
        result: u32,
    },
    /// `reset` of `qubit`.
    Reset { qubit: u32 },
    /// `move` of `qubit`.
    Move { qubit: u32 },
    /// `peek_loss` of `qubit` into `result`: `One` when it is lost.
    PeekLoss { qubit: u32, result: u32 },
    /// `readout_noise` on `result`: reads `Zero` as `One` with probability
    /// `zero_as_one`, and `One` as `Zero` with probability `one_as_zero`.
    ReadoutNoise {
        zero_as_one: f64,
        one_as_zero: f64,
        result: u32,
    },
}

impl QirCall {
    /// The instruction it calls.
    #[must_use]
    pub fn instruction(&self) -> QirInstruction {
        match self {
            Self::Gate { gate, .. } => QirInstruction::Gate(*gate),
            Self::Measure { basis, .. } => QirInstruction::Measure(*basis),
            Self::MeasureReset { .. } => QirInstruction::MeasureReset,
            Self::JointMeasure { basis, .. } => QirInstruction::JointMeasure(*basis),
            Self::Reset { .. } => QirInstruction::Reset,
            Self::Move { .. } => QirInstruction::Move,
            Self::PeekLoss { .. } => QirInstruction::PeekLoss,
            Self::ReadoutNoise { .. } => QirInstruction::ReadoutNoise,
        }
    }

    /// The result it writes, whose outcome the next resume takes; `None`
    /// for a call that writes none.
    #[must_use]
    pub fn result(&self) -> Option<u32> {
        match self {
            Self::Measure { result, .. }
            | Self::MeasureReset { result, .. }
            | Self::JointMeasure { result, .. }
            | Self::PeekLoss { result, .. }
            | Self::ReadoutNoise { result, .. } => Some(*result),
            Self::Gate { .. } | Self::Reset { .. } | Self::Move { .. } => None,
        }
    }
}

impl fmt::Display for QirCall {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}(", self.instruction())?;
        match self {
            Self::Gate {
                qubits: (first, second),
                angle,
                ..
            } => {
                write!(f, "qubit {first}")?;
                if let Some(second) = second {
                    write!(f, ", qubit {second}")?;
                }
                if let Some(angle) = angle {
                    write!(f, ", angle {angle}")?;
                }
            }
            Self::Measure { qubit, result, .. }
            | Self::MeasureReset { qubit, result }
            | Self::PeekLoss { qubit, result } => write!(f, "qubit {qubit}, result {result}")?,
            Self::JointMeasure {
                qubits: (first, second),
                result,
                ..
            } => write!(f, "qubit {first}, qubit {second}, result {result}")?,
            Self::Reset { qubit } | Self::Move { qubit } => write!(f, "qubit {qubit}")?,
            Self::ReadoutNoise {
                zero_as_one,
                one_as_zero,
                result,
            } => write!(
                f,
                "zero_as_one {zero_as_one}, one_as_zero {one_as_zero}, \
                 result {result}"
            )?,
        }
        f.write_str(")")
    }
}
