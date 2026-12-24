// Copyright (c) Microsoft Corporation.
// Licensed under the MIT License.

#![deny(missing_docs)]

//! Mix-and-match pieces, plan assembly, and ready-made designs for the qodec
//! runtime:
//!
//! - **Pieces**: [`GadgetEncoder<C>`], [`Passive<D>`], [`FrameDecoder`],
//!   [`UntilReady`], [`TypeChecker<E>`], [`Resolver`], [`Runtime`] and
//!   [`ActionTranslator`]. Each piece's `…Plan` is its [`Blueprint`], planned
//!   once from a [`LayerModel`] (or [`Isa`]) and instantiated per shot.
//! - **Assembly**: a [`Design`] chooses how each layer of a [`QodecModel`] is
//!   assembled, and a [`QodecPlan`] holds their blueprints and builds fresh
//!   layers per shot.
//! - **Recipes**: [`FrameDecoding`] (the reference [`Design`]), [`Compiler`]
//!   (ahead-of-time lowering without decoders), and [`runtime()`] (a fresh
//!   [`Runtime`] over a plan's layers).
//!
//! This crate re-exports [`qodec_runtime_model`], and through it
//! [`qodec_runtime_interface`].

pub mod action_translator;
pub mod compiler;
pub mod design;
pub mod encoder;
pub mod frame_decoder;
pub mod frame_decoding;
pub mod passive;
pub mod plan;
pub mod resolver;
pub mod runtime;
pub mod type_checker;
pub mod until_ready;

pub use qodec_runtime_model::*;

pub use action_translator::ActionTranslator;
pub use compiler::{Compiler, CompilerPlan};
pub use design::{Design, LayerBlueprint};
pub use encoder::{
    EncoderProgram, Fixes, GadgetCall, GadgetEncoder, GadgetEncoderPlan, GadgetProgram, LiveBlock,
    LogicalOps, Lowering, OutputEncoding, PlannedFix, check_pauli_corrections,
};
pub use frame_decoder::{CodeShape, FrameDecoder, FrameDecoderPlan, FrameGadget, Transport};
pub use frame_decoding::FrameDecoding;
pub use passive::{BodySelect, Decode, Passive, RecordLayout};
pub use plan::{AtLayer, QodecPlan};
pub use resolver::{Resolver, ResolverFixes};
pub use runtime::{BatchExecutor, QodecRuntime, QodecRuntimeError, Runtime};
pub use type_checker::TypeChecker;
pub use until_ready::{Rounds, UntilReady, UntilReadyPlan};

/// One shot of `plan`: its layers, fresh, on a [`Runtime`] over `executor`,
/// which runs the bottom ISA. Pass `&mut executor` to reuse one executor
/// across shots.
pub fn runtime<'a, B, E>(plan: &QodecPlan, executor: B) -> QodecRuntime<'a, E>
where
    B: BatchExecutor<E> + 'a,
{
    Runtime::new(
        plan.instantiate(),
        Box::new(executor),
        plan.top(),
        plan.bottom(),
    )
}

// Plans and the model they come from are shared by shots on many threads.
const _: () = {
    const fn shareable<T: Send + Sync>() {}
    shareable::<QodecModel>();
    shareable::<QodecPlan>();
    shareable::<CompilerPlan>();
    shareable::<GadgetEncoderPlan<Never>>();
    shareable::<GadgetEncoderPlan<Correction>>();
    shareable::<FrameDecoderPlan>();
    shareable::<UntilReadyPlan>();
};
