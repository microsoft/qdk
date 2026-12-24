// Copyright (c) Microsoft Corporation.
// Licensed under the MIT License.

//! The executor protocol: the roles a component can play, and how they
//! compose.
//!
//! Inputs flow down by value. Outputs flow up into a buffer the caller owns:
//! a callee appends to `output` and never clears it, so a caller can reuse one
//! buffer across calls instead of allocating a new one for every answer.
//! Errors are reported through each role's `ReturnTy`. When a call fails, what
//! it appended to `output` before failing is unspecified.

use std::marker::PhantomData;

// ── Roles ───────────────────────────────────────────────────────────────────

/// Drives the executor below it: it decides what to send down, and consumes
/// what comes back.
///
/// ```text
///  ┌──────────────────────────────────────────────────────┐
///  │                        Driver                        │
///  └─┬────────────────────────────────────▲───────────────┘
///    │                                    │
///  ┌─▼───────────────┐                  ┌─┴───────────────┐
///  │ LowerInput      │                  │ LowerOutput     │
///  └─────────────────┘                  └─────────────────┘
/// ```
pub trait Driver {
    /// [`Self::drive`]'s return type. This allows customizing error reporting.
    type ReturnTy;

    /// The input to `below`.
    type BelowInput;
    /// The output from `below`.
    type BelowOutput;
    /// `below`'s return type. This allows customizing error reporting.
    type BelowReturnTy;

    /// Drives `below`, calling it as often as it needs.
    fn drive(
        &mut self,
        below: &mut dyn Executor<
            Input = Self::BelowInput,
            Output = Self::BelowOutput,
            ReturnTy = Self::BelowReturnTy,
        >,
    ) -> Self::ReturnTy;
}

impl<T: Driver + ?Sized> Driver for &mut T {
    type ReturnTy = T::ReturnTy;
    type BelowInput = T::BelowInput;
    type BelowOutput = T::BelowOutput;
    type BelowReturnTy = T::BelowReturnTy;

    fn drive(
        &mut self,
        below: &mut dyn Executor<
            Input = Self::BelowInput,
            Output = Self::BelowOutput,
            ReturnTy = Self::BelowReturnTy,
        >,
    ) -> Self::ReturnTy {
        (**self).drive(below)
    }
}

impl<T: Driver + ?Sized> Driver for Box<T> {
    type ReturnTy = T::ReturnTy;
    type BelowInput = T::BelowInput;
    type BelowOutput = T::BelowOutput;
    type BelowReturnTy = T::BelowReturnTy;

    fn drive(
        &mut self,
        below: &mut dyn Executor<
            Input = Self::BelowInput,
            Output = Self::BelowOutput,
            ReturnTy = Self::BelowReturnTy,
        >,
    ) -> Self::ReturnTy {
        (**self).drive(below)
    }
}

/// Answers each input by calling the executor below it, as often as it needs.
///
/// ```text
///  ┌─────────────────┐                  ┌─────────────────┐
///  │ Input           │                  │ Output          │
///  └─┬───────────────┘                  └─▲───────────────┘
///    │                                    │
///  ┌─▼────────────────────────────────────┴───────────────┐
///  │                       Adapter                        │
///  └─┬────────────────────────────────────▲───────────────┘
///    │                                    │
///  ┌─▼───────────────┐                  ┌─┴───────────────┐
///  │ LowerInput      │                  │ LowerOutput     │
///  └─────────────────┘                  └─────────────────┘
/// ```
///
/// `below` is a trait object, so an adapter can itself be boxed: a stack whose
/// length is only known at run time, like the layers of a qodec, is a
/// [`Chain`](crate::Chain) of boxed adapters.
pub trait Adapter {
    /// The input to the adapter.
    type Input;
    /// The adapter output.
    type Output;
    /// [`Self::adapt`]'s return type. This allows customizing error reporting.
    type ReturnTy;

    /// The input to `below`.
    type BelowInput;
    /// The output from `below`.
    type BelowOutput;
    /// `below`'s return type. This allows customizing error reporting.
    type BelowReturnTy;

    /// Answers `input` by appending to `output`, calling `below` as often as
    /// it needs.
    fn adapt(
        &mut self,
        input: Self::Input,
        output: &mut Self::Output,
        below: &mut dyn Executor<
            Input = Self::BelowInput,
            Output = Self::BelowOutput,
            ReturnTy = Self::BelowReturnTy,
        >,
    ) -> Self::ReturnTy;
}

impl<T: Adapter + ?Sized> Adapter for &mut T {
    type Input = T::Input;
    type Output = T::Output;
    type ReturnTy = T::ReturnTy;
    type BelowInput = T::BelowInput;
    type BelowOutput = T::BelowOutput;
    type BelowReturnTy = T::BelowReturnTy;

    fn adapt(
        &mut self,
        input: Self::Input,
        output: &mut Self::Output,
        below: &mut dyn Executor<
            Input = Self::BelowInput,
            Output = Self::BelowOutput,
            ReturnTy = Self::BelowReturnTy,
        >,
    ) -> Self::ReturnTy {
        (**self).adapt(input, output, below)
    }
}

impl<T: Adapter + ?Sized> Adapter for Box<T> {
    type Input = T::Input;
    type Output = T::Output;
    type ReturnTy = T::ReturnTy;
    type BelowInput = T::BelowInput;
    type BelowOutput = T::BelowOutput;
    type BelowReturnTy = T::BelowReturnTy;

    fn adapt(
        &mut self,
        input: Self::Input,
        output: &mut Self::Output,
        below: &mut dyn Executor<
            Input = Self::BelowInput,
            Output = Self::BelowOutput,
            ReturnTy = Self::BelowReturnTy,
        >,
    ) -> Self::ReturnTy {
        (**self).adapt(input, output, below)
    }
}

/// Answers each input it is given, synchronously.
///
/// ```text
///  ┌─────────────────┐                  ┌─────────────────┐
///  │ Input           │                  │ Output          │
///  └─┬───────────────┘                  └─▲───────────────┘
///    │                                    │
///  ┌─▼────────────────────────────────────┴───────────────┐
///  │                      Executor                        │
///  └──────────────────────────────────────────────────────┘
/// ```
pub trait Executor {
    /// The input to the executor.
    type Input;
    /// The executor output.
    type Output;
    /// [`Self::execute`]'s return type. This allows customizing error reporting.
    type ReturnTy;

    /// Answers `input` by appending to `output`.
    fn execute(&mut self, input: Self::Input, output: &mut Self::Output) -> Self::ReturnTy;
}

impl<T: Executor + ?Sized> Executor for &mut T {
    type Input = T::Input;
    type Output = T::Output;
    type ReturnTy = T::ReturnTy;

    fn execute(&mut self, input: Self::Input, output: &mut Self::Output) -> Self::ReturnTy {
        (**self).execute(input, output)
    }
}

impl<T: Executor + ?Sized> Executor for Box<T> {
    type Input = T::Input;
    type Output = T::Output;
    type ReturnTy = T::ReturnTy;

    fn execute(&mut self, input: Self::Input, output: &mut Self::Output) -> Self::ReturnTy {
        (**self).execute(input, output)
    }
}

/// Runs on its own: a [`Driver`] composed down to an [`Executor`].
///
/// ```text
///  ┌──────────────────────────────────────────────────────┐
///  │                       Runnable                       │
///  └──────────────────────────────────────────────────────┘
/// ```
pub trait Runnable {
    /// [`Self::run`]'s return type. This allows customizing error reporting.
    type ReturnTy;

    /// Runs to completion.
    fn run(&mut self) -> Self::ReturnTy;
}

impl<T: Runnable + ?Sized> Runnable for &mut T {
    type ReturnTy = T::ReturnTy;

    fn run(&mut self) -> Self::ReturnTy {
        (**self).run()
    }
}

impl<T: Runnable + ?Sized> Runnable for Box<T> {
    type ReturnTy = T::ReturnTy;

    fn run(&mut self) -> Self::ReturnTy {
        (**self).run()
    }
}

/// An executor that calls `f` (see [`from_fn`]).
pub struct FromFn<F, I, O, R> {
    f: F,
    types: PhantomData<fn(I, &mut O) -> R>,
}

impl<F, I, O, R> Executor for FromFn<F, I, O, R>
where
    F: FnMut(I, &mut O) -> R,
{
    type Input = I;
    type Output = O;
    type ReturnTy = R;

    fn execute(&mut self, input: I, output: &mut O) -> R {
        (self.f)(input, output)
    }
}

/// An executor that answers with `f`, such as a closure. (A blanket
/// implementation for closures would conflict with the one for `&mut T`.)
pub fn from_fn<I, O, R, F: FnMut(I, &mut O) -> R>(f: F) -> FromFn<F, I, O, R> {
    FromFn {
        f,
        types: PhantomData,
    }
}

// ── Composition ─────────────────────────────────────────────────────────────

/// `a` on top of `b`. What the pair is depends on what its parts are, and
/// the types must agree at the seam, so a mismatched pair does not compile:
///
/// | `a`       | `b`        | `Composition<A, B>` |
/// |-----------|------------|---------------------|
/// | Driver    | Adapter    | Driver              |
/// | Adapter   | Adapter    | Adapter             |
/// | Adapter   | Executor   | Executor            |
/// | Driver    | Executor   | Runnable            |
///
/// A composition of [`Blueprint`](crate::Blueprint)s is a blueprint of the
/// composition of their instances.
#[derive(Clone, Debug, Default)]
pub struct Composition<A, B> {
    /// The piece on top.
    pub a: A,
    /// The piece below it.
    pub b: B,
}

/// `a` on top of `b`.
pub fn compose<A, B>(a: A, b: B) -> Composition<A, B> {
    Composition { a, b }
}

/// Composes any number of pieces, right to left:
/// `compose!(a, b, c)` is `compose(a, compose(b, c))`.
#[macro_export]
macro_rules! compose {
    ($single:expr $(,)?) => {
        $single
    };
    ($first:expr, $($rest:expr),+ $(,)?) => {
        $crate::compose($first, $crate::compose!($($rest),+))
    };
}

// ── Autotraits ──────────────────────────────────────────────────────────────

impl<A, B> Driver for Composition<A, B>
where
    A: Driver,
    B: Adapter<Input = A::BelowInput, Output = A::BelowOutput, ReturnTy = A::BelowReturnTy>,
{
    type ReturnTy = A::ReturnTy;
    type BelowInput = B::BelowInput;
    type BelowOutput = B::BelowOutput;
    type BelowReturnTy = B::BelowReturnTy;

    fn drive(
        &mut self,
        below: &mut dyn Executor<
            Input = Self::BelowInput,
            Output = Self::BelowOutput,
            ReturnTy = Self::BelowReturnTy,
        >,
    ) -> Self::ReturnTy {
        self.a.drive(&mut Composition {
            a: &mut self.b,
            b: below,
        })
    }
}

impl<A, B> Adapter for Composition<A, B>
where
    A: Adapter,
    B: Adapter<Input = A::BelowInput, Output = A::BelowOutput, ReturnTy = A::BelowReturnTy>,
{
    type Input = A::Input;
    type Output = A::Output;
    type ReturnTy = A::ReturnTy;
    type BelowInput = B::BelowInput;
    type BelowOutput = B::BelowOutput;
    type BelowReturnTy = B::BelowReturnTy;

    fn adapt(
        &mut self,
        input: Self::Input,
        output: &mut Self::Output,
        below: &mut dyn Executor<
            Input = Self::BelowInput,
            Output = Self::BelowOutput,
            ReturnTy = Self::BelowReturnTy,
        >,
    ) -> Self::ReturnTy {
        self.a.adapt(
            input,
            output,
            &mut Composition {
                a: &mut self.b,
                b: below,
            },
        )
    }
}

impl<A, B> Executor for Composition<A, B>
where
    A: Adapter,
    B: Executor<Input = A::BelowInput, Output = A::BelowOutput, ReturnTy = A::BelowReturnTy>,
{
    type Input = A::Input;
    type Output = A::Output;
    type ReturnTy = A::ReturnTy;

    fn execute(&mut self, input: Self::Input, output: &mut Self::Output) -> Self::ReturnTy {
        self.a.adapt(input, output, &mut self.b)
    }
}

impl<A, B> Runnable for Composition<A, B>
where
    A: Driver,
    B: Executor<Input = A::BelowInput, Output = A::BelowOutput, ReturnTy = A::BelowReturnTy>,
{
    type ReturnTy = A::ReturnTy;

    fn run(&mut self) -> Self::ReturnTy {
        self.a.drive(&mut self.b)
    }
}

#[cfg(test)]
mod tests {
    use super::{Adapter, Driver, Executor, Runnable, compose, from_fn};

    /// Adds `step` to every number going down, and subtracts it from every
    /// answer coming up. Answers 0 with -1 itself, without calling below.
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
            if m == 0 {
                output.push(-1);
                return;
            }
            let start = output.len();
            below.execute(m + self.step, output);
            for answer in &mut output[start..] {
                *answer -= self.step;
            }
        }
    }

    /// Answers with twice its input.
    fn doubler() -> impl Executor<Input = i64, Output = Vec<i64>, ReturnTy = ()> {
        from_fn(|m: i64, output: &mut Vec<i64>| output.push(2 * m))
    }

    /// Sends each of its inputs down, and sums the answers.
    struct Summer {
        inputs: Vec<i64>,
    }

    impl Driver for Summer {
        type ReturnTy = i64;
        type BelowInput = i64;
        type BelowOutput = Vec<i64>;
        type BelowReturnTy = ();

        fn drive(
            &mut self,
            below: &mut dyn Executor<Input = i64, Output = Vec<i64>, ReturnTy = ()>,
        ) -> i64 {
            let mut answers = Vec::new();
            for &m in &self.inputs {
                below.execute(m, &mut answers);
            }
            answers.iter().sum()
        }
    }

    #[test]
    fn executors_append_to_the_callers_output() {
        let mut doubler = doubler();
        let mut output = vec![7];
        doubler.execute(3, &mut output);
        let mut boxed: Box<dyn Executor<Input = i64, Output = Vec<i64>, ReturnTy = ()> + '_> =
            Box::new(&mut doubler);
        boxed.execute(4, &mut output);
        assert_eq!(output, [7, 6, 8]);
    }

    #[test]
    fn an_adapter_on_an_executor_is_an_executor() {
        let mut shot = compose(Shift { step: 1 }, doubler());
        let mut output = Vec::new();
        // 1 → 2 → doubled to 4 → 3 above.
        shot.execute(1, &mut output);
        shot.execute(0, &mut output);
        assert_eq!(output, [3, -1]);
    }

    #[test]
    fn adapters_on_adapters_compose_right_to_left() {
        let mut shot = crate::compose!(Shift { step: 1 }, Shift { step: 10 }, doubler());
        let mut output = Vec::new();
        // 1 → 2 → 12 → doubled to 24 → 14 → 13.
        shot.execute(1, &mut output);
        assert_eq!(output, [13]);
        let mut layers = compose(Shift { step: 1 }, Shift { step: 10 });
        let mut boxed: Box<
            dyn Adapter<
                    Input = i64,
                    Output = Vec<i64>,
                    ReturnTy = (),
                    BelowInput = i64,
                    BelowOutput = Vec<i64>,
                    BelowReturnTy = (),
                >,
        > = Box::new(Shift { step: 100 });
        let mut output = Vec::new();
        layers.adapt(1, &mut output, &mut compose(&mut boxed, doubler()));
        // 1 → 2 → 12 → 112 → doubled to 224 → 124 → 114 → 113.
        assert_eq!(output, [113]);
    }

    #[test]
    fn a_driver_down_to_an_executor_runs() {
        let mut run = crate::compose!(
            Summer {
                inputs: vec![1, 2, 0]
            },
            Shift { step: 1 },
            doubler(),
        );
        // 1 → 3, 2 → 5, 0 → -1.
        assert_eq!(run.run(), 7);
        let mut driver = compose(Summer { inputs: vec![1, 2] }, Shift { step: 1 });
        assert_eq!(driver.drive(&mut doubler()), 8);
    }
}
