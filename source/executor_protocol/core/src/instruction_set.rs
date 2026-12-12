//! The instruction set a join speaks: the instructions the part above may
//! send, what each gives back, and what the part below reports per shot.
//!
//! Each part states the instruction set it accepts or sends, so the
//! composition checks can refuse parts that do not fit, and the composition
//! can check a call's instructions, whatever they are (gates, a device's
//! native operations).
//!
//! An instruction set declares what may be sent: each declaration names an
//! instruction and its parameters (a qubit, an angle). An instruction is a
//! value naming one declaration, with arguments for its parameters (qubit
//! 0, angle 0.5). In an instruction set fixed in code, the instruction type
//! declares them, one variant per instruction with its parameters' types.
//! In one read at run time, as a device's native gates are, they are data
//! of the set's value.

mod shot_status;

pub use shot_status::ShotStatus;

use serde::Serialize;
use serde::de::DeserializeOwned;

use crate::default_name;

/// The agreement that lets two parts built apart be joined: the part above
/// sends instructions in it, and the part below sends back, in it, each
/// instruction's readouts and each shot's status. Each part states the
/// instruction set it sends or accepts, so composing can check, before any
/// call, that the part below accepts every instruction the part above may
/// send, and reports every status it reads.
///
/// An instruction set is a value of the implementing type. Its
/// instructions are the values of [`Instruction`](Self::Instruction) that
/// its [`check`](Self::check) accepts. For each,
/// [`readouts`](Self::readouts) gives how many readouts it appends to a
/// shot's reply, and [`Status`](Self::Status) is what the part below
/// reports per shot. It is defined by what it accepts, not as a list of
/// its instructions, whose arguments may be unbounded, as an angle is.
///
/// An instruction set, its instructions and its readouts own their data
/// (`'static`): a composition chosen at run time is boxed
/// (`Box<dyn Executor<Set = S>>`), and a run's parts may move to another
/// thread. Each is also `Clone`:
/// - the instruction set, because an adapter that passes on the one it
///   receives returns it by value
///   ([`Adapter::sent_set`](crate::Adapter::sent_set));
/// - an instruction, because a part that keeps a call beyond its borrow
///   (to send it later, or to record it) or rewrites only some of its
///   instructions copies the others;
/// - a readout, because a part that rejoins a call it sent below in parts
///   (a call-splitting adapter) copies them.
///
/// An instruction set is also `PartialEq`, so that by default two fit only
/// when they are equal ([`fits`](Self::fits)). The compiler checks only
/// that both sides of a join have the same implementing type, and two
/// values of one type may differ: two devices' native instruction sets,
/// read from their descriptions.
///
/// Each is also a serde value, so that a part can carry an instruction
/// set, its calls and their replies to another process. Two laws make that
/// crossing exact, in every serde format:
/// - **a value reads back as itself:** an instruction, a readout or a
///   status read back equals the one written, so the receiver runs, and
///   the caller reads, what the sender wrote;
/// - **an instruction set reads back as the same one:** the one read back
///   fits the one written, and that one fits it ([`fits`](Self::fits)), so
///   both accept the same senders and fit the same receivers. The far side
///   judges a join's fit on the instruction set it read back.
///
/// # Example
///
/// An instruction set declaring two instructions, a program using them,
/// and a call carrying the program to two shots:
///
/// ```
/// use executor_protocol_core::{Batch, InstructionSet, ShotId};
/// use serde::{Deserialize, Serialize};
///
/// // The instruction type declares two instructions, each with one
/// // parameter, the qubit it acts on. A value such as `Gate::M(0)` is an
/// // instruction: it names the declaration M, with the argument 0.
/// #[derive(Clone, Serialize, Deserialize)]
/// enum Gate {
///     H(u32),
///     M(u32),
/// }
///
/// // The instruction set: it accepts the instructions `Gate` declares, and
/// // gives one readout for each M.
/// #[derive(Clone, PartialEq, Serialize, Deserialize)]
/// struct Gates;
///
/// impl InstructionSet for Gates {
///     type Instruction = Gate;
///     type Readout = bool;
///     type Status = ();
///     fn readouts(&self, gate: &Gate) -> usize {
///         match gate {
///             Gate::H(_) => 0,
///             Gate::M(_) => 1,
///         }
///     }
/// }
///
/// // The program: two instructions, each naming a declaration with its
/// // argument, and a call: batches, each the same instructions on some
/// // shots.
/// let shots = [ShotId(0), ShotId(1)];
/// let program = [Gate::H(0), Gate::M(0)];
/// let call = [Batch::new(&shots, &program)];
/// assert_eq!(call[0].readouts(&Gates), 2); // one M on each of two shots
/// ```
pub trait InstructionSet: Clone + PartialEq + Serialize + DeserializeOwned + 'static {
    /// The type of the instructions the part above sends to the part below.
    /// Each value names one of the instruction set's declarations, with
    /// arguments for its parameters (an H on qubit 0, a rotation by an
    /// angle). Every instruction set of the implementing type draws its
    /// instructions from these values: those its [`check`](Self::check)
    /// accepts. This type may itself declare the instructions, one variant
    /// per instruction with its parameters' types, or name declarations the
    /// instruction set holds, by a mnemonic or a number. A batch runs its
    /// instructions on each of its shots, and a call carries batches below.
    type Instruction: Clone + Serialize + DeserializeOwned + 'static;
    /// One value the part below sends back for an instruction, such as a
    /// measured bit; [`readouts`](Self::readouts) gives how many each
    /// instruction appends.
    type Readout: Clone + Serialize + DeserializeOwned + 'static;
    /// What the part below sends back about each shot of a batch as a
    /// whole, such as a rejection; `()` when the instruction set reports
    /// none.
    type Status: ShotStatus;

    /// The number of readouts one valid instruction appends to a shot's
    /// reply.
    ///
    /// The instruction set gives the count, rather than the instruction, so
    /// that an instruction may be a bare name or number whose meaning, its
    /// count included, the instruction set holds. It may also bind each
    /// instruction to its declaration when it builds it, and return the
    /// count the instruction then carries.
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
    /// batch before the part accepting this instruction set sees the call,
    /// perhaps more than once per call. An invalid instruction refuses the
    /// call with [`Retry::Never`](crate::Retry::Never). The default suits
    /// instruction sets whose instruction type admits only valid
    /// instructions; override it when the instruction set bounds an
    /// argument (a qubit index past its qubits).
    fn check(&self, instruction: &Self::Instruction) -> Result<usize, String> {
        Ok(self.readouts(instruction))
    }

    /// Identifies the instruction set in diagnostics. The default is its
    /// type's name; one built at run time, such as one read from a device's
    /// description, names itself. The default fit does not depend on it:
    /// two instruction sets of one name may still differ.
    fn name(&self) -> &str {
        default_name::of::<Self>()
    }

    /// Whether everything `self` may send, `receiver` accepts, or why not.
    /// Composing asks it at every join, sender first. A fit is an inclusion:
    /// an instruction set fits itself, and one that fits a second that fits
    /// a third fits the third.
    ///
    /// By default, two instruction sets fit only when they are equal
    /// (`==`). So a join whose two sides were built apart, such as two
    /// devices' native instruction sets read at run time, is refused when
    /// their contents differ, whatever their names. An instruction set
    /// whose sender may be a strict part of its receiver defines its own
    /// `fits` (one listing statuses: the sender's, those it reads, must be
    /// within the receiver's, those it reports).
    ///
    /// An instruction set that numbers its instructions (opcodes) defines
    /// `fits` from the one function that maps a sender's numbering onto a
    /// receiver's. It fits when the map exists and moves no instruction,
    /// because an instruction crosses a process boundary as its opcode,
    /// which the receiver's instruction set gives its meaning. Two
    /// instruction sets that number the same instructions otherwise do not
    /// fit: a re-encoding adapter joins them. It takes the same map, so the
    /// join's verdict and its rewriting cannot disagree.
    fn fits(&self, receiver: &Self) -> Result<(), String> {
        if self == receiver {
            Ok(())
        } else if self.name() == receiver.name() {
            Err(format!(
                "{} differs from the sent set of the same name",
                receiver.name()
            ))
        } else {
            Err(format!("{} is another set", receiver.name()))
        }
    }
}

/// An instruction of the instruction sets of type `S`: Rust rejects
/// `GateSet::Instruction` for a concrete type.
pub type Instruction<S> = <S as InstructionSet>::Instruction;
/// A readout of the instruction sets of type `S`: Rust rejects
/// `GateSet::Readout` for a concrete type.
pub type Readout<S> = <S as InstructionSet>::Readout;

#[cfg(test)]
mod tests;
