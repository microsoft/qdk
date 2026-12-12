//! The protocol's rules, each a [`ProtocolRule`]. It exists so that each
//! rule has one name and id, which the errors, the checks and
//! `docs/rules.md` share: that page states each rule under its id and
//! name, and its index lists them all. The checks themselves live above
//! the core: the composition-time checks in the composition crate, the
//! run-time checks in the checks crate. The cases that need it:
//!
//! - a user whose composition fails at `on` reads "the set at a join
//!   (FIT-1)" in the error, and finds that rule in `docs/rules.md`;
//! - a facility or a composition that refuses a call names the rule as the
//!   checks do.

use std::fmt::{self, Display};

/// What a refusal over an executor's limit on shots per call advises: a
/// part in the facilities, named in plain words, as this crate does not
/// depend on them. Public for composers: the checks crate's refusal uses it.
pub const CALL_SPLITTING_ADVICE: &str = "to send more shots in one call, \
    compose the facilities' call-splitting adapter above the executor";

/// A rule of the protocol, stated in `docs/rules.md` under the heading
/// "id. name". Each error a composition raises for a break of a rule it
/// checks names that rule, as "(rule: the set at a join (FIT-1))", so a
/// reader can look it up; errors a part makes about its own faults (a
/// device failure) keep the part's message. The conformance kit names the
/// rules each of its checks tests.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum ProtocolRule {
    /// FIT-1.
    SetAtAJoin,
    /// FIT-2.
    AdapterSets,
    /// FIT-3.
    SentSetGrowsWithReceivedSet,
    /// FIT-4.
    RequiredFeatures,
    /// FIT-5.
    DeclarationsStayTheSame,
    /// CALL-1.
    CallWithinLimit,
    /// CALL-2.
    CheckedInstructions,
    /// CALL-3.
    ReplyOrder,
    /// CALL-4.
    ReadoutCount,
    /// CALL-5.
    OneStatusPerShot,
    /// CALL-6.
    OneOutputPerShot,
    /// CALL-7.
    CallsInFlight,
    /// CALL-8.
    Wakes,
    /// ORDER-1.
    OrderLaw,
    /// ORDER-2.
    GroupingAndInterleaving,
    /// ORDER-3.
    Replay,
    /// FAIL-1.
    RefusalSafeToRetry,
    /// FAIL-2.
    ErrorOnceShotStateMayHaveChanged,
    /// FAIL-3.
    FailedPartFailsEveryLaterCall,
    /// FAIL-4.
    FailureBelowPassesUp,
    /// ADAPT-1.
    WhatAnAdapterSendsBelow,
    /// ADAPT-2.
    AdapterCallsBelow,
    /// SHOT-1.
    EndsOfShotsAndFinish,
    /// SHOT-2.
    ShotStateIsItsOwn,
    /// SHOT-3.
    RunShotsAndSeed,
}

impl ProtocolRule {
    /// Every rule, in the order `docs/rules.md` states them.
    pub const ALL: [Self; 25] = [
        Self::SetAtAJoin,
        Self::AdapterSets,
        Self::SentSetGrowsWithReceivedSet,
        Self::RequiredFeatures,
        Self::DeclarationsStayTheSame,
        Self::CallWithinLimit,
        Self::CheckedInstructions,
        Self::ReplyOrder,
        Self::ReadoutCount,
        Self::OneStatusPerShot,
        Self::OneOutputPerShot,
        Self::CallsInFlight,
        Self::Wakes,
        Self::OrderLaw,
        Self::GroupingAndInterleaving,
        Self::Replay,
        Self::RefusalSafeToRetry,
        Self::ErrorOnceShotStateMayHaveChanged,
        Self::FailedPartFailsEveryLaterCall,
        Self::FailureBelowPassesUp,
        Self::WhatAnAdapterSendsBelow,
        Self::AdapterCallsBelow,
        Self::EndsOfShotsAndFinish,
        Self::ShotStateIsItsOwn,
        Self::RunShotsAndSeed,
    ];

    /// Its id, such as `FIT-2`: its group, and its number in the group.
    #[must_use]
    pub fn id(self) -> &'static str {
        match self {
            Self::SetAtAJoin => "FIT-1",
            Self::AdapterSets => "FIT-2",
            Self::SentSetGrowsWithReceivedSet => "FIT-3",
            Self::RequiredFeatures => "FIT-4",
            Self::DeclarationsStayTheSame => "FIT-5",
            Self::CallWithinLimit => "CALL-1",
            Self::CheckedInstructions => "CALL-2",
            Self::ReplyOrder => "CALL-3",
            Self::ReadoutCount => "CALL-4",
            Self::OneStatusPerShot => "CALL-5",
            Self::OneOutputPerShot => "CALL-6",
            Self::CallsInFlight => "CALL-7",
            Self::Wakes => "CALL-8",
            Self::OrderLaw => "ORDER-1",
            Self::GroupingAndInterleaving => "ORDER-2",
            Self::Replay => "ORDER-3",
            Self::RefusalSafeToRetry => "FAIL-1",
            Self::ErrorOnceShotStateMayHaveChanged => "FAIL-2",
            Self::FailedPartFailsEveryLaterCall => "FAIL-3",
            Self::FailureBelowPassesUp => "FAIL-4",
            Self::WhatAnAdapterSendsBelow => "ADAPT-1",
            Self::AdapterCallsBelow => "ADAPT-2",
            Self::EndsOfShotsAndFinish => "SHOT-1",
            Self::ShotStateIsItsOwn => "SHOT-2",
            Self::RunShotsAndSeed => "SHOT-3",
        }
    }

    /// Its name, as its heading in `docs/rules.md` gives it.
    #[must_use]
    pub fn name(self) -> &'static str {
        match self {
            Self::SetAtAJoin => "The set at a join",
            Self::AdapterSets => "An adapter accepts only what it can send below",
            Self::SentSetGrowsWithReceivedSet => {
                "What an adapter sends grows with what it receives"
            }
            Self::RequiredFeatures => "Required features",
            Self::DeclarationsStayTheSame => "Declarations stay the same while composed",
            Self::CallWithinLimit => "A call's shots within the limit",
            Self::CheckedInstructions => "A checked batch's instructions",
            Self::ReplyOrder => "A reply's order",
            Self::ReadoutCount => "The readout count",
            Self::OneStatusPerShot => "One status per shot",
            Self::OneOutputPerShot => "One output per shot",
            Self::CallsInFlight => "Calls in flight",
            Self::Wakes => "Wakes",
            Self::OrderLaw => "The order law",
            Self::GroupingAndInterleaving => "Grouping and interleaving",
            Self::Replay => "Replay",
            Self::RefusalSafeToRetry => "A refusal is safe to retry",
            Self::ErrorOnceShotStateMayHaveChanged => {
                "An error once a shot's state may have changed below"
            }
            Self::FailedPartFailsEveryLaterCall => "A failed part fails every later call into it",
            Self::FailureBelowPassesUp => "A failure below passes up",
            Self::WhatAnAdapterSendsBelow => "What an adapter sends below: fixed, and free",
            Self::AdapterCallsBelow => "An adapter's calls below",
            Self::EndsOfShotsAndFinish => "Ends of shots, `finish`, and a run cut short",
            Self::ShotStateIsItsOwn => "Each shot's state is its own",
            Self::RunShotsAndSeed => "A run's shots and its seed",
        }
    }

    /// For composers and checks: the message of a break of this rule:
    /// `detail`, then the rule's name, as in "the driver gave 1 outputs for
    /// 2 shots (rule: one output per shot (CALL-6))".
    #[must_use]
    pub fn message(self, detail: impl Display) -> String {
        format!("{detail} {}", self.tag())
    }

    /// The tag naming this rule in a message.
    #[must_use]
    pub fn tag(self) -> String {
        format!("(rule: {self})")
    }

    /// Whether `message` names this rule.
    #[must_use]
    pub fn is_named_in(self, message: &str) -> bool {
        message.contains(&self.tag())
    }
}

/// The rule as a message names it, mid-sentence: its name, starting in
/// lower case, then its id, as "the set at a join (FIT-1)".
impl Display for ProtocolRule {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let mut letters = self.name().chars();
        if let Some(first) = letters.next() {
            write!(f, "{}", first.to_ascii_lowercase())?;
        }
        write!(f, "{} ({})", letters.as_str(), self.id())
    }
}

#[cfg(test)]
mod tests;
