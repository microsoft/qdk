//! A call: one [`Executor::execute`](crate::Executor::execute), which sends
//! batches of shots, with the run's seed, and fills the replies.
//!
//! A driver or an adapter speaks to the executor below it in calls. Each
//! type's doc gives the cases that need it. The files, by what they do:
//!
//! ```text
//! call/
//! ├── batch.rs            a batch: the same instructions on some of the
//! │   │                   run's shots, so one call carries many shots
//! │   └── shot_id.rs      a shot's id, by which parts track a shot across
//! │                       its run's calls
//! ├── seed.rs             the run's seed, from which each part draws each
//! │   │                   shot's randomness, whatever call it lands in
//! │   └── draws.rs        a stream of draws from one seed, for a part
//! │                       that needs many values
//! └── replies.rs          where the executor appends the call's readouts
//!                         and statuses, storage reused across calls
//! ```

mod batch;
mod replies;
mod seed;

pub use batch::{Batch, ShotId, readouts_by_shot};
pub use replies::{Replies, Reply};
pub use seed::{Draws, Seed};

pub(crate) use batch::shots_in;
