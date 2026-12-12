//! The fakes the core's data tests share: instruction sets, and the
//! functions that build ids and read a value back. The fakes of the roles
//! (drivers, adapters, executors) live in the composition crate, whose
//! tests compose them.

mod coin_set;
mod gate_set;
mod mark_set;

use serde::Serialize;
use serde::de::DeserializeOwned;

pub use coin_set::{FakeCoinSet, FakeFlip};
pub use gate_set::{FakeGate, FakeGateKind, FakeGateSet};
pub use mark_set::{FakeFlags, FakeMark, FakeMarkSet};

use crate::Features;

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

/// `value` written as a serde value and read back, as a process at the
/// other end of a link would. It goes through JSON's data model, with no
/// text, so a number comes back exact.
pub fn read_back<T: Serialize + DeserializeOwned>(value: &T) -> Result<T, serde_json::Error> {
    serde_json::from_value(serde_json::to_value(value).expect("a value is written"))
}
