//! An adapter composition: an adapter composed through another, as one
//! adapter.
//!
//! It lets adapters be grouped before the executor below is known (a
//! profiler over a translation, say): whatever takes one adapter then takes
//! the group. However the group is used, its adapters run as they would
//! composed one by one, and a call's error names the adapter that made it.
//! Held whole by another part, the group's composition checks are its
//! holder's: a mismatch at the holder's join names the holder.
//!
//! It is what [`AdapterExt::through`](crate::AdapterExt::through) returns;
//! users see only an `impl Adapter`. Making it checks nothing
//! ([`AdapterExt::through`](crate::AdapterExt::through) says why).
use std::sync::OnceLock;
use std::task::{Context, Poll};

use crate::composition::Token;
use crate::composition::{
    AdapterCallState, AdapterExecutorCompositionMut, ExecutorComposition,
    ShotStateChangeTrackingExecutor, leaving, pair_name,
};
use crate::{Adapter, Batch, CallLimits, Executor, Features, ProtocolError, Replies, Seed, ShotId};

/// `upper` over `lower`, as one adapter. Composed on an executor, it is the
/// two adapters each on its own join ([`Adapter::executor_on`]). Called as
/// one adapter (by a user's adapter that delegates to it), it runs `upper`
/// on `lower` on the executor below, as an
/// [`AdapterExecutorCompositionMut`], which checks each checked call
/// against the set `lower` accepts on that executor. Its
/// errors name `upper` or `lower`, whichever made them, and a refusal of
/// `upper`'s, once a shot's state may have changed below it during its
/// call, is a failure.
pub(crate) struct AdapterComposition<U: Adapter, L: Adapter<Above = U::Below>> {
    /// The adapter on top.
    upper: U,
    /// The adapter below it.
    lower: L,
    /// `lower`'s name, which its errors carry.
    lower_name: String,
    /// `lower`'s name, then those of the executor below, built when first
    /// asked in a run; cleared after the run's `finish`.
    lower_guarded_name: OnceLock<String>,
    /// The set `lower` accepts on the executor below, against which a checked
    /// call to `lower` is checked. Found at `lower`'s first call in a run, as
    /// the executor below is known only then; `None` before it and after the
    /// run's `finish`.
    lower_accepted: Option<L::Above>,
    /// Both names, top to bottom, built when first asked (through `&self`).
    name: OnceLock<String>,
    /// The call in progress through `lower`.
    state: AdapterCallState,
    /// Whether `upper` left its call pending, so that the next `adapt`
    /// continues it.
    upper_pending: bool,
    /// Whether a shot's state may have changed below `upper` during its
    /// current call, so that its refusal is one no longer; cleared as each
    /// new call starts.
    upper_shot_state_may_have_changed: bool,
}

impl<U: Adapter, L: Adapter<Above = U::Below>> AdapterComposition<U, L> {
    /// `upper` over `lower`.
    pub(crate) fn new(upper: U, lower: L) -> Self {
        Self {
            lower_name: lower.name().to_owned(),
            upper,
            lower,
            lower_accepted: None,
            lower_guarded_name: OnceLock::new(),
            name: OnceLock::new(),
            state: AdapterCallState::default(),
            upper_pending: false,
            upper_shot_state_may_have_changed: false,
        }
    }
}

/// `lower` on `below`, as an [`AdapterExecutorCompositionMut`] borrowed
/// from `through`'s fields, for `upper` to call.
macro_rules! lower_mut {
    ($through:expr, $below:expr) => {{
        let lower_accepted = $through
            .lower_accepted
            .get_or_insert_with(|| $through.lower.accepted_set($below.accepted_set()));
        AdapterExecutorCompositionMut::new(
            &mut $through.lower,
            $below,
            lower_accepted,
            &$through.lower_name,
            &$through.lower_guarded_name,
            &mut $through.state,
        )
    }};
}

impl<U: Adapter, L: Adapter<Above = U::Below>> Adapter for AdapterComposition<U, L> {
    type Above = U::Above;
    type Below = L::Below;

    fn accepted_set(&self, below: &L::Below) -> U::Above {
        self.upper.accepted_set(&self.lower.accepted_set(below))
    }

    fn sent_set(&self, received: &U::Above) -> L::Below {
        self.lower.sent_set(&self.upper.sent_set(received))
    }

    fn adapt(
        &mut self,
        cx: &mut Context<'_>,
        call: &[Batch<'_, U::Above>],
        seed: Seed,
        replies: &mut Replies<U::Above>,
        below: &mut impl Executor<Set = L::Below>,
    ) -> Poll<Result<(), ProtocolError>> {
        if !self.upper_pending {
            self.upper_shot_state_may_have_changed = false;
        }
        let poll = self.upper.adapt(
            cx,
            call,
            seed,
            replies,
            &mut ShotStateChangeTrackingExecutor::new(
                &mut lower_mut!(self, below),
                &mut self.upper_shot_state_may_have_changed,
            ),
        );
        self.upper_pending = poll.is_pending();
        match poll {
            Poll::Ready(Err(error)) => Poll::Ready(Err(leaving(
                error,
                self.upper_shot_state_may_have_changed,
                self.upper.name(),
            ))),
            poll => poll,
        }
    }

    /// Both names, top to bottom: `"Relay >> Encoder"`.
    fn name(&self) -> &str {
        self.name
            .get_or_init(|| pair_name(self.upper.name(), &self.lower_name))
    }

    fn required_features(&self) -> Features {
        self.upper
            .required_features()
            .union(self.lower.required_features())
    }

    /// The limit `upper` offers on the limit `lower` offers on `below`.
    fn offered_limits(&self, below: CallLimits) -> CallLimits {
        self.upper.offered_limits(self.lower.offered_limits(below))
    }

    fn end_shots(&mut self, shots: &[ShotId], below: &mut impl Executor<Set = L::Below>) {
        self.upper.end_shots(shots, &mut lower_mut!(self, below));
    }

    fn finish(&mut self, below: &mut impl Executor<Set = L::Below>) {
        let mut lower = lower_mut!(self, below);
        self.upper.finish(&mut lower);
        lower.finish_adapter();
        self.lower_accepted = None;
        self.lower_guarded_name = OnceLock::new();
        self.upper_pending = false;
    }

    /// `upper` on `lower` on `below`, each on its own join.
    fn executor_on<C: ExecutorComposition<L::Below>>(
        self,
        token: Token,
        below: C,
    ) -> impl ExecutorComposition<U::Above> {
        self.upper
            .executor_on(token, self.lower.executor_on(token, below))
    }
}

#[cfg(test)]
mod tests;
