//! The tests' gate set: five gates on numbered qubits, as a simulator or a
//! device accepts.
//!
//! Most tests send its gates, since its two dimensions, qubits and gates,
//! make every rule of an instruction set show:
//! - a gate set fits a receiver of the same name whose qubits and gates
//!   include its own, so a join can fit or not on either;
//! - a gate set can be written as a specification (`"gates 2: h x mz"`),
//!   as a device states its gates at run time, so that a test states the
//!   gates on each side of a misfit in one line.
//!
//! Also here: [`FakeGate`], one gate; [`FakeGateKind`] and [`ALL_KINDS`],
//! the gates a gate set lists.

use serde::{Deserialize, Serialize};

use crate::InstructionSet;

/// One gate on the qubits it names; `Mz` reads its qubit.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum FakeGate {
    Reset(u32),
    X(u32),
    H(u32),
    Cx(u32, u32),
    Mz(u32),
}

/// A gate without its qubits, as a gate set lists the gates it accepts.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub enum FakeGateKind {
    Reset,
    X,
    H,
    Cx,
    Mz,
}

/// Every kind of gate.
pub const ALL_KINDS: [FakeGateKind; 5] = [
    FakeGateKind::Reset,
    FakeGateKind::X,
    FakeGateKind::H,
    FakeGateKind::Cx,
    FakeGateKind::Mz,
];

impl FakeGate {
    /// What gate it is, without its qubits.
    #[must_use]
    pub fn kind(self) -> FakeGateKind {
        match self {
            FakeGate::Reset(_) => FakeGateKind::Reset,
            FakeGate::X(_) => FakeGateKind::X,
            FakeGate::H(_) => FakeGateKind::H,
            FakeGate::Cx(..) => FakeGateKind::Cx,
            FakeGate::Mz(_) => FakeGateKind::Mz,
        }
    }

    /// The highest qubit it acts on, which a gate set must hold.
    fn highest_qubit(self) -> u32 {
        match self {
            FakeGate::Reset(q) | FakeGate::X(q) | FakeGate::H(q) | FakeGate::Mz(q) => q,
            FakeGate::Cx(control, target) => control.max(target),
        }
    }

    /// The same gate on the qubits `qubit` maps its own to, as a
    /// translation that encodes each qubit in others does.
    #[must_use]
    pub fn on_qubits(self, qubit: impl Fn(u32) -> u32) -> FakeGate {
        match self {
            FakeGate::Reset(q) => FakeGate::Reset(qubit(q)),
            FakeGate::X(q) => FakeGate::X(qubit(q)),
            FakeGate::H(q) => FakeGate::H(qubit(q)),
            FakeGate::Cx(control, target) => FakeGate::Cx(qubit(control), qubit(target)),
            FakeGate::Mz(q) => FakeGate::Mz(qubit(q)),
        }
    }
}

/// A gate set, possibly read at run time from a device's specification.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct FakeGateSet {
    /// The gate set's name, which a mismatch names.
    pub name: String,
    /// How many qubits it holds, numbered from 0.
    pub qubits: u32,
    /// The gates it accepts.
    pub kinds: Vec<FakeGateKind>,
}

impl FakeGateSet {
    /// Every gate, on `qubits` qubits.
    #[must_use]
    pub fn all(qubits: u32) -> Self {
        Self {
            name: "gates".into(),
            qubits,
            kinds: ALL_KINDS.to_vec(),
        }
    }

    /// From a specification such as `"gates 5: reset x cx mz"`.
    pub fn from_spec(spec: &str) -> Result<Self, String> {
        let (head, kinds) = spec.split_once(':').ok_or("no ':'")?;
        let (name, qubits) = head.trim().split_once(' ').ok_or("no qubit count")?;
        Ok(Self {
            name: name.into(),
            qubits: qubits.trim().parse().map_err(|_| "bad qubit count")?,
            kinds: kinds
                .split_whitespace()
                .map(kind_of)
                .collect::<Result<_, _>>()?,
        })
    }
}

/// The gate a specification's word names; fails on an unknown word.
fn kind_of(word: &str) -> Result<FakeGateKind, String> {
    Ok(match word {
        "reset" => FakeGateKind::Reset,
        "x" => FakeGateKind::X,
        "h" => FakeGateKind::H,
        "cx" => FakeGateKind::Cx,
        "mz" => FakeGateKind::Mz,
        other => return Err(format!("unknown gate {other}")),
    })
}

impl InstructionSet for FakeGateSet {
    type Instruction = FakeGate;
    type Readout = bool;
    type Status = ();

    fn name(&self) -> &str {
        &self.name
    }

    fn fits(&self, receiver: &Self) -> Result<(), String> {
        if self.name != receiver.name {
            return Err(format!("{} is not {}", self.name, receiver.name));
        }
        if self.qubits > receiver.qubits {
            return Err(format!(
                "{} qubits, {} accepted",
                self.qubits, receiver.qubits
            ));
        }
        match self.kinds.iter().find(|k| !receiver.kinds.contains(k)) {
            Some(kind) => Err(format!("{kind:?} is not accepted")),
            None => Ok(()),
        }
    }

    fn readouts(&self, gate: &FakeGate) -> usize {
        usize::from(gate.kind() == FakeGateKind::Mz)
    }

    fn check(&self, gate: &FakeGate) -> Result<usize, String> {
        if !self.kinds.contains(&gate.kind()) {
            return Err(format!("{gate:?} is not in {}", self.name));
        }
        if gate.highest_qubit() >= self.qubits {
            return Err(format!("{gate:?} is beyond {} qubits", self.qubits));
        }
        Ok(self.readouts(gate))
    }
}
