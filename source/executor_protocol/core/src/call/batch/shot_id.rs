//! A shot's id, the same in every call of its run. Parts tell shots apart
//! by it, wherever a shot lands in a call:
//! - a part keeps a shot's state across calls: a decoder keeps each shot's
//!   syndromes from round to round;
//! - a part draws a shot's randomness from it (for instance with
//!   [`Seed::shot`](crate::Seed::shot)), so a noise model gives a shot the
//!   same faults in any call;
//! - a part frees what it holds for a shot when the shot ends: a part that
//!   saves a shot's measurements forgets them.

use serde::{Deserialize, Serialize};

/// A shot's id, the same in every call of its run. Two runs may use the same
/// ids: an executor that shares a device among runs keeps them apart
/// ([`Executor::finish`](crate::Executor::finish)).
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub struct ShotId(pub u32);
