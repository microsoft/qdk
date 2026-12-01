//! The seal on the roles' hidden hooks: a token only this crate can make,
//! so that composing stays in this crate's hands.
//!
//! It exists so that every join is checked the same way, however the parts
//! are grouped. Composing goes through one hook per role ([`Token`] lists
//! them), and the compositions the hooks make check each join. Without the
//! seal, a part could override its hook and compose itself past the
//! composition checks, or call a hook to build a composition nobody
//! checked.
//!
//! The cases that need it rely on what composing guarantees:
//! - a debugger that reruns one shot needs an executor that replays:
//!   composing checks it, so a rerun cannot quietly give other readouts;
//! - a run's error names the part at fault, since each join names its
//!   parts.
//!
//! How Rust shapes it:
//! - **A public type in a private module.** Each hook takes a `Token`.
//!   Outside this crate, `Token` can be neither named, which overriding a
//!   hook needs, nor built, which calling one needs, so no code there can
//!   do either.
//! - **`pub`, not `pub(crate)`.** A public trait's method that names a
//!   crate-private type draws the `private_interfaces` lint, while a `pub`
//!   type in a private module is as unreachable, with no lint to silence.
//!   The hooks also name
//!   [`ExecutorComposition`](crate::composition::ExecutorComposition), `pub`
//!   in a private module for the same reason.

/// The proof that a call comes from this crate, passed to the roles' hidden
/// hooks, so that only this crate composes parts (a closed composition). A
/// join may be checked more than once: in
/// `let x = a.on(e)?; d.on(x)`, `a`'s join is checked at `a.on`, then
/// again at `d.on`.
///
/// Each hook makes a composition, named for the role its part becomes:
/// - [`Executor::into_executor_composition`](crate::Executor::into_executor_composition):
///   a plain executor becomes the executor last in its composition, whose
///   calls it checks. An adapter on an executor returns itself,
///   so its parts stay visible.
/// - [`Adapter::executor_on`](crate::Adapter::executor_on): an adapter on
///   the executor below becomes an executor. An adapter composition,
///   `a.through(b)`, puts each adapter on its own join.
/// - [`Driver::runner_on`](crate::Driver::runner_on): a driver on the
///   executor below becomes a runner, the terminal composition. A driver
///   through an adapter puts the driver on the adapter, each on its own
///   join.
#[derive(Clone, Copy)]
pub struct Token(pub(crate) ());
