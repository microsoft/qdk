//! Composing an adapter, top-down: every adapter can go `through` another
//! adapter, which gives one adapter, and then `on` an executor, which gives
//! one executor. For instance, `relay.through(encoder).on(simulator)?` is
//! one executor that accepts what `relay` accepts and runs on `simulator`.

use super::AdapterComposition;
use crate::composition::Token;
use crate::protocol_contract::composition_time::check_executor_composition;
use crate::{Adapter, Executor, ProtocolError};

/// Composes an adapter through other adapters, then on an executor.
///
/// Implemented for every adapter, on a trait of its own so that no part
/// can override its methods: composing always runs the composition checks.
pub trait AdapterExt: Adapter + Sized {
    /// Composes this adapter on `below` into one executor, which accepts
    /// the adapter's set and can be composed further. Every join is checked
    /// first, including that each adapter accepts only what it can send
    /// below (law L1, [`Adapter::accepted_set`]).
    ///
    /// # Errors
    ///
    /// A mismatch listing every unmet requirement of every join.
    fn on(
        self,
        below: impl Executor<Set = Self::Below>,
    ) -> Result<impl Executor<Set = Self::Above>, ProtocolError> {
        let composition = self.executor_on(Token(()), below.into_executor_composition(Token(())));
        ProtocolError::for_unmet_requirements(check_executor_composition(&composition))?;
        Ok(composition)
    }

    /// Composes this adapter over `lower` into one adapter. It accepts what
    /// this adapter accepts, sends what `lower` sends, and is named by both
    /// names, top to bottom (`"Relay >> Encoder"`).
    ///
    /// It returns no `Result`, because nothing can be checked yet. The
    /// compiler checks that `lower` takes the set type this adapter sends.
    /// But what each adapter accepts depends on the set below it, and only
    /// the executor offers the features both require. So each adapter's join
    /// is checked when the result is composed [`on`](AdapterExt::on) an
    /// executor. An unmet requirement then names the one adapter at fault
    /// (`Encoder`), not the pair.
    ///
    /// A user's part that calls the result directly, without composing it
    /// on an executor, is responsible for its joins; the conformance kit
    /// checks them.
    fn through<L: Adapter<Above = Self::Below>>(
        self,
        lower: L,
    ) -> impl Adapter<Above = Self::Above, Below = L::Below> {
        AdapterComposition::new(self, lower)
    }
}

impl<A: Adapter> AdapterExt for A {}
