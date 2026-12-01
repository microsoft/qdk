//! The protocol's contract: the rules parts and compositions keep, and the
//! checks by which the compositions enforce them, gathered so that a part's
//! author finds each rule and its check in one place.
//!
//! Each rule is a [`ProtocolContract`], which every error raised for a
//! break names. Each check is a function that decides: its inputs in, a
//! `Result` or the unmet requirements out. The guards and the runner, which
//! keep state across calls, call them.
//!
//! The rules, by when they are checked (`docs/checks.md` gives each one):
//!
//! - **At composition time**, at `on` ([`composition_time`]): the set at a
//!   join, an adapter's sets (L1), and required features.
//! - **At run time** ([`run_time`]):
//!   - per run ([`run_time::per_run`]): a fixed seed needs the executor to
//!     replay (required features);
//!   - per call ([`run_time::per_call`]): a call's shots within the limit,
//!     and a checked batch's instructions;
//!   - per reply ([`run_time::per_reply`]): one status per shot, and a
//!     checked call's readout count.
//!
//! Two rules are kept on every run, whatever a batch's mark says, as each
//! shot's output depends on them (`docs/checks.md`, "Kept on every run"):
//!
//! - one output per shot, checked by the runner and only named here;
//! - an error once a shot's state may have changed below becomes a
//!   failure as it leaves a part, by conversion, not by a check
//!   ([`ProtocolError`](crate::ProtocolError)'s
//!   `once_shot_state_may_have_changed`).
//!
//! One law
//! is left to the adapter's implementer, because it holds over every pair
//! of sets: L2 ([`Adapter::sent_set`](crate::Adapter::sent_set)), "what
//! an adapter sends grows with what it receives". The check of L1 relies
//! on it; the conformance kit checks it on the sets the implementer gives.

pub(crate) mod composition_time;
pub(crate) mod run_time;

use std::fmt::Display;

/// What a refusal over an executor's limit on shots per call advises: a
/// part in the facilities, named in plain words, as this crate does not
/// depend on them.
pub(crate) const CALL_SPLITTING_ADVICE: &str = "to send more shots in one call, compose the facilities' call-splitting adapter above the executor";

/// A contract a composition checks: one section of `docs/checks.md`. Each
/// error a composition raises for a break names it, in that section's words,
/// so a reader can look it up. Errors a part makes about its own faults (a
/// device failure) keep the part's message.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ProtocolContract {
    SetAtAJoin,
    AdapterSets,
    RequiredFeatures,
    CallWithinLimit,
    CheckedInstructions,
    ReadoutCount,
    OneCallAtATime,
    OneStatusPerShot,
    ErrorOnceShotStateMayHaveChanged,
    OneOutputPerShot,
}

impl ProtocolContract {
    /// Its name, as its section of `docs/checks.md` is titled.
    pub(crate) fn name(self) -> &'static str {
        match self {
            Self::SetAtAJoin => "the set at a join",
            Self::AdapterSets => "an adapter's sets (L1)",
            Self::RequiredFeatures => "required features",
            Self::CallWithinLimit => "a call's shots within the limit",
            Self::CheckedInstructions => "a checked batch's instructions",
            Self::ReadoutCount => "the readout count",
            Self::OneCallAtATime => "one call at a time",
            Self::OneStatusPerShot => "one status per shot",
            Self::ErrorOnceShotStateMayHaveChanged => {
                "an error once a shot's state may have changed below"
            }
            Self::OneOutputPerShot => "one output per shot",
        }
    }

    /// The message of a break of this contract: `detail`, then the
    /// contract's name, as in "the driver gave 1 outputs for 2 shots
    /// (contract: one output per shot)".
    pub(crate) fn message(self, detail: impl Display) -> String {
        format!("{detail} {}", self.tag())
    }

    /// The tag naming this contract in a message.
    pub(crate) fn tag(self) -> String {
        format!("(contract: {})", self.name())
    }

    /// Whether `message` names this contract.
    #[cfg(test)]
    pub(crate) fn is_named_in(self, message: &str) -> bool {
        message.contains(&self.tag())
    }
}
