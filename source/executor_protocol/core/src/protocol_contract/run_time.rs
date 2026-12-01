//! The run-time checks: the rules checked while parts run, once per run,
//! on each checked call, and on each checked call's reply.
//!
//! They catch what composing cannot know: the seed a caller asks for, the
//! checked calls a part sends, and the replies a part writes. Each check
//! only returns its verdict: it passes, or gives the error to raise. It
//! keeps no state and changes nothing. Its callers keep the state and act
//! on the verdict:
//! - the runner calls the per-run check;
//! - for each part that receives calls, [`CallChecks`] keeps the state of
//!   a checked call and calls the per-call and per-reply checks. That
//!   state is where the call's reply starts ([`ReplyAt`](reply_at::ReplyAt))
//!   and, once the call is left `Pending`, the call to expect again
//!   ([`PendingCall`](pending_call::PendingCall)).
//!
//! The composition's own work (pairing outputs with shots) checks what it
//! relies on itself.

mod call_checks;
mod pending_call;
pub(crate) mod per_call;
pub(crate) mod per_reply;
pub(crate) mod per_run;
mod reply_at;

pub(crate) use call_checks::CallChecks;
