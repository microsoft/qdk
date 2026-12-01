//! An executor composition: zero or more adapters on one executor, used as
//! one executor. Code that needs each part (to name it, or to check its
//! join) visits the parts in order, from the top, with a [`PartVisitor`],
//! without knowing how they nest.
//!
//! How Rust shapes it: **a visitor, not a list of parts.** The parts have
//! different types, and each join its own instruction-set type, so a list
//! of them would need one common type (`dyn`), which would lose the set
//! types that checking a join compares. Instead each part shows itself to
//! the visitor through a method generic over its type, so the visitor sees
//! every part, and every set, with its own type.

use crate::{Adapter, Executor, InstructionSet};

/// An executor composition, the executor below a join: zero or more
/// adapters on one executor, as `adapter.on(executor)` makes one. It is the
/// protocol's rule that an adapter on an executor is an executor, applied
/// once per adapter:
///
/// ```text
/// profiler.through(logger).on(simulator)?
///
/// AdapterExecutorComposition<Profiler,
///     AdapterExecutorComposition<Logger, ExecutorLast<Simulator>>>
///
///     Profiler    top
///     Logger
///     Simulator   its one executor, last
/// ```
///
/// An executor composition is either the executor last (`ExecutorLast`), or
/// an adapter on an executor composition (`AdapterExecutorComposition`,
/// which checks each call that crosses it). Each part is an executor to the
/// one above. An executor composition shows its parts to a [`PartVisitor`],
/// which names them or checks their joins, so a misfit names both sides.
///
/// Public only because the roles' hidden hooks name it;
/// [`Token`](crate::composition::Token) says why.
pub trait ExecutorComposition<S: InstructionSet>: Executor<Set = S> {
    /// The name of its top part.
    fn top_name(&self) -> &str;

    /// The name of its executor, last in the composition.
    fn executor_name(&self) -> &str;

    /// Shows `visitor` each of its parts, top to bottom: each adapter, then
    /// the executor. It is the only walk that shows every part: naming the
    /// parts and checking their joins both go through it. Two methods go
    /// down without it, each along one path: `executor_name` reads the
    /// name of the executor, last in the composition, and
    /// `set_limit_kept_by` changes the parts and stops at an adapter that
    /// offers its own limit, which a visitor over `&self` cannot do.
    ///
    /// Each kind writes its own case, as the arms of a `match` would: an
    /// adapter on an executor composition visits its adapter, then the
    /// executor composition below; the executor last visits its executor.
    fn visit_parts(&self, visitor: &mut impl PartVisitor);

    /// Records `part` as the part above that keeps its calls within the
    /// executor's limit on shots per call ([`CallLimits`](crate::CallLimits)),
    /// so that a call over it is refused naming `part`. A driver composed
    /// on top keeps the limit, by the calls it makes; so does an adapter
    /// that offers a limit of its own above
    /// ([`Adapter::offered_limits`]). An adapter that keeps the limit below
    /// passes `part` down; one that offers its own records itself instead.
    fn set_limit_kept_by(&mut self, part: &str);
}

/// What goes through an executor composition's parts, top to bottom: for
/// instance, naming each part, or checking each join.
///
/// Public only because [`ExecutorComposition`] names it.
pub trait PartVisitor {
    /// Visits an adapter named `name`, composed on `below`. `accepted` is
    /// the set it accepts on `below`.
    fn adapter<A: Adapter>(
        &mut self,
        adapter: &A,
        name: &str,
        accepted: &A::Above,
        below: &impl ExecutorComposition<A::Below>,
    );

    /// Visits the executor, last.
    fn executor<E: Executor>(&mut self, executor: &E);
}

/// What separates two parts' names in a composition's name, the part above
/// first: `"Relay >> SimulatorExecutor"`.
pub(crate) const PART_NAME_SEPARATOR: &str = " >> ";

/// The name of a part composed through another, as one part: the part
/// above's name, then the part below's (`"Relay >> Encoder"`).
#[cold]
pub(crate) fn pair_name(above: &str, below: &str) -> String {
    format!("{above}{PART_NAME_SEPARATOR}{below}")
}

/// An executor composition's name as an executor: its parts' names,
/// top to bottom, joined by [`PART_NAME_SEPARATOR`], so that an unmet
/// requirement naming it says which parts it holds. Built only when asked.
#[cold]
pub(crate) fn composite_name<S: InstructionSet>(
    composition: &(impl ExecutorComposition<S> + ?Sized),
) -> String {
    let mut name = CompositeName(String::new());
    composition.visit_parts(&mut name);
    name.0
}

/// The visitor [`composite_name`] builds an executor composition's name
/// with.
struct CompositeName(String);

impl PartVisitor for CompositeName {
    fn adapter<A: Adapter>(
        &mut self,
        _: &A,
        name: &str,
        _: &A::Above,
        _: &impl ExecutorComposition<A::Below>,
    ) {
        self.0.push_str(name);
        self.0.push_str(PART_NAME_SEPARATOR);
    }

    fn executor<E: Executor>(&mut self, executor: &E) {
        self.0.push_str(executor.name());
    }
}
