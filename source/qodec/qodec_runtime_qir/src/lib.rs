// Copyright (c) Microsoft Corporation.
// Licensed under the MIT License.

#![deny(missing_docs)]

//! Runs Adaptive Profile QIR programs on a qodec runtime.
//!
//! A program is interpreted by `qdk_simulators`' bytecode interpreter. Each
//! call of an instruction by name (a [`CallSite`]) becomes a call of the
//! qodec's top ISA, which the qodec's layers lower to its bottom ISA, and an
//! action simulator runs:
//!
//! ```text
//!  bytecode interpreter ── instruction calls ──▶ QodecSink   (program qubits = top blocks)
//!                                                   │ Vec<Call>        top ISA
//!                                                ┌──▼──────────────────────────┐
//!                                                │ Runtime: the qodec's layers │
//!                                                └──┬──────────────────────────┘
//!                                                   │ Vec<Call>        bottom ISA
//!                                                ActionTranslator ─▶ action simulator
//! ```
//!
//! A shot fails, without stopping the run, when a result can't be trusted:
//! a flag the program doesn't receive is raised, or a decoder finds
//! contradictory or missing evidence ([`FailureKind`]). A [`ShotPolicy`]
//! decides what happens then. Any other error stops the run.

mod frames;
mod resolve;
mod sink;
mod trace;

#[cfg(test)]
mod tests;

pub use frames::{FrameDecoding, correcting_encoder, with_frame_instructions};
pub use trace::{GadgetTrace, Trace, TraceError, TraceEvent, trace, trace_gadget};

use qdk_simulators::{
    OutputRecord,
    action_simulators::GateActionSimulator,
    bytecode::{AdaptiveProgram, runtime::run_shot},
    cpu_full_state_simulator::FullStateSimulator,
    noise_config::NoiseConfig,
    stabilizer_simulator::StabilizerSimulator,
};
use qodec_runtime_recipes::{
    ActionBackend, ActionTranslator, Design, Isa, QodecModel, QodecPlan, Resources, Stack,
    StepAction, action::action_extent, runtime,
};
use rand::{RngExt as _, SeedableRng as _, rngs::StdRng};
use rayon::prelude::*;
use resolve::Implicit;
use sink::QodecSink;
use std::{fmt, sync::Arc};

/// The kind of one argument of a [`CallSite`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ArgKind {
    /// A program qubit: a block operand.
    Qubit,
    /// A result that receives one of the call's outcomes or flags.
    Result,
    /// A Boolean parameter value.
    Bool,
    /// An integer parameter value.
    Int,
    /// A floating-point parameter value.
    Double,
}

/// A place in a program that calls a top-ISA instruction by name.
///
/// Its qubits bind the instruction's block operands in order, its other
/// values its parameters in order, and its results receive the instruction's
/// outcomes, then its flags if [`Self::receives_flags`].
#[derive(Clone, Debug)]
pub struct CallSite {
    /// The instruction's mnemonic.
    pub mnemonic: String,
    /// The kind of each argument, in order.
    pub arguments: Vec<ArgKind>,
    /// Whether the call receives the instruction's flags. If not, no one can
    /// act on a raised flag, so it fails the shot.
    pub receives_flags: bool,
}

/// The simulator at the bottom of the qodec. Either runs each bottom
/// instruction's action as QIR gates, which sample the run's noise.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SimulatorKind {
    /// A stabilizer simulator, which keeps non-Clifford rotations as
    /// branches.
    Stabilizer,
    /// A CPU state-vector simulator.
    FullState,
}

/// What a run does with a shot that fails.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ShotPolicy {
    /// Leaves it out of the results.
    Discard,
    /// Stops the run.
    Raise,
    /// Runs it again, at most this many more times, then stops the run.
    Retry(u32),
}

/// Why a shot failed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FailureKind {
    /// A raised flag, which no one receives or a `select` hint rules out.
    Rejected,
    /// A readout that could not be determined.
    Unresolved,
    /// Parity evidence that contradicts itself.
    Inconsistent,
}

/// How a shot ended without results.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Failure {
    /// The shot failed; the run may go on.
    Shot(FailureKind, String),
    /// The program or the qodec can't run.
    Execution(String),
}

/// An error that stops a run.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RunError {
    /// A shot failed, and the [`ShotPolicy`] stops the run.
    Shot {
        /// The shot, from 0.
        shot: usize,
        /// How many times it ran.
        attempts: usize,
        /// Why it failed the last time.
        kind: FailureKind,
        /// What happened.
        message: String,
    },
    /// The program or the qodec can't run.
    Execution(String),
}

impl fmt::Display for RunError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            RunError::Shot {
                shot,
                attempts,
                message,
                ..
            } => {
                write!(f, "{message} (shot {}", shot + 1)?;
                if *attempts > 1 {
                    write!(f, ", after {attempts} attempts")?;
                }
                write!(f, ")")
            }
            RunError::Execution(message) => f.write_str(message),
        }
    }
}

impl std::error::Error for RunError {}

/// A call site, resolved against the top ISA.
struct Site {
    instruction: usize,
    arguments: Vec<ArgKind>,
    receives_flags: bool,
}

/// What every shot of a run shares.
pub(crate) struct Prepared {
    plan: QodecPlan,
    top: Arc<Isa>,
    sites: Vec<Site>,
    implicit: Implicit,
    /// Per top instruction: whether a call of it updates the Pauli frame,
    /// so it samples no noise.
    frames: Vec<bool>,
    simulator: SimulatorKind,
    noise: NoiseConfig<f64, f64>,
    /// The qubits the simulator needs.
    capacity: usize,
}

/// A program, ready to run on a qodec.
pub struct Runner<'p> {
    program: &'p AdaptiveProgram<u64>,
    prepared: Prepared,
    parallel: bool,
}

impl<'p> Runner<'p> {
    /// Prepares `program`, whose instruction calls are `sites`, to run on
    /// `model` with each layer assembled by `design`, on `simulator` with
    /// `noise`.
    ///
    /// The design plans the model with frame instructions (see
    /// [`with_frame_instructions`]), and its encoders must apply Paulis with
    /// them, as [`FrameDecoding`] and [`correcting_encoder`] do.
    pub fn new(
        model: &QodecModel,
        design: &dyn Design,
        program: &'p AdaptiveProgram<u64>,
        sites: Vec<CallSite>,
        simulator: SimulatorKind,
        noise: NoiseConfig<f64, f64>,
    ) -> Result<Self, RunError> {
        let model = &with_frame_instructions(model);
        let plan = QodecPlan::new(model, design).map_err(|e| RunError::Execution(e.0))?;
        let top = Arc::clone(&model.top);
        let sites = sites
            .into_iter()
            .map(|site| resolve_site(&top, site))
            .collect::<Result<_, _>>()?;
        let capacity = capacity(model, program.num_qubits as usize)?;
        let frames = top
            .instructions
            .iter()
            .enumerate()
            .map(|(id, sig)| {
                // A Pauli without a gadget is the code's logical operator.
                let logical = model.layers.first().is_some_and(|layer| {
                    layer.gadget_of[id].is_none()
                        && !sig.action.is_empty()
                        && sig.action.iter().all(|step| {
                            !step.guarded() && matches!(step.action, StepAction::Pauli(_))
                        })
                });
                logical || frames::is_frame(sig)
            })
            .collect();
        Ok(Self {
            program,
            prepared: Prepared {
                implicit: Implicit::find(&top),
                plan,
                top,
                sites,
                frames,
                simulator,
                noise,
                capacity,
            },
            parallel: true,
        })
    }

    /// Runs the shots one after the other, in order, on the calling thread,
    /// rather than in parallel. A design whose layers share state across
    /// shots, such as the seeds they draw, then behaves the same every run.
    #[must_use]
    pub fn sequential(mut self) -> Self {
        self.parallel = false;
        self
    }

    /// Runs `shots` shots, seeded by `seed` or at random. Returns each
    /// kept shot's output records, in shot order.
    pub fn run(
        &self,
        shots: usize,
        seed: Option<u64>,
        policy: ShotPolicy,
    ) -> Result<Vec<Vec<OutputRecord>>, RunError> {
        let mut rng =
            seed.map_or_else(|| StdRng::from_rng(&mut rand::rng()), StdRng::seed_from_u64);
        let seeds: Vec<u64> = (0..shots).map(|_| rng.random()).collect();
        let run = |(shot, &seed): (usize, &u64)| self.run_with_policy(shot, seed, policy);
        let mut kept = Vec::with_capacity(shots);
        if self.parallel {
            let shots: Vec<_> = seeds.par_iter().enumerate().map(run).collect();
            for shot in shots {
                kept.extend(shot?);
            }
        } else {
            // A failure that stops the run stops it before the next shot.
            for shot in seeds.iter().enumerate() {
                kept.extend(run(shot)?);
            }
        }
        Ok(kept)
    }

    fn run_with_policy(
        &self,
        shot: usize,
        seed: u64,
        policy: ShotPolicy,
    ) -> Result<Option<Vec<OutputRecord>>, RunError> {
        let retries = match policy {
            ShotPolicy::Retry(retries) => retries as usize,
            ShotPolicy::Discard | ShotPolicy::Raise => 0,
        };
        let mut attempt_seeds = StdRng::seed_from_u64(seed);
        for attempt in 0..=retries {
            match self.run_shot(attempt_seeds.random()) {
                Ok(records) => return Ok(Some(records)),
                Err(Failure::Execution(message)) => return Err(RunError::Execution(message)),
                Err(Failure::Shot(kind, message)) => {
                    if policy == ShotPolicy::Discard {
                        return Ok(None);
                    }
                    if attempt == retries {
                        return Err(RunError::Shot {
                            shot,
                            attempts: attempt + 1,
                            kind,
                            message,
                        });
                    }
                }
            }
        }
        unreachable!("the last attempt returns")
    }

    fn run_shot(&self, seed: u64) -> Result<Vec<OutputRecord>, Failure> {
        let prepared = &self.prepared;
        #[allow(clippy::cast_possible_truncation)]
        let seed = seed as u32;
        let (capacity, noise) = (prepared.capacity, &prepared.noise);
        let engine: Box<dyn ActionBackend> = match prepared.simulator {
            SimulatorKind::Stabilizer => Box::new(GateActionSimulator::<StabilizerSimulator>::new(
                capacity, seed, noise,
            )),
            SimulatorKind::FullState => Box::new(GateActionSimulator::<FullStateSimulator>::new(
                capacity, seed, noise,
            )),
        };
        let bottom = Stack::new(
            ActionTranslator::new(prepared.plan.bottom()).allocating_on_use(),
            engine,
        );
        let mut sink = QodecSink::new(
            prepared,
            runtime(&prepared.plan, bottom),
            self.program.num_qubits as usize,
            self.program.num_results as usize,
        );
        let records = run_shot(self.program, &mut sink);
        match sink.failure {
            Some(failure) => Err(failure),
            None => Ok(records),
        }
    }
}

fn resolve_site(top: &Isa, site: CallSite) -> Result<Site, RunError> {
    let instruction = top
        .instructions
        .iter()
        .position(|i| i.mnemonic == site.mnemonic)
        .ok_or_else(|| {
            RunError::Execution(format!(
                "QIR call `{}` requires an instruction of that name in the qodec's top instruction set",
                site.mnemonic
            ))
        })?;
    Ok(Site {
        instruction,
        arguments: site.arguments,
        receives_flags: site.receives_flags,
    })
}

/// The qubits a simulator needs to run `qubits` program qubits: the bottom
/// blocks every layer needs, and room for the qubits that one bottom call
/// allocates before it releases others.
fn capacity(model: &QodecModel, qubits: usize) -> Result<usize, RunError> {
    let resources = model
        .required_resources(Resources::qubits(qubits))
        .map_err(|e| RunError::Execution(e.0))?;
    let bottom = &model.bottom;
    let needed = resources.last().map_or(0, |r| {
        let blocks: usize = r
            .blocks
            .iter()
            .map(|(name, count)| count * bottom.types.cap(name).unwrap_or(0))
            .sum();
        let only = bottom.types.only().map_or(1, |t| bottom.types.caps[t]);
        blocks + r.qubits * only
    });
    let width = |operands: &[qodec_runtime_recipes::Operand]| -> usize {
        operands.iter().map(|o| bottom.types.caps[o.block]).sum()
    };
    let per_call = bottom
        .instructions
        .iter()
        .map(|sig| {
            let boundary = width(&sig.inputs).max(width(&sig.outputs));
            boundary.max(action_extent(&sig.action))
        })
        .max()
        .unwrap_or(0);
    Ok(needed + per_call)
}
