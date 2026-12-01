//! How parts are composed and calls run down them, with the
//! protocol's checks ([`protocol_contract`](crate::protocol_contract)) at
//! each join.
//!
//! Every join needs the same guards and conversions. They are written here
//! once, not in each part, so that parts written independently run
//! together. The module is private: users compose with [`DriverExt`] and
//! [`AdapterExt`], and a driver or an adapter sees the composition below it
//! only as an [`Executor`](crate::Executor).
//!
//! Its files, by what they do:
//!
//! ```text
//! composition/
//! │   How parts are composed
//! ├── driver_ext.rs                `through` and `on` for every driver
//! ├── adapter_ext.rs               `through` and `on` for every adapter
//! ├── token.rs                     the token that keeps the roles'
//! │                                composition hooks inside this crate
//! │   What is composed
//! ├── terminal_composition.rs      a driver on an executor composition: the
//! │                                runner
//! ├── executor_composition.rs      an executor composition: adapters on one
//! │                                executor, and the walk through its parts
//! ├── driver_composition.rs        a driver through an adapter, as one driver
//! ├── adapter_composition.rs       an adapter through another, as one adapter
//! ├── adapter_executor_composition.rs
//! │                                an adapter on an executor composition
//! ├── executor_last.rs             the executor last in its composition,
//! │                                under no adapter
//! │   How calls run below a part
//! ├── run_ending_executor.rs       the executor below a driver for one
//! │                                run, which ends the run cleanly
//! │   ├── live_shots.rs            the shots to end when the run ends
//! │   │   └── shot_ranges.rs       those shots, as ranges of ids
//! │   └── run_failure.rs           the failure that ended a run
//! ├── adapter_executor_composition_mut.rs
//! │                                an adapter on an executor, borrowed
//! │                                for one call or one `drive`
//! └── shot_state_change_tracking_executor.rs
//!                                  the executor below an adapter, as the
//!                                  adapter sees it during one call
//! ```
//!
//! The roles' traits have hidden methods, the composition hooks, whose
//! signatures use [`ExecutorComposition`]. This module implements those
//! traits. So the roles and this module depend on each other. The cycle
//! stays inside the crate: each hook takes a [`Token`] that only this crate
//! can make, so no code outside it can call or override a hook. [`Token`]
//! says why the hooks exist, and why `ExecutorComposition` is public.

mod adapter_composition;
mod adapter_executor_composition;
mod adapter_executor_composition_mut;
mod adapter_ext;
mod driver_composition;
mod driver_ext;
mod executor_composition;
mod executor_last;
mod run_ending_executor;
mod shot_state_change_tracking_executor;
mod terminal_composition;
mod token;

pub(crate) use adapter_composition::AdapterComposition;
pub(crate) use adapter_executor_composition::AdapterExecutorComposition;
pub(crate) use adapter_executor_composition_mut::{
    AdapterCallState, AdapterExecutorCompositionMut, leaving,
};
pub use adapter_ext::AdapterExt;
pub(crate) use driver_composition::DriverComposition;
pub use driver_ext::DriverExt;
pub use executor_composition::{ExecutorComposition, PartVisitor};
pub(crate) use executor_last::ExecutorLast;
pub(crate) use run_ending_executor::RunEndingExecutor;
pub(crate) use shot_state_change_tracking_executor::ShotStateChangeTrackingExecutor;
pub(crate) use terminal_composition::TerminalComposition;
pub use token::Token;

pub(crate) use executor_composition::{composite_name, pair_name};

#[cfg(test)]
mod associativity_test_scenarios;
#[cfg(test)]
mod fakes;
#[cfg(test)]
mod tests;
