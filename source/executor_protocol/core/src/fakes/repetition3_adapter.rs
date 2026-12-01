//! A translating adapter: a repetition code, three physical qubits for
//! each logical one.
//!
//! It stands for an error-correction layer, which sends below another set
//! than it accepts above. The qubits it accepts depend on those below, so
//! the compositions' and the contract's tests use it where an adapter's
//! two sets matter:
//! - an adapter accepting more than it can send below is refused, naming
//!   it and the law;
//! - two translations compose, and every grouping of them records what
//!   the parts composed one by one record;
//! - the composition-time checks report each translation's joins.

use std::task::{Context, Poll, ready};

use crate::{Adapter, Batch, Executor, ProtocolError, Replies, Seed};

use super::FakeGateSet;

/// How many physical qubits hold each logical one.
const COPIES: u32 = 3;

/// A translating adapter: each logical qubit as three physical ones, each
/// gate sent to the three, each readout the majority of the three.
pub struct FakeRepetition3Adapter {
    /// The set it accepts, at most.
    logical: FakeGateSet,
    /// Whether it accepts `logical` whatever the set below holds, so that
    /// it may accept more than it can send below.
    overclaims: bool,
    /// The physical reply of the call below, kept across its `Pending`s.
    physical: Replies<FakeGateSet>,
    /// Whether a call below is pending, its physical reply partly in.
    pending: bool,
}

impl FakeRepetition3Adapter {
    /// Encodes `logical_qubits` qubits into three times as many.
    pub fn new(logical_qubits: u32) -> Self {
        Self {
            logical: FakeGateSet::all(logical_qubits),
            overclaims: false,
            physical: Replies::default(),
            pending: false,
        }
    }

    /// Encodes `logical_qubits` qubits, and accepts them whatever the set
    /// below holds: an adapter that breaks law L1, "an adapter accepts only
    /// what it can send below" ([`Adapter::accepted_set`]), when the set
    /// below holds fewer than three times as many. Named
    /// `"OverclaimingRepetition3"`, to tell it from a correct one.
    pub fn overclaiming(logical_qubits: u32) -> Self {
        Self {
            overclaims: true,
            ..Self::new(logical_qubits)
        }
    }
}

impl Adapter for FakeRepetition3Adapter {
    type Above = FakeGateSet;
    type Below = FakeGateSet;

    /// Its own qubits and gates, but no more qubits than a third of those
    /// below, and only the gates below accepts: it accepts only what it can
    /// send below. An overclaiming one accepts all its own.
    fn accepted_set(&self, below: &FakeGateSet) -> FakeGateSet {
        if self.overclaims {
            return self.logical.clone();
        }
        FakeGateSet {
            name: self.logical.name.clone(),
            qubits: self.logical.qubits.min(below.qubits / COPIES),
            kinds: (self.logical.kinds.iter())
                .filter(|kind| below.kinds.contains(kind))
                .copied()
                .collect(),
        }
    }

    fn sent_set(&self, received: &FakeGateSet) -> FakeGateSet {
        FakeGateSet {
            qubits: received.qubits * COPIES,
            ..received.clone()
        }
    }

    fn adapt(
        &mut self,
        cx: &mut Context<'_>,
        call: &[Batch<'_, FakeGateSet>],
        seed: Seed,
        replies: &mut Replies<FakeGateSet>,
        below: &mut impl Executor<Set = FakeGateSet>,
    ) -> Poll<Result<(), ProtocolError>> {
        let mut physical = Vec::new();
        let mut ranges = Vec::with_capacity(call.len());
        for batch in call {
            let start = physical.len();
            for gate in batch.instructions {
                physical.extend(
                    (0..COPIES).map(|copy| gate.on_qubits(|logical| COPIES * logical + copy)),
                );
            }
            ranges.push(start..physical.len());
        }
        let lowered: Vec<Batch<'_, FakeGateSet>> = call
            .iter()
            .zip(ranges)
            .map(|(batch, range)| batch.with(batch.shots, &physical[range]))
            .collect();
        if !self.pending {
            self.physical.clear();
            self.pending = true;
        }
        let result = ready!(below.execute(cx, &lowered, seed, &mut self.physical));
        self.pending = false;
        result?;
        let (copies, remainder) = self.physical.readouts.as_chunks::<3>();
        if !remainder.is_empty() {
            return Poll::Ready(Err(ProtocolError::failed("a readout lacks its copies")));
        }
        replies.readouts.extend(
            copies
                .iter()
                .map(|copies| copies.iter().filter(|&&one| one).count() >= 2),
        );
        Poll::Ready(Ok(()))
    }

    /// Forgets a call left pending and the part of its physical reply
    /// already in, so that a next run starts with none. The composition
    /// holding it finishes the executor below.
    fn finish(&mut self, _: &mut impl Executor<Set = FakeGateSet>) {
        self.pending = false;
        self.physical.clear();
    }

    fn name(&self) -> &str {
        if self.overclaims {
            "OverclaimingRepetition3"
        } else {
            crate::default_name::of::<Self>()
        }
    }
}
