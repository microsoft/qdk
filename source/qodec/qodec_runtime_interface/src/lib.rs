// Copyright (c) Microsoft Corporation.
// Licensed under the MIT License.

#![deny(missing_docs)]

//! The interfaces of the qodec runtime: what a component is, how components
//! compose, what flows between them, and the roles they play. Implementations
//! live elsewhere: `qodec_runtime_model` is the model of a qodec that pieces
//! plan from, `qodec_runtime_reader` reads a qodec into it,
//! `qodec_runtime` has the runtime pieces, plan assembly, and ready-made
//! designs. This crate only shapes the system.
//!
//! A qodec is a stack of instruction sets (ISAs): each layer's gadgets
//! implement the layer's instructions as circuits of the ISA below (see the
//! qodec [lowering chain][lowering-chain]). The runtime runs programs for the
//! top ISA on a backend for the bottom ISA.
//!
//! # Roles and composition
//!
//! An [`Executor`] answers each input it is given. An [`Adapter`] answers
//! each input by calling the executor below it, as often as it needs. A
//! [`Driver`] drives an executor below it, and a [`Runnable`] runs on its own.
//! Inputs flow down as arguments. Outputs flow up into a buffer the caller
//! owns: each callee appends to it, so a caller can reuse one buffer across
//! calls. Each role reports errors through its own `ReturnTy`.
//!
//! ```text
//!  ┌─────────────────┐                  ┌─────────────────┐
//!  │ Input           │                  │ Output          │
//!  └─┬───────────────┘                  └─▲───────────────┘
//!    │ adapt(input, &mut output, below)   │ appended
//!  ┌─▼────────────────────────────────────┴───────────────┐
//!  │                        Adapter                       │
//!  └─┬────────────────────────────────────▲───────────────┘
//!    │ below.execute(..), 0..n times      │ appended
//!  ┌─▼───────────────┐                  ┌─┴───────────────┐
//!  │ LowerInput      │                  │ LowerOutput     │
//!  └─────────────────┘                  └─────────────────┘
//! ```
//!
//! [`compose()`] puts one piece on another ([`Composition`]): an adapter on an
//! executor is an executor, an adapter on an adapter is an adapter, a driver
//! on an adapter is a driver, and a driver on an executor is runnable.
//! [`compose!`] composes any number of pieces, and [`Chain`] any number of
//! boxed adapters. A [`Blueprint`] is the shot-independent plan of a
//! component, from which a fresh one is built per shot; blueprints compose
//! like their instances.
//!
//! # Three roles
//!
//! The [`protocol`] fixes what each layer takes and answers:
//!
//! ```text
//!   │ Vec<Call>                          ▲ Vec<Reply>       (upper ISA)
//!  ┌▼────────────────────────────────────┴┐
//!  │ Controller<N>  (if a decoder pends)  │
//!  └┬────────────────────────────────────▲┘
//!   │ Vec<Call>                          │ Vec<Reply<N>>
//!  ┌▼────────────────────────────────────┴┐
//!  │ Decoder<N, C>                        │
//!  └┬────────────────────────────────────▲┘
//!   │ Vec<Lower<C>>                      │ Vec<Record>      (gadget level)
//!  ┌▼────────────────────────────────────┴┐
//!  │ Encoder<C>                           │
//!  └┬────────────────────────────────────▲┘
//!   │ Vec<Call>                          │ Vec<Reply>       (lower ISA)
//!
//!   every call returns Result<(), Fault>
//! ```
//!
//! - An [`Encoder`] lowers calls with the layer's gadgets, and answers with
//!   each gadget's readout record.
//! - A [`Decoder`] turns records into results. It may ask for more
//!   information (`Reply::Pending(N)`) or correct live blocks (`Lower::Fix(C)`).
//! - A [`Controller`] answers `Pending(N)`, for example by adding QEC rounds.
//!
//! Stacked, they make a [`QodecLayer`]: calls and results of the upper ISA
//! above, and of the lower ISA below. A runtime chains one per layer of the
//! qodec ([`QodecLayers`]).
//!
//! `N` and `C` are agreed by the neighbors that exchange them. [`Never`] for
//! either means the message is never sent, and the type checker proves it: a
//! decoder that never pends needs no controller, because its `Reply<Never>`
//! is a plain result.
//!
//! # Below the bottom ISA
//!
//! A runtime drives an executor for the bottom ISA. To simulate one, the
//! [`actions`] protocol splits it in two: an adapter that turns bottom calls
//! into the steps of their actions, on numbered qubits ([`ActionOp`]), and
//! an [`ActionExecutor`] that runs them.
//!
//! [lowering-chain]: https://github.com/microsoft/qdk-ec/blob/fabb5bd8b24615caff42163a2db9f14124cae925/qodec/docs/concepts/model.md#the-lowering-chain
// Links to the qodec spec are pinned to the commit that `qodec` 0.2.1 was
// published from (recorded in the crate's `.cargo_vcs_info.json`). Update them
// together with the `qodec` dependency.

pub mod actions;
pub mod executor;
pub mod layer;
pub mod pauli;
pub mod protocol;

pub use actions::{ActionExecutor, ActionOp, Generator, Guard, Qubit, tableau};
pub use executor::{Adapter, Composition, Driver, Executor, FromFn, Runnable, compose, from_fn};
pub use layer::{Blueprint, Chain, Link};
pub use protocol::{
    BasicReadout, Bit, BlockRef, BoxedLayer, Call, Controller, Correction, Decoder, Encoder, Fault,
    FaultKind, Fix, GadgetId, Invocation, LayerBelow, Lower, Never, OwnedParam, QodecLayer,
    QodecLayers, Record, Reply, Status, Step,
};
