//! The executor protocol's core. A quantum program runs through parts
//! written independently and composed: a [`Driver`] that runs the
//! program, zero or more [`Adapter`]s, and an [`Executor`] that runs the
//! instructions, such as a simulator or a device.
//!
//! The protocol executes programs; it does not define instruction sets.
//! Each part declares the [`InstructionSet`] it sends or accepts, and the
//! set gives the instructions their meaning. A specification that defines
//! instruction sets and builds programs from them, such as Qodec, supplies
//! that meaning. The protocol carries the program's instructions to its
//! shots, grouped in batches (the same instructions on some shots) and
//! calls (one exchange with the part below), and carries their readouts
//! back.
//!
//! Program runtimes, debuggers, noise models, simulators and devices all
//! run a program's shots. Without a protocol, each pairs with the others
//! through code written and tested for that pair. Here each part is
//! written and tested once, against the protocol, and is reused as it is
//! in any composition whose joins fit. The compositions are written and
//! tested once, in the crates above this one: the composition crate checks
//! every join before any call, and gives the [`Runner`] that runs
//! [`ShotSet`]s; the checks crate checks each call at run time. This crate
//! holds the roles, the data that crosses them, the rules and the error,
//! and names no composition.
//!
//! Adapters make the parts reusable across compositions. An adapter sits
//! between the part above and the executor below. It translates the calls
//! it takes into the instruction set the executor accepts, or passes them
//! through and observes them. So:
//! - parts whose instruction sets differ compose: a logical program runs on
//!   a device's physical gates through an adapter that lowers each gate;
//! - a behaviour is added without changing any part: a noise model, a
//!   profiler, a tracer, a debugger or a real-time decoder sits between
//!   the same driver and executor, and serves any other pair as well.
//!
//! The protocol provides:
//! - **Reusability:** a part is written once and reused wherever its
//!   instructions fit; parts whose instruction sets differ compose through
//!   a translating adapter. A part's author shows once, with the
//!   conformance kit, that the part keeps the rules the protocol cannot
//!   check as it runs.
//! - **Compositionality:** a composition is itself a part, however its
//!   parts are grouped, so the parts beside a remote device are served as
//!   one executor.
//! - **Flexibility:** parts compose as types, or as parts chosen at run
//!   time (`Box<dyn Executor>`). Every value that crosses to another
//!   process is a serde value, so a composition can be split across
//!   processes. Any async runtime can drive a run, or a caller blocks on
//!   it ([`block_on`]).
//! - **Extensibility:** a new part, or a new instruction set, is written
//!   against the protocol alone and changes no other part: a new
//!   simulator runs every driver whose set it accepts. A part declares the
//!   [`Features`] it requires, such as replay or mid-shot readouts, and
//!   composing checks them against the executor's [`Capabilities`].
//! - **Performance:** a call carries many shots at once ([`Batch`]). An
//!   executor appends its reply to storage reused across calls. A call
//!   never blocks a thread ([`Executor::submit`]), so a host prepares the
//!   next call while a device works. A part may take a second call while
//!   the first waits outside the run, such as on a decoder's answer, so
//!   the device below need not idle. Parts composed as types call each
//!   other directly. The checks of a call's content run only on calls
//!   marked for them, and the other checks are those of the preset
//!   chosen for the composition (All, Safety or None; `docs/rules.md`).
//! - **Reproducibility:** a part that draws a shot's randomness from the
//!   run's [`Seed`] and the shot's id gives the shot the same draws
//!   however the shots are split into calls.
//!
//! A call is a [`submit`](Executor::submit), which passes the call once,
//! then [`collect`](Executor::collect)s until it is ready; a submit may
//! answer at once.

mod adapter;
mod call;
mod default_name;
mod driver;
mod executor;
#[cfg(any(test, feature = "fakes"))]
pub mod fakes;
mod features;
mod instruction_set;
mod protocol_error;
mod protocol_rule;
mod runner;
mod shot_set;

pub use adapter::Adapter;
pub use call::{Batch, CallId, Draws, Replies, Reply, Seed, ShotId, readouts_by_shot, shots_in};
pub use default_name::of as default_name;
pub use driver::Driver;
pub use executor::{CallLimits, Capabilities, Executor, submit_and_collect};
pub use features::Features;
pub use instruction_set::{Instruction, InstructionSet, Readout, ShotStatus};
pub use protocol_error::{ErrorKind, ProtocolError, ProtocolErrorFields, Retry, UnmetRequirement};
pub use protocol_rule::{CALL_SPLITTING_ADVICE, ProtocolRule};
pub use runner::{Runner, block_on};
pub use shot_set::ShotSet;
