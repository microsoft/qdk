//! The protocol's one error type: every refusal, mismatch and failure a
//! caller meets.
//!
//! It exists so that a caller handles in one way the faults of parts
//! written independently: its kind tells whether the call may have changed
//! its shots and whether to retry, and it names the part at fault. The
//! protocol converts an error as it leaves a part (any error once a shot's
//! state may have changed below becomes a failure, for instance). Without
//! it, each part's own error type would reach the caller, who could not
//! tell whether a call changed its shots, nor which part failed.
//!
//! The cases that need it:
//! - a busy device refuses a run's first call: nothing ran, and
//!   [`Retry::Later`] says a later run may succeed;
//! - a device whose calibration lapsed gives a call a mismatch: nothing of
//!   that call ran, and the run may go on with calls its setup serves;
//! - a device lost mid-call fails it: the shots' state is unknown, so the
//!   run ends;
//! - a driver whose instruction set does not fit the executor is refused
//!   when composed, naming both parts;
//! - a part in another process sends its error back as a serde value.
//!
//! The rest of the file: [`ProtocolErrorFields`], what an error holds;
//! [`ErrorKind`] and [`Retry`]; [`UnmetRequirement`], one requirement a
//! check found unmet.
//!
//! How Rust shapes it: [`ProtocolError`] says why its fields sit behind a
//! `Box`.

use std::fmt;

use serde::{Deserialize, Serialize};

use crate::protocol_rule::ProtocolRule;

/// Why composing was refused, a run was refused its seed, or a call got
/// no reply.
///
/// Plain data, with no borrowed source, so it can be sent to another
/// thread, or written to another process as a serde value. Its serde form
/// is its fields' own (`serde(transparent)`).
///
/// How Rust shapes it:
/// - **The fields sit behind a `Box`**, so that a call's
///   `Poll<Result<(), ProtocolError>>` is two words. Every part returns
///   that poll on every call, and two words come back in registers. Unboxed,
///   the poll is 80 bytes, copied through memory at each part. The price is
///   one allocation per error, and errors are rare.
/// - **`Deref` lends the fields**, so a reader writes `error.kind` as if
///   they were the error's own.
/// - **To build an error from its fields**, write
///   `ProtocolErrorFields { … }.into()`; to move a field out, take them all
///   with [`into_fields`](Self::into_fields).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(transparent)]
pub struct ProtocolError(Box<ProtocolErrorFields>);

/// What a [`ProtocolError`] holds.
///
/// It exists so that an error can be built from a struct literal, and its
/// fields moved out, while the error itself stays one pointer.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProtocolErrorFields {
    /// The part at fault: for a refusal, the part that refused; for a
    /// mismatch, the first unmet requirement's requirer. The protocol fills
    /// it in when the part leaves it empty.
    pub part: String,
    /// When it was found, and whether the call may have changed its shots.
    pub kind: ErrorKind,
    /// What went wrong, for a person to read. A broken rule a composition
    /// checks is named as `docs/rules.md` titles it:
    /// `(rule: one output per shot (CALL-6))`.
    pub message: String,
    /// Every requirement found unmet, for a mismatch found when composing,
    /// or when a run's seed is fixed; empty otherwise.
    pub unmet_requirements: Vec<UnmetRequirement>,
}

impl std::ops::Deref for ProtocolError {
    type Target = ProtocolErrorFields;

    fn deref(&self) -> &ProtocolErrorFields {
        &self.0
    }
}

impl std::ops::DerefMut for ProtocolError {
    fn deref_mut(&mut self) -> &mut ProtocolErrorFields {
        &mut self.0
    }
}

impl From<ProtocolErrorFields> for ProtocolError {
    fn from(fields: ProtocolErrorFields) -> Self {
        Self(Box::new(fields))
    }
}

impl ProtocolError {
    /// Its fields, by value: the way to move one out (its message, say),
    /// since `Deref` only lends them.
    #[must_use]
    pub fn into_fields(self) -> ProtocolErrorFields {
        *self.0
    }

    /// A refusal, which promises its call left no lasting effect
    /// ([`ends_the_run`](Self::ends_the_run)).
    #[must_use]
    pub fn refused(retry: Retry, message: impl Into<String>) -> Self {
        Self::unnamed(ErrorKind::Refused(retry), message)
    }

    /// A failure: the run cannot go on.
    #[must_use]
    pub fn failed(message: impl Into<String>) -> Self {
        Self::unnamed(ErrorKind::Failed, message)
    }

    /// A mismatch at `part`: the part cannot serve the composition it is
    /// in, so no run would start, or its setup cannot serve a call. The
    /// composition checks make these at each join. A part reports the same
    /// kind when it validates its own setup when built (an adapter checking
    /// the instruction set below it), or finds at a call that its setup
    /// lapsed (a calibration), so the caller handles one kind for every such
    /// fault.
    ///
    /// Returned by a call, it promises its call left no lasting effect
    /// ([`ends_the_run`](Self::ends_the_run)). Sending the call again
    /// succeeds only once the setup serves it. A part that finds a
    /// lapse after its call may have left an effect, or while a call it sent
    /// below for it is still pending, returns a failure instead, its message
    /// naming the lapse. A part that sends several calls below for one call
    /// passes a mismatch on only when none of them may have left an effect
    /// or is still pending.
    #[must_use]
    pub fn mismatch(part: &str, message: impl Into<String>) -> Self {
        Self::unnamed(ErrorKind::Mismatch, message).named(part)
    }

    /// For composers: one mismatch reporting every unmet requirement,
    /// named for the first one's requirer; `Ok` when every requirement is
    /// met.
    pub fn for_unmet_requirements(unmet_requirements: Vec<UnmetRequirement>) -> Result<(), Self> {
        let Some(first) = unmet_requirements.first() else {
            return Ok(());
        };
        let message = unmet_requirements
            .iter()
            .map(ToString::to_string)
            .collect::<Vec<_>>()
            .join("; ");
        let mut error = Self::mismatch(&first.requirer, message);
        error.unmet_requirements = unmet_requirements;
        Err(error)
    }

    /// The same error, naming `part` unless it names one already.
    #[must_use]
    pub fn named(mut self, part: &str) -> Self {
        if self.part.is_empty() {
            part.clone_into(&mut self.part);
        }
        self
    }

    /// For composers. Once a shot's state may have changed below, no call
    /// can promise it
    /// left no lasting effect ([`ends_the_run`](Self::ends_the_run)), so
    /// a refusal or a mismatch becomes a failure: any error then ends the
    /// run.
    #[must_use]
    pub fn once_shot_state_may_have_changed(mut self) -> Self {
        if self.ends_the_run() {
            return self;
        }
        let what = if self.is_refusal() {
            "refused"
        } else {
            "a mismatch"
        };
        self.message = format!(
            "{what} once a shot's state may have changed below {}: {}",
            ProtocolRule::ErrorOnceShotStateMayHaveChanged.tag(),
            self.message
        );
        self.kind = ErrorKind::Failed;
        self
    }

    /// Whether the call was refused, and sending it again unchanged may
    /// succeed as the kind's [`Retry`] says. Like a mismatch, it lets the
    /// run go on ([`ends_the_run`](Self::ends_the_run)).
    #[must_use]
    pub fn is_refusal(&self) -> bool {
        matches!(self.kind, ErrorKind::Refused(_))
    }

    /// Whether the error ended the run, which only a failure does: the
    /// shots' state is then unknown, so the executor that failed gets no
    /// further call until `finish`. The checked composition sees to it: the
    /// join into the part that failed gives this error to every later
    /// `submit` and `collect`, until `finish`
    /// ([`Executor::submit`](crate::Executor::submit), Errors).
    ///
    /// An error that lets the run go on, a refusal or a mismatch, promises
    /// that the call that returned it left no lasting effect on its shots,
    /// since its `submit`. The promise is that call's alone: other
    /// calls' changes to a shot it shares stay, and a driver's error
    /// returned at a run's end says nothing of the run's earlier calls.
    #[must_use]
    pub fn ends_the_run(&self) -> bool {
        self.kind == ErrorKind::Failed
    }

    /// An error of `kind`, naming no part yet.
    fn unnamed(kind: ErrorKind, message: impl Into<String>) -> Self {
        ProtocolErrorFields {
            part: String::new(),
            kind,
            message: message.into(),
            unmet_requirements: Vec::new(),
        }
        .into()
    }
}

impl fmt::Display for ProtocolError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}: {}: {}", self.part, self.kind, self.message)
    }
}

impl std::error::Error for ProtocolError {}

/// One requirement that a composition check, or a run's fixed-seed check,
/// found unmet. `docs/rules.md`, "Composing parts", gives each check.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct UnmetRequirement {
    /// The part that needs it; for a fixed seed, the run, as
    /// `a run with a fixed seed`.
    pub requirer: String,
    /// The part that does not give it.
    pub provider: String,
    /// What is missing.
    pub reason: String,
}

impl UnmetRequirement {
    /// For composers: `requirer` needs more from `provider`, for
    /// `reason`.
    #[must_use]
    pub fn new(requirer: &str, provider: &str, reason: String) -> Self {
        Self {
            requirer: requirer.into(),
            provider: provider.into(),
            reason,
        }
    }
}

impl fmt::Display for UnmetRequirement {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "{} needs more from {}: {}",
            self.requirer, self.provider, self.reason
        )
    }
}

/// When an error was found, and whether the call may have changed its
/// shots: what a caller may do next. A mismatch and a refusal let the run
/// go on ([`ProtocolError::ends_the_run`] gives their promise); a failure
/// ends it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum ErrorKind {
    /// Found when composing the parts, or checking a run's fixed seed,
    /// before anything runs; or returned by a call whose part's setup
    /// cannot serve it, which then left no lasting effect.
    Mismatch,
    /// Returned by a call, which then left no lasting effect; sending it
    /// again unchanged may succeed as the [`Retry`] says.
    Refused(Retry),
    /// The run cannot go on.
    Failed,
}

impl fmt::Display for ErrorKind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Mismatch => "a mismatch",
            Self::Refused(Retry::Later) => "refused, to retry later",
            Self::Refused(Retry::Never) => "refused, not to retry",
            Self::Failed => "failed",
        })
    }
}

/// Whether a refused call may succeed if sent again unchanged, by a caller
/// that keeps the contract.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Retry {
    /// Once something changes, such as a busy device freed.
    Later,
    /// Never: the call itself is at fault, or its caller broke the contract
    /// by making it then (such as over the calls-in-flight limit). A caller
    /// that keeps the contract never sends it unchanged.
    Never,
}

#[cfg(test)]
mod tests;
