use std::num::NonZeroUsize;
use std::task::{Context, Poll, ready};

use serde::{Deserialize, Serialize};

use crate::fakes::{
    FakeForwardingAdapter, FakeGate, FakeGateSet, FakeSimulatorExecutor, FakeTellingExecutor,
    FakeTold, run_script,
};
use crate::prelude::*;
use crate::{
    Adapter, Batch, CallLimits, Capabilities, Executor, InstructionSet, ProtocolError, Replies,
    Seed, ShotId,
};

/// A readout with the device's confidence in it, and whether the qubit
/// had leaked out of its two levels, when the bit means nothing.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
struct FakeSoftBit {
    /// The bit read.
    value: bool,
    /// The device's confidence that `value` is right, from 0 to 1.
    confidence: f32,
    /// Whether the qubit had left its two levels, when `value` means
    /// nothing.
    leaked: bool,
}

/// The confidence the soft simulator gives every bit.
const CONFIDENCE: f32 = 0.97;

/// The gates, read as soft bits.
#[derive(Clone, Serialize, Deserialize)]
struct FakeSoftGateSet(FakeGateSet);

impl InstructionSet for FakeSoftGateSet {
    type Instruction = FakeGate;
    type Readout = FakeSoftBit;
    type Status = ();

    fn name(&self) -> &'static str {
        "soft gates"
    }

    fn fits(&self, receiver: &Self) -> Result<(), String> {
        self.0.fits(&receiver.0)
    }

    fn readouts(&self, gate: &FakeGate) -> usize {
        self.0.readouts(gate)
    }

    fn check(&self, gate: &FakeGate) -> Result<usize, String> {
        self.0.check(gate)
    }
}

/// The simulator's bits, each read with [`CONFIDENCE`]; the qubits of
/// one shot may leak.
struct FakeSoftSimulatorExecutor {
    /// The gates it runs, read as soft bits.
    set: FakeSoftGateSet,
    /// The simulator whose bits it reads.
    hard: FakeSimulatorExecutor,
    /// The shot whose readouts are flagged as leaked, if any.
    leaking: Option<ShotId>,
    /// The bits of the call being run, one shot after another.
    bits: Vec<(ShotId, bool)>,
}

impl FakeSoftSimulatorExecutor {
    /// A simulator whose qubits never leak.
    fn new() -> Self {
        Self {
            set: FakeSoftGateSet(FakeGateSet::all(2)),
            hard: FakeSimulatorExecutor::new(FakeGateSet::all(2)),
            leaking: None,
            bits: Vec::new(),
        }
    }

    /// The same simulator, whose qubits leak in `shot`.
    fn leaking(shot: ShotId) -> Self {
        Self {
            leaking: Some(shot),
            ..Self::new()
        }
    }
}

impl Executor for FakeSoftSimulatorExecutor {
    type Set = FakeSoftGateSet;

    fn accepted_set(&self) -> &FakeSoftGateSet {
        &self.set
    }

    fn capabilities(&self) -> Capabilities {
        self.hard.capabilities()
    }

    fn execute(
        &mut self,
        _: &mut Context<'_>,
        call: &[Batch<'_, FakeSoftGateSet>],
        seed: Seed,
        replies: &mut Replies<FakeSoftGateSet>,
    ) -> Poll<Result<(), ProtocolError>> {
        let mut bits = Vec::new();
        for batch in call {
            for &shot in batch.shots {
                bits.clear();
                self.hard
                    .run_shot(shot, batch.instructions, seed, &mut bits);
                self.bits.extend(bits.iter().map(|&bit| (shot, bit)));
            }
        }
        replies
            .readouts
            .extend(self.bits.drain(..).map(|(shot, value)| FakeSoftBit {
                value,
                confidence: CONFIDENCE,
                leaked: self.leaking == Some(shot),
            }));
        Poll::Ready(Ok(()))
    }

    fn end_shots(&mut self, shots: &[ShotId]) {
        self.hard.end_shots(shots);
    }
}

/// Reads soft bits as plain ones, for a driver of the plain gates: the
/// readout type differs above and below. A bit below its confidence
/// threshold, or of a leaked qubit, has no plain reading, so the call
/// fails, saying why.
struct FakeHardeningAdapter {
    /// The set below, whose plain gates it accepts above.
    soft: FakeSoftGateSet,
    /// The least confidence a bit needs to be read as plain.
    at_least: f32,
    /// The soft reply of the call below.
    soft_replies: Replies<FakeSoftGateSet>,
    /// Whether the call below is pending, its reply partly in
    /// `soft_replies`.
    pending: bool,
}

impl FakeHardeningAdapter {
    /// Reads as plain the bits with at least `at_least` confidence.
    fn new(at_least: f32) -> Self {
        Self {
            soft: FakeSoftGateSet(FakeGateSet::all(2)),
            at_least,
            soft_replies: Replies::default(),
            pending: false,
        }
    }

    /// `bit` as a plain bit, or why it has none.
    fn harden(&self, bit: FakeSoftBit) -> Result<bool, ProtocolError> {
        if bit.leaked {
            Err(ProtocolError::failed(
                "a readout leaked out of its qubit's two levels",
            ))
        } else if bit.confidence < self.at_least {
            Err(ProtocolError::failed(
                "a readout is below the confidence threshold",
            ))
        } else {
            Ok(bit.value)
        }
    }
}

impl Adapter for FakeHardeningAdapter {
    type Above = FakeGateSet;
    type Below = FakeSoftGateSet;

    fn accepted_set(&self, _: &FakeSoftGateSet) -> FakeGateSet {
        self.soft.0.clone()
    }

    fn sent_set(&self, _: &FakeGateSet) -> FakeSoftGateSet {
        self.soft.clone()
    }

    fn adapt(
        &mut self,
        cx: &mut Context<'_>,
        call: &[Batch<'_, FakeGateSet>],
        seed: Seed,
        replies: &mut Replies<FakeGateSet>,
        below: &mut impl Executor<Set = FakeSoftGateSet>,
    ) -> Poll<Result<(), ProtocolError>> {
        let call: Vec<_> = call
            .iter()
            .map(|batch| batch.with(batch.shots, batch.instructions))
            .collect();
        if !self.pending {
            self.soft_replies.clear();
            self.pending = true;
        }
        let ran = ready!(below.execute(cx, &call, seed, &mut self.soft_replies));
        self.pending = false;
        ran?;
        for &bit in &self.soft_replies.readouts {
            replies.readouts.push(self.harden(bit)?);
        }
        replies
            .statuses
            .extend_from_slice(&self.soft_replies.statuses);
        Poll::Ready(Ok(()))
    }
}

/// A driver of plain gates reads a soft device, whose readouts carry a
/// confidence and a leak flag, through a hardening that presents them as
/// plain bits, and an observer written for any set between them. The
/// hardening presents a confident bit of a qubit that did not leak as its
/// value, and fails the call on any other: a threshold above the device's
/// confidence, or a leaking shot, fails the call, naming the hardening and
/// why, so each field reaches the hardening as the device gave it.
#[test]
fn an_adapter_presents_above_readouts_of_another_type_than_it_reads_below() {
    let program = [FakeGate::X(0), FakeGate::Mz(0)];
    let call = [Batch::new(&[ShotId(0), ShotId(1)], &program).checked()];
    for (at_least, device, hardened) in [
        (0.95, FakeSoftSimulatorExecutor::new(), Ok([true, true])),
        (0.98, FakeSoftSimulatorExecutor::new(), Err("confidence")),
        (
            0.95,
            FakeSoftSimulatorExecutor::leaking(ShotId(1)),
            Err("leaked"),
        ),
    ] {
        let below = FakeHardeningAdapter::new(at_least)
            .through(FakeForwardingAdapter::<FakeSoftGateSet>::new("Profiler"))
            .on(device)
            .expect("the hardening presents plain bits");
        let readouts = run_script(below, None, async |below| {
            Ok(below.readouts_of(&call).await?.to_vec())
        });
        match (readouts, hardened) {
            (Ok(readouts), Ok(hardened)) => assert_eq!(readouts, hardened, "at least {at_least}"),
            (Err(error), Err(why)) => assert!(
                error.part == "FakeHardeningAdapter" && error.message.contains(why),
                "at least {at_least}: {error}"
            ),
            (readouts, _) => panic!("at least {at_least}: {readouts:?}"),
        }
    }
}

/// An adapter that keeps no shot's state, such as a profiler, does not
/// override `end_shots`: the shots it is told to end are ended below, as
/// they were given.
#[test]
fn by_default_an_adapter_ends_its_shots_below() {
    let told = FakeTold::default();
    let mut below = simulator_telling(&told);

    profiler().end_shots(&[ShotId(0), ShotId(2)], &mut below);

    assert_eq!(
        *told.lock().expect("no test thread panicked"),
        ["Executor end 0 2"]
    );
}

/// An adapter whose calls below hold no more shots than the call it runs,
/// such as the hardening, which translates each call whole, does not
/// override `offered_limits`: it offers above the limit below, and no
/// limit when below offers none.
#[test]
fn by_default_an_adapter_offers_the_limit_below() {
    let hardening = FakeHardeningAdapter::new(0.95);
    for max_shots_per_call in [NonZeroUsize::new(2), None] {
        let below = CallLimits { max_shots_per_call };

        assert_eq!(hardening.offered_limits(below), below);
    }
}

/// An adapter that holds nothing until its run ends, such as a profiler,
/// does not override `finish`: its finish tells the executor below
/// nothing, since the composition holding it finishes that executor
/// itself.
#[test]
fn by_default_an_adapter_finish_tells_below_nothing() {
    let told = FakeTold::default();
    let mut below = simulator_telling(&told);

    profiler().finish(&mut below);

    assert!(told.lock().expect("no test thread panicked").is_empty());
}

/// A profiler that forwards the gates it receives.
fn profiler() -> FakeForwardingAdapter<FakeGateSet> {
    FakeForwardingAdapter::new("Profiler")
}

/// A two-qubit simulator that tells `told` what it is told.
fn simulator_telling(told: &FakeTold) -> FakeTellingExecutor<FakeSimulatorExecutor> {
    FakeTellingExecutor::new(FakeSimulatorExecutor::new(FakeGateSet::all(2)), told)
}
