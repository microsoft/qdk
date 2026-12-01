//! The fakes the tests of several modules share: instruction sets, and the
//! drivers, adapters and executors built on them.
//!
//! Each module's tests compose them into the scenarios their rules need, as a
//! user composes a driver, adapters and an executor. A fake that only the
//! compositions' tests use lives in `composition/fakes.rs` instead. The
//! fakes stand for the parts the protocol serves:
//! - instruction sets: gates on numbered qubits ([`FakeGateSet`]), the
//!   smallest set, one coin ([`FakeCoinSet`]), and a set whose instructions
//!   mark a shot, as a device's flags do ([`FakeMarkSet`]);
//! - executors: a simulator whose shots replay from their seeds, devices
//!   (one a run holds exclusively, one holding its replies), and a user's
//!   executor that delegates, or writes down how a run ends it;
//! - drivers: one running a test's script, and one whose shots branch on
//!   their readouts;
//! - adapters: one that forwards, as a profiler does, one that translates
//!   (a repetition code), and one that writes down how a run ends it.
//!
//! Also here: the features a test requires ([`REPLAY`] and the others), the
//! [`BELL`] program, and the functions that build ids ([`shots`]), read a
//! value back ([`read_back`]), and collect records ([`records`]).

mod coin_flipper_executor;
mod delegating_executor;
mod exclusive_device_executor;
mod forwarding_adapter;
mod gate_set;
mod holding_device_executor;
mod interpreter_driver;
mod mark_set;
mod repetition3_adapter;
mod script_driver;
mod shot_state;
mod simulator_executor;
mod telling_adapter;
mod telling_executor;

use serde::Serialize;
use serde::de::DeserializeOwned;

pub use coin_flipper_executor::{FakeCoinFlipperExecutor, FakeCoinSet, FakeFlip};
pub use delegating_executor::FakeDelegatingExecutor;
pub use exclusive_device_executor::FakeExclusiveDeviceExecutor;
pub use forwarding_adapter::FakeForwardingAdapter;
pub use gate_set::{FakeGate, FakeGateSet};
pub use holding_device_executor::FakeHoldingDeviceExecutor;
pub use interpreter_driver::FakeInterpreterDriver;
pub use mark_set::{FakeMark, FakeMarkSet, FakeMarkStatus};
pub use repetition3_adapter::FakeRepetition3Adapter;
pub use script_driver::{FakeScriptBelow, FakeScriptDriver, run_once, run_script};
pub use shot_state::{FakeShotRng, FakeShotState};
pub use simulator_executor::FakeSimulatorExecutor;
pub use telling_adapter::FakeTellingAdapter;
pub use telling_executor::{FakeTellingExecutor, FakeTold};

use crate::{Batch, Features, ProtocolError, ShotId};

/// What a part that reruns shots requires.
pub const REPLAY: Features = Features {
    replay: true,
    mid_shot_readouts: false,
};

/// What a caller that chooses a shot's next instructions from its
/// readouts requires.
pub const MID_SHOT_READOUTS: Features = Features {
    replay: false,
    mid_shot_readouts: true,
};

/// What a part that reruns shots and chooses their next instructions from
/// their readouts requires, as a debugger does.
pub const REPLAY_AND_MID_SHOT_READOUTS: Features = Features {
    replay: true,
    mid_shot_readouts: true,
};

/// A Bell pair, read: its two readouts are random and equal.
pub const BELL: [FakeGate; 4] = [
    FakeGate::H(0),
    FakeGate::Cx(0, 1),
    FakeGate::Mz(0),
    FakeGate::Mz(1),
];

/// The ids 0 to `count - 1`.
pub fn shots(count: u32) -> Vec<ShotId> {
    (0..count).map(ShotId).collect()
}

/// `value` written as a serde value and read back, as a process at the
/// other end of a link would. It goes through JSON's data model, with no
/// text, so a number comes back exact.
pub fn read_back<T: Serialize + DeserializeOwned>(value: &T) -> Result<T, serde_json::Error> {
    serde_json::from_value(serde_json::to_value(value).expect("a value is written"))
}

/// Each shot's record: one row of readouts per shot, in the order of the
/// shots.
pub type FakeRecords = Vec<Vec<bool>>;

/// Each shot's readouts, running `program` for every shot in one call.
pub async fn records(
    below: &mut FakeScriptBelow<'_, FakeGateSet>,
    program: &[FakeGate],
    shots: &[ShotId],
) -> Result<FakeRecords, ProtocolError> {
    let readouts = below.readouts_of(&[Batch::new(shots, program)]).await?;
    let per_shot = readouts.len() / shots.len().max(1);
    Ok(readouts
        .chunks(per_shot.max(1))
        .map(<[bool]>::to_vec)
        .collect())
}
