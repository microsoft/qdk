//! The runner: a driver composed on an executor, ready to run shots. The
//! trait is here; the composition crate implements it.
//!
//! It exists so that a caller runs shots, as many runs as it likes, without
//! knowing the parts or composing again: every join was checked when
//! composed, and a run checks only what its caller chooses then, the seed.
//! A runner is not a part: nothing composes on it, so no driver ends up
//! below another. Without it, a caller would hold the parts and run the
//! protocol's steps itself: end the shots, finish each part.
//!
//! The cases that need it:
//! - a caller samples a program: one run of all its shots;
//! - a caller runs many shot sets on one composition, without composing
//!   again, and joins their outputs (one seed for all, to add shots until
//!   an estimate converges).
//!
//! The rest of the file: [`block_on()`], which waits for a run on a thread
//! with no async runtime.

mod block_on;

pub use block_on::block_on;

use crate::{ProtocolError, ShotSet};

/// Runs shots through a driver composed on an [executor](crate::Executor).
/// The composition crate's `on` gives one, once every join is
/// checked; it then runs any number of shot sets without composing again.
/// A run starts as on a fresh runner, even after a run that failed or was
/// dropped.
///
/// With a fixed seed, runs are reproducible: a shot's output depends on the
/// seed and the shot's id alone. So a caller can rerun one shot, split a
/// shot set across runs, or add shots until an estimate converges, and get
/// what one run of all the shots would give. This rests on two promises:
/// - the executor replays, which the runner checks before any call;
/// - the driver derives each shot's output from that shot's readouts alone
///   ([`Driver::drive`](crate::Driver::drive)), which no composition can check.
pub trait Runner {
    /// One shot's output.
    type Output;

    /// Runs `shots` and gives one output per shot, in their order. Every
    /// part is finished when the run ends.
    ///
    /// `seed` is a number, which fixes the run's randomness, or `None`,
    /// which draws a new seed, so that two unseeded runs differ:
    /// `run(&shots, 7)` or `run(&shots, None)`. A fixed seed needs an
    /// executor that replays.
    ///
    /// The run is a future, so that waiting holds no thread:
    /// - an executor on a device replies once the device is done; the
    ///   caller's thread sleeps meanwhile ([`block_on()`]) or does other work;
    /// - one thread awaits many runs, each waiting on its own device;
    /// - a caller that owns its loop, such as a C program stepping a shot,
    ///   keeps a run open between its calls.
    ///
    /// Dropping the future cancels the run. Once polled, its live shots are
    /// ended and its parts finished; before, no part was called.
    ///
    /// # Errors
    ///
    /// - A mismatch, before any call, when the seed is fixed and the
    ///   executor does not replay. Its unmet requirement names the run as
    ///   the requirer and the executor as the provider.
    /// - The driver's error, naming the driver unless it names a part
    ///   already. A refusal at the run's first call, such as a busy
    ///   device's, means no shot ran; its [`Retry`](crate::Retry) says
    ///   whether a later run may succeed. A later error speaks for the call
    ///   that returned it alone: the run's earlier calls may have run their
    ///   shots.
    /// - A failure when the driver gives other than one output per shot,
    ///   naming the driver.
    fn run(
        &mut self,
        shots: &ShotSet,
        seed: impl Into<Option<u64>>,
    ) -> impl Future<Output = Result<Vec<Self::Output>, ProtocolError>>;
}
