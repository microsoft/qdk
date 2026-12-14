// Copyright (c) Microsoft Corporation.
// Licensed under the MIT License.

//! Stacks whose length is only known at run time, and blueprints. Nothing in
//! this module knows about qodecs: it is the plumbing, and
//! [`protocol`](crate::protocol) says what flows through it.
//!
//! [`Composition`] stacks pieces whose number is known at compile time.
//! [`Chain`] stacks any number of boxed [`Adapter`]s that speak the same types
//! above and below, such as the layers of a qodec. Chains compose further.

use super::executor::{Adapter, Composition, Executor};

// ── Chain ───────────────────────────────────────────────────────────────────

/// A boxed adapter that speaks `I`, `O` and `R` both above and below, so any
/// number of them can be chained.
pub type Link<I, O, R> = Box<
    dyn Adapter<
            Input = I,
            Output = O,
            ReturnTy = R,
            BelowInput = I,
            BelowOutput = O,
            BelowReturnTy = R,
        >,
>;

/// Any number of adapters stacked in order, the first on top. It is an
/// adapter itself. Use it when the number of adapters is only known at run
/// time, as with the layers of a qodec; use [`Composition`] otherwise. An
/// empty chain passes inputs straight to the executor below.
pub struct Chain<I, O, R> {
    links: Vec<Link<I, O, R>>,
}

impl<I, O, R> Chain<I, O, R> {
    /// Chains `links`, the first on top.
    #[must_use]
    pub fn new(links: Vec<Link<I, O, R>>) -> Self {
        Self { links }
    }

    /// The number of adapters.
    #[must_use]
    pub fn len(&self) -> usize {
        self.links.len()
    }

    /// Whether the chain has no adapters.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.links.is_empty()
    }
}

impl<I, O, R> Adapter for Chain<I, O, R> {
    type Input = I;
    type Output = O;
    type ReturnTy = R;
    type BelowInput = I;
    type BelowOutput = O;
    type BelowReturnTy = R;

    fn adapt(
        &mut self,
        input: I,
        output: &mut O,
        below: &mut dyn Executor<Input = I, Output = O, ReturnTy = R>,
    ) -> R {
        Rest {
            links: &mut self.links,
            below,
        }
        .execute(input, output)
    }
}

/// The links of a chain from some point down, over the executor below the
/// chain, seen as one executor.
struct Rest<'a, I, O, R> {
    links: &'a mut [Link<I, O, R>],
    below: &'a mut dyn Executor<Input = I, Output = O, ReturnTy = R>,
}

impl<I, O, R> Executor for Rest<'_, I, O, R> {
    type Input = I;
    type Output = O;
    type ReturnTy = R;

    fn execute(&mut self, input: I, output: &mut O) -> R {
        match self.links.split_first_mut() {
            None => self.below.execute(input, output),
            Some((first, links)) => first.adapt(
                input,
                output,
                &mut Rest {
                    links,
                    below: &mut *self.below,
                },
            ),
        }
    }
}

// ── Blueprints ──────────────────────────────────────────────────────────────

/// Shot-independent data from which a fresh component is built for every
/// shot. Planning is the expensive part, done once; instantiating is cheap.
pub trait Blueprint {
    /// The component it builds.
    type Instance;
    /// Builds a fresh component.
    fn instantiate(&self) -> Self::Instance;
}

impl<A: Blueprint, B: Blueprint> Blueprint for Composition<A, B> {
    type Instance = Composition<A::Instance, B::Instance>;

    fn instantiate(&self) -> Self::Instance {
        Composition {
            a: self.a.instantiate(),
            b: self.b.instantiate(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{Chain, Link};
    use crate::executor::{Adapter, Executor, compose, from_fn};

    /// Adds `step` to every number going down, and subtracts it from every
    /// answer coming up.
    struct Shift {
        step: i64,
    }

    impl Adapter for Shift {
        type Input = i64;
        type Output = Vec<i64>;
        type ReturnTy = ();
        type BelowInput = i64;
        type BelowOutput = Vec<i64>;
        type BelowReturnTy = ();

        fn adapt(
            &mut self,
            m: i64,
            output: &mut Vec<i64>,
            below: &mut dyn Executor<Input = i64, Output = Vec<i64>, ReturnTy = ()>,
        ) {
            let start = output.len();
            below.execute(m + self.step, output);
            for answer in &mut output[start..] {
                *answer -= self.step;
            }
        }
    }

    fn doubler() -> impl Executor<Input = i64, Output = Vec<i64>, ReturnTy = ()> {
        from_fn(|m: i64, output: &mut Vec<i64>| output.push(2 * m))
    }

    #[test]
    fn chains_compose_like_compositions() {
        let links: Vec<Link<i64, Vec<i64>, ()>> =
            vec![Box::new(Shift { step: 1 }), Box::new(Shift { step: 10 })];
        let mut output = Vec::new();
        compose(Chain::new(links), doubler()).execute(1, &mut output);
        assert_eq!(output, [13]);
        let empty: Chain<i64, Vec<i64>, ()> = Chain::new(Vec::new());
        compose(empty, doubler()).execute(7, &mut output);
        assert_eq!(output, [13, 14]);
    }
}
