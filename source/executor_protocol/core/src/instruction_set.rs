//! The instruction set a join speaks.
//!
//! Each part states the set it accepts or sends, so the composition checks
//! can refuse parts that do not fit, and the composition can check a call's
//! instructions, whatever they are (gates, a device's native operations).

mod shot_status;

pub use shot_status::ShotStatus;

use serde::Serialize;
use serde::de::DeserializeOwned;

use crate::default_name;

/// The vocabulary and reply rules a sender and receiver agree to at their
/// join.
///
/// A set is defined by what it accepts ([`check`](Self::check)), not as a
/// list of its instructions, which may take unbounded parameters such as
/// angles.
///
/// A set, its instructions and its readouts own their data (`'static`): a
/// composition chosen at run time is boxed (`Box<dyn Executor<Set = S>>`),
/// and a run's parts may move to another thread. Each is also `Clone`:
/// - a set, because an adapter that passes on the set it receives returns
///   it by value ([`Adapter::sent_set`](crate::Adapter::sent_set));
/// - an instruction, because a part that keeps a call beyond its borrow
///   (to send it later, or to record it) or rewrites only some of its
///   instructions copies the others;
/// - a readout, because a part that rejoins a call it sent below in parts
///   (a call-splitting adapter) copies them.
///
/// Each is also a serde value, so that a part can carry a set, its calls
/// and their replies to another process. Two laws make that crossing exact,
/// in every serde format:
/// - **a value reads back as itself:** an instruction, a readout or a
///   status read back equals the one written, so the receiver runs, and
///   the caller reads, what the sender wrote;
/// - **a set reads back as the same set:** a set read back fits the one
///   written, and that one fits it ([`fits`](Self::fits)), so both accept
///   the same senders and fit the same receivers. The far side judges a
///   join's fit on the set it read back.
pub trait InstructionSet: Clone + Serialize + DeserializeOwned + 'static {
    /// One instruction a sender sends.
    type Instruction: Clone + Serialize + DeserializeOwned + 'static;
    /// One value an instruction gives back, such as a measured bit.
    type Readout: Clone + Serialize + DeserializeOwned + 'static;
    /// The set's aggregate information about a shot; `()` when the set
    /// reports none.
    type Status: ShotStatus;

    /// The number of readouts one valid instruction appends to a shot's
    /// reply.
    ///
    /// A call's readout count, summed over its instructions and shots, must
    /// fit in `usize`, as the reply that holds them must. So must its shot
    /// count over all its batches, which a 32-bit caller can exceed with
    /// batches sharing one list of shots. The composition counts readouts
    /// for a call holding a checked batch, and shots at every call to an
    /// executor with a limit. Past `usize`, a count overflows: a debug
    /// build panics, and a release build wraps it, so each check that uses
    /// it (the readout and status counts, the shot limit, a pending call's
    /// shape) compares the wrapped count.
    fn readouts(&self, instruction: &Self::Instruction) -> usize;

    /// Validates the instruction: `readouts(instruction)` when valid, or why
    /// it is invalid. The protocol asks it of each instruction of a checked
    /// batch before the part accepting this set sees the call, perhaps more
    /// than once per call. An invalid instruction refuses the call with
    /// [`Retry::Never`](crate::Retry::Never). The default suits sets whose
    /// instruction type admits only valid instructions; override it when an
    /// instruction holds a value the set bounds (a qubit index past the
    /// set's qubits).
    fn check(&self, instruction: &Self::Instruction) -> Result<usize, String> {
        Ok(self.readouts(instruction))
    }

    /// Identifies the set in diagnostics. The default is the set's type
    /// name; a set built at run time names itself (one read from a device's
    /// description).
    fn name(&self) -> &str {
        default_name::of::<Self>()
    }

    /// Whether everything `self` may send, `receiver` accepts, or why not.
    /// Composing asks it at every join, sender first. A fit is an inclusion:
    /// a set fits itself, and a set that fits one that fits a third fits the
    /// third. The default compares names, so two sets of one type with
    /// different contents need their own `fits` (a set listing statuses:
    /// the sender's, those it reads, must be within the receiver's, those it
    /// reports).
    ///
    /// A set that numbers its instructions (opcodes) defines `fits` from
    /// the one function that maps a sender's numbering onto a receiver's:
    /// it fits when the map exists and moves no instruction. A part that
    /// re-encodes between two numberings takes the same map, so the join's
    /// verdict and the part's rewriting cannot disagree. An instruction
    /// crosses a process boundary as its opcode, which the receiver's set
    /// gives its meaning: hence the join checks the numberings.
    fn fits(&self, receiver: &Self) -> Result<(), String> {
        if self.name() == receiver.name() {
            Ok(())
        } else {
            Err(format!("{} is another set", receiver.name()))
        }
    }
}

/// An instruction of the set `S`: Rust rejects `GateSet::Instruction` for a
/// concrete set.
pub type Instruction<S> = <S as InstructionSet>::Instruction;
/// A readout of the set `S`: Rust rejects `GateSet::Readout` for a concrete
/// set.
pub type Readout<S> = <S as InstructionSet>::Readout;

#[cfg(test)]
mod tests;
