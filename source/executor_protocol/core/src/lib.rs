//! The executor protocol's core. A quantum program runs through parts
//! written independently and composed: a [`Driver`] that runs the
//! program, zero or more [`Adapter`]s, and an [`Executor`] that runs the
//! instructions, such as a simulator or a device.
//!
//! Program runtimes, debuggers, noise models, simulators and devices all
//! run a program's shots. Without a protocol, each pairs with the others
//! through code written and tested for that pair. Here each part is
//! written and tested once, against the protocol, and is reused as it is
//! in any composition whose joins fit. The compositions are written and
//! tested once, here. [`DriverExt::on`] checks every join before any
//! call: the instruction sets, and the features each part requires. A
//! mismatch names the part at fault. The [`Runner`] it gives runs
//! [`ShotSet`]s, refuses a call over the executor's limit on shots before
//! the executor sees it, and checks the calls marked for it. So a new
//! composition of tested parts needs no code of its own, and a mismatch is
//! found when composing, not as wrong results.
//!
//! Adapters make the parts reusable across compositions. An adapter sits
//! between the part above and the executor below. It translates the calls
//! it takes into the set the executor accepts, or passes them through and
//! observes them. So:
//! - parts whose sets differ compose: a logical program runs on a
//!   device's physical gates through an adapter that lowers each gate;
//! - a behaviour is added without changing any part: a noise model, a
//!   profiler, a tracer, a debugger or a real-time decoder sits between
//!   the same driver and executor, and serves any other pair as well.
//!
//! What a composition supports:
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
//!   never blocks a thread ([`Executor::execute`]), so a host prepares the
//!   next call while a device works. Parts composed as types call each
//!   other directly. The per-call checks run only on calls marked for
//!   them.
//! - **Reproducibility:** a part that draws a shot's randomness from the
//!   run's [`Seed`] and the shot's id gives the shot the same draws
//!   however the shots are split into calls.
//!
//! `README.md` shows the roles and how to write a part; `docs/checks.md`
//! gives each check and when it runs.

mod adapter;
mod call;
mod composition;
mod default_name;
mod driver;
mod executor;
#[cfg(test)]
mod fakes;
mod features;
mod instruction_set;
mod protocol_contract;
mod protocol_error;
mod runner;
mod shot_set;

pub use adapter::Adapter;
pub use call::{Batch, Draws, Replies, Reply, Seed, ShotId, readouts_by_shot};
pub use composition::{AdapterExt, DriverExt};
pub use driver::Driver;
pub use executor::{CallLimits, Capabilities, Executor};
pub use features::Features;
pub use instruction_set::{Instruction, InstructionSet, Readout, ShotStatus};
pub use protocol_error::{ErrorKind, ProtocolError, ProtocolErrorFields, Retry, UnmetRequirement};
pub use runner::{Runner, block_on};
pub use shot_set::ShotSet;

/// The traits that give parts their composition methods (`through`, `on`),
/// for one glob import: `use executor_protocol_core::prelude::*`.
pub mod prelude {
    pub use crate::{AdapterExt, DriverExt};
}
