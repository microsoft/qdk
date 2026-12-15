// Copyright (c) Microsoft Corporation.
// Licensed under the MIT License.

//! A qodec design whose decoders are Python `DecoderSession`s, as
//! `qdk.simulation.decoders` defines them.
//!
//! Each encoded layer is a [`PythonDecoder`] over the layer's gadget encoder,
//! which accepts corrections:
//!
//! ```text
//!   │ Vec<Call>                        ▲ Result<Vec<Reply>, Fault>
//!  ┌▼──────────────────────────────────┴┐
//!  │ PythonDecoder   one call at a time  │ ⇄ session.before(invocation)
//!  │                                     │ ⇄ session.decode(invocation, readouts)
//!  └┬──────────────────────────────────▲┘
//!   │ Vec<Lower<Correction>>           │ Result<Vec<Record>, Fault>
//!  ┌▼──────────────────────────────────┴┐
//!  │ GadgetEncoder<Correction>           │
//!  └─────────────────────────────────────┘
//! ```
//!
//! A session's `before` and `decode` are generators that yield corrections
//! and return the call's `Decoded` readouts. Each correction is applied below
//! before the generator goes on; a Pauli correction resolves through the
//! encoder's noiseless frame instructions. The exceptions a session raises for
//! a failed shot (`ExecutionRejected`, `ExecutionUnresolved` and
//! `InconsistentParity`) fail the shot; any other is an error.

use pyo3::{
    IntoPyObjectExt,
    exceptions::PyStopIteration,
    prelude::*,
    types::{PyDict, PyList, PyTuple},
};
use qodec_runtime::{
    Adapter, BasicReadout, BlockRef, Blueprint, Call, Correction, Design, Executor, Fault,
    FaultKind, GadgetEncoderPlan, GadgetId, Invocation, LayerBlueprint, LayerModel, Lower,
    OwnedParam, PlanError, Record, RecordLayout, Reply, Status, Step, compose,
    pauli::{Pauli, PauliOp},
    select::{accepts, recoverable},
};
use rustc_hash::FxHashMap;
use std::{
    collections::BTreeMap,
    sync::{
        Arc, Mutex, PoisonError,
        atomic::{AtomicU64, Ordering},
    },
};

/// The Python classes a session's messages are made of, and the exceptions
/// that fail a shot.
pub(crate) struct Classes {
    block_reference: Py<PyAny>,
    invocation: Py<PyAny>,
    instruction_call: Py<PyAny>,
    readout_table: Py<PyAny>,
    batch_unsupported: Py<PyAny>,
    rejected: Py<PyAny>,
    unresolved: Py<PyAny>,
    inconsistent: Py<PyAny>,
    /// The first exception a decoder raised that doesn't fail a shot, to
    /// raise again when it stops the run.
    raised: Mutex<Option<PyErr>>,
}

impl Classes {
    pub(crate) fn import(py: Python<'_>) -> PyResult<Self> {
        let protocols = py.import("qdk.simulation._qodec.protocols")?;
        let equations = py.import("qdk.simulation._qodec.readout_equations")?;
        let instructions = py.import("qodec.instructions")?;
        Ok(Self {
            block_reference: protocols.getattr("BlockReference")?.unbind(),
            invocation: protocols.getattr("Invocation")?.unbind(),
            instruction_call: instructions.getattr("InstructionCall")?.unbind(),
            readout_table: protocols.getattr("ReadoutTable")?.unbind(),
            batch_unsupported: protocols.getattr("BatchUnsupported")?.unbind(),
            rejected: protocols.getattr("ExecutionRejected")?.unbind(),
            unresolved: protocols.getattr("ExecutionUnresolved")?.unbind(),
            inconsistent: equations.getattr("InconsistentParity")?.unbind(),
            raised: Mutex::new(None),
        })
    }

    /// Keeps `error` if it is the first exception a decoder raised that
    /// doesn't fail a shot.
    fn keep(&self, py: Python<'_>, error: &PyErr) {
        let mut raised = self.raised.lock().unwrap_or_else(PoisonError::into_inner);
        if raised.is_none() {
            *raised = Some(error.clone_ref(py));
        }
    }
}

/// What a gadget invocation is, as far as its decoding goes: the same at the
/// same point of two shots, it decodes the same way.
#[derive(Clone, Debug, PartialEq)]
struct Key {
    gadget: GadgetId,
    operands: Vec<u64>,
    args: BTreeMap<String, OwnedParam>,
    records: usize,
}

impl Key {
    fn of(invocation: &Invocation, records: usize) -> Self {
        Self {
            gadget: invocation.gadget,
            operands: invocation.operands.clone(),
            args: invocation.args.clone(),
            records,
        }
    }
}

/// How the invocation at one point of every shot decodes, for a factory
/// whose sessions can be prepared for a batch (`BatchDecoderFactory`).
#[derive(Clone)]
enum Entry {
    /// An invocation with no circuit records. Its decoding is the same in
    /// every shot: these corrections, then these readouts.
    Fixed(Key, Arc<Vec<Correction>>, Decoded),
    /// A terminal invocation, whose readouts depend on its records alone:
    /// the table's entry for them, indexed by the little-endian record bits.
    Table(Key, Arc<Vec<Result<Vec<Option<bool>>, Fault>>>),
    /// A release call (without an invocation) that ended these blocks.
    Release(Vec<BlockRef>),
    /// Any other invocation: each shot's session decodes it.
    Shot(Key),
}

impl Entry {
    fn key(&self) -> Option<&Key> {
        match self {
            Entry::Fixed(key, ..) | Entry::Table(key, _) | Entry::Shot(key) => Some(key),
            Entry::Release(_) => None,
        }
    }
}

/// The decodings that every shot shares, learned in order by the shots that
/// reach them first, with one session prepared for the batch.
struct Batch {
    session: Py<PyAny>,
    discarded: bool,
    entries: Mutex<Vec<Entry>>,
}

impl Drop for Batch {
    fn drop(&mut self) {
        Python::attach(|py| {
            let _ = self.session.bind(py).call_method0("close");
        });
    }
}

/// What a shot skipped on its session while it shared decodings, to replay
/// if it needs the session after all.
enum Skipped {
    Decode(Invocation, Vec<Option<bool>>),
    Discard(Vec<BlockRef>),
}

/// Draws a fresh seed for each shot's sessions. Shots that draw in the same
/// order draw the same seeds, so a run whose shots run in order is
/// reproducible.
struct Seeds {
    base: u64,
    drawn: AtomicU64,
}

impl Seeds {
    fn next(&self) -> u64 {
        // SplitMix64, so consecutive seeds are unrelated.
        let n = self.drawn.fetch_add(1, Ordering::Relaxed);
        let mut z = self
            .base
            .wrapping_add(n.wrapping_add(1).wrapping_mul(0x9E37_79B9_7F4A_7C15));
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }
}

/// A Python `qodec.Layer`, and the `DecoderFactory` prepared from it.
type PreparedLayer = (Arc<Py<PyAny>>, Arc<Py<PyAny>>);

/// The design of a qodec whose encoded layers, top first, each decode with
/// a Python `DecoderFactory`, prepared from the Python `qodec.Layer` beside
/// it.
pub struct PythonDesign {
    layers: Vec<PreparedLayer>,
    seeds: Arc<Seeds>,
    classes: Arc<Classes>,
}

impl PythonDesign {
    /// A design that decodes layer `k` with `layers[k]`: a Python layer and
    /// the decoder factory prepared from it. Sessions are seeded from `seed`.
    pub fn new(py: Python<'_>, layers: Vec<(Py<PyAny>, Py<PyAny>)>, seed: u64) -> PyResult<Self> {
        Ok(Self {
            layers: layers
                .into_iter()
                .map(|(layer, factory)| (Arc::new(layer), Arc::new(factory)))
                .collect(),
            seeds: Arc::new(Seeds {
                base: seed,
                drawn: AtomicU64::new(0),
            }),
            classes: Arc::new(Classes::import(py)?),
        })
    }

    /// The first exception a decoder raised that doesn't fail a shot, if
    /// any: the error that stopped the run.
    pub fn take_raised(&self) -> Option<PyErr> {
        self.classes
            .raised
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .take()
    }
}

impl Design for PythonDesign {
    fn layer(
        &self,
        index: usize,
        layer: &Arc<LayerModel>,
    ) -> Result<Box<dyn LayerBlueprint>, PlanError> {
        let (py_layer, factory) = self
            .layers
            .get(index)
            .ok_or_else(|| PlanError(format!("no decoder is prepared for layer {index}")))?;
        // Shots share decodings only under the contract of a factory that
        // prepares sessions for a batch, and only if they need no `before`.
        let batch = Python::attach(|py| -> Result<Option<Arc<Batch>>, PlanError> {
            let factory = factory.bind(py);
            if !factory.hasattr("prepare_batch").unwrap_or(false) {
                return Ok(None);
            }
            let session = match factory.call_method0("prepare_batch") {
                Ok(session) => session,
                Err(e) if e.is_instance(py, self.classes.batch_unsupported.bind(py)) => {
                    return Ok(None);
                }
                Err(e) => {
                    self.classes.keep(py, &e);
                    return Err(PlanError(format!(
                        "the decoder factory failed to prepare a batch: {}",
                        describe(py, &e)
                    )));
                }
            };
            if session.hasattr("before").unwrap_or(true) {
                let _ = session.call_method0("close");
                return Ok(None);
            }
            let discarded = session.hasattr("discarded").unwrap_or(false);
            Ok(Some(Arc::new(Batch {
                session: session.unbind(),
                discarded,
                entries: Mutex::default(),
            })))
        })?;
        let decoder = PythonDecoderPlan {
            model: Arc::clone(layer),
            layout: Arc::new(RecordLayout::plan(layer)),
            layer: Arc::clone(py_layer),
            factory: Arc::clone(factory),
            seeds: Arc::clone(&self.seeds),
            classes: Arc::clone(&self.classes),
            batch,
        };
        Ok(Box::new(compose(
            decoder,
            GadgetEncoderPlan::<Correction>::plan(layer)?,
        )))
    }
}

/// The blueprint of a [`PythonDecoder`].
struct PythonDecoderPlan {
    model: Arc<LayerModel>,
    layout: Arc<RecordLayout>,
    layer: Arc<Py<PyAny>>,
    factory: Arc<Py<PyAny>>,
    seeds: Arc<Seeds>,
    classes: Arc<Classes>,
    batch: Option<Arc<Batch>>,
}

impl Blueprint for PythonDecoderPlan {
    type Instance = PythonDecoder;

    fn instantiate(&self) -> PythonDecoder {
        PythonDecoder {
            model: Arc::clone(&self.model),
            layout: Arc::clone(&self.layout),
            layer: Arc::clone(&self.layer),
            classes: Arc::clone(&self.classes),
            factory: Arc::clone(&self.factory),
            // Drawn now, so the shot's seed doesn't depend on whether it
            // needs its session.
            session: SessionState::Pending(self.seeds.next()),
            batch: self.batch.clone(),
            position: 0,
            skipped: Vec::new(),
            live: FxHashMap::default(),
            generations: FxHashMap::default(),
            invocations: 0,
            status: Status::default(),
            records: Vec::new(),
        }
    }
}

/// A shot's Python decoder session, and which optional methods it has.
struct Session {
    object: Py<PyAny>,
    before: bool,
    discarded: bool,
}

/// A shot's session, made when the shot first needs it.
enum SessionState {
    /// Not made yet: the factory will make it with this seed.
    Pending(u64),
    Ready(Session),
    /// Why the factory failed to make it.
    Failed(String),
}

/// A decoder that hands each gadget invocation to a Python session.
pub struct PythonDecoder {
    model: Arc<LayerModel>,
    layout: Arc<RecordLayout>,
    layer: Arc<Py<PyAny>>,
    classes: Arc<Classes>,
    factory: Arc<Py<PyAny>>,
    session: SessionState,
    /// The decodings shared with other shots, while this shot follows them.
    batch: Option<Arc<Batch>>,
    /// The shot's invocations so far, as positions in the shared decodings.
    position: usize,
    /// What the shot's session missed while the shot shared decodings.
    skipped: Vec<Skipped>,
    /// Live upper blocks, as the encoder bound them.
    live: FxHashMap<u64, BlockRef>,
    /// The last generation of each upper label.
    generations: FxHashMap<u64, u64>,
    /// Gadget invocations so far.
    invocations: u64,
    /// Recoverable conditions raised so far: they stick for the rest of the
    /// shot, as for any passive decoder.
    status: Status,
    /// The record of the call being run, reused across calls.
    records: Vec<Record>,
}

impl Drop for PythonDecoder {
    fn drop(&mut self) {
        if let SessionState::Ready(session) = &self.session {
            Python::attach(|py| {
                let _ = session.object.bind(py).call_method0("close");
            });
        }
    }
}

type Below<'a> = dyn Executor<Input = Vec<Lower<Correction>>, Output = Vec<Record>, ReturnTy = Result<(), Fault>>
    + 'a;

/// Applies a correction below. Corrections have no records.
fn apply(below: &mut Below<'_>, fix: Correction) -> Result<(), Fault> {
    below.execute(vec![Lower::Fix(fix)], &mut Vec::new())
}

/// A call's decoded outcomes and flags.
type Decoded = (Vec<Option<bool>>, Vec<Option<bool>>);

impl Adapter for PythonDecoder {
    type Input = Vec<Call>;
    type Output = Vec<Reply>;
    type ReturnTy = Result<(), Fault>;
    type BelowInput = Vec<Lower<Correction>>;
    type BelowOutput = Vec<Record>;
    type BelowReturnTy = Result<(), Fault>;

    fn adapt(
        &mut self,
        calls: Vec<Call>,
        replies: &mut Vec<Reply>,
        below: &mut Below<'_>,
    ) -> Result<(), Fault> {
        Python::attach(|py| {
            for call in calls {
                replies.extend(self.run(py, call, below)?);
            }
            Ok(())
        })
    }
}

impl PythonDecoder {
    /// The shot's session, made on first use.
    fn session<'py>(&mut self, py: Python<'py>) -> Result<(Bound<'py, PyAny>, bool, bool), Fault> {
        if let SessionState::Pending(seed) = self.session {
            self.session = match self.factory.bind(py).call1((seed,)) {
                Ok(session) => {
                    let has = |name| session.hasattr(name).unwrap_or(false);
                    SessionState::Ready(Session {
                        before: has("before"),
                        discarded: has("discarded"),
                        object: session.unbind(),
                    })
                }
                Err(e) => {
                    self.classes.keep(py, &e);
                    SessionState::Failed(describe(py, &e))
                }
            };
        }
        match &self.session {
            SessionState::Ready(s) => Ok((s.object.bind(py).clone(), s.before, s.discarded)),
            SessionState::Failed(e) => Err(Fault::protocol(format!(
                "the decoder factory failed to make a session: {e}"
            ))),
            SessionState::Pending(_) => unreachable!("the session was just made"),
        }
    }

    /// Runs one call: its gadget invocation below, between the session's
    /// `before` and `decode`. Returns its result if it has one.
    fn run(
        &mut self,
        py: Python<'_>,
        call: Call,
        below: &mut Below<'_>,
    ) -> Result<Option<Reply>, Fault> {
        let model = Arc::clone(&self.model);
        let instruction = model
            .upper
            .instructions
            .get(call.instruction_id)
            .ok_or_else(|| Fault::protocol("a call of an unknown instruction"))?;
        if self.batch.is_none() {
            let (session, before, _) = self.session(py)?;
            if before && let Some(invocation) = self.predict(&call) {
                let invocation = self.invocation(py, &invocation)?;
                let corrections = session
                    .call_method1("before", (invocation,))
                    .map_err(|e| self.fault(py, &e))?;
                self.drive(py, &corrections, &mut |fix| apply(below, fix))?;
            }
        }
        self.records.clear();
        below.execute(vec![Lower::Call(call)], &mut self.records)?;
        let record = match self.records.as_slice() {
            [record] => record.clone(),
            records => {
                return Err(Fault::protocol(format!(
                    "{} records for one call",
                    records.len()
                )));
            }
        };
        let ended: Vec<BlockRef> = record.ended().cloned().collect();
        let mut status = record.status;
        let decoded = match &record.invocation {
            Some(invocation) => {
                let selects = self
                    .layout
                    .gadgets
                    .get(invocation.gadget.0)
                    .ok_or_else(|| Fault::protocol("a record of an unknown gadget"))?;
                for call in selects {
                    if let Some(flags) = record.bits.get(call.flags.clone()) {
                        status |= recoverable(accepts(&call.select, flags));
                    }
                }
                Some(self.decode(py, invocation, &record.bits, &ended, below)?)
            }
            None => None,
        };
        self.track(&record);
        if !ended.is_empty() {
            if let Some(batch) = self.batch.clone() {
                if record.invocation.is_none() && !self.shared_release(py, &batch, &ended)? {
                    self.leave_batch(py)?;
                    self.discarded(py, &ended)?;
                } else {
                    self.skipped.push(Skipped::Discard(ended));
                }
            } else {
                self.discarded(py, &ended)?;
            }
        }
        self.status |= status;
        if !instruction.has_result() {
            return Ok(None);
        }
        let (outcomes, flags) = decoded.ok_or_else(|| {
            Fault::no_implementation(format!("no gadget implements `{}`", instruction.mnemonic))
        })?;
        if outcomes.len() != instruction.outcomes || flags.len() != instruction.flags {
            return Err(Fault::protocol(format!(
                "the decoder returned the wrong number of readouts for `{}`",
                instruction.mnemonic
            )));
        }
        Ok(Some(Reply::Ready(BasicReadout {
            outcomes,
            flags,
            status: self.status,
        })))
    }

    /// Decodes an invocation with the shared decodings while the shot follows
    /// them, and with the shot's session otherwise.
    fn decode(
        &mut self,
        py: Python<'_>,
        invocation: &Invocation,
        bits: &[Option<bool>],
        ended: &[BlockRef],
        below: &mut Below<'_>,
    ) -> Result<Decoded, Fault> {
        if let Some(batch) = self.batch.clone() {
            if let Some(decoded) = self.shared(py, &batch, invocation, bits, ended, below)? {
                return Ok(decoded);
            }
            self.leave_batch(py)?;
        }
        let (session, ..) = self.session(py)?;
        let py_invocation = self.invocation(py, invocation)?;
        let readouts = PyTuple::new(py, bits).map_err(|e| self.fault(py, &e))?;
        let corrections = session
            .call_method1("decode", (py_invocation, readouts))
            .map_err(|e| self.fault(py, &e))?;
        let decoded = self.drive(py, &corrections, &mut |fix| apply(below, fix))?;
        self.decoded(py, &decoded)
    }

    /// The shared decoding of the shot's next invocation, applied, or `None`
    /// if the shot's session must decode it.
    fn shared(
        &mut self,
        py: Python<'_>,
        batch: &Batch,
        invocation: &Invocation,
        bits: &[Option<bool>],
        ended: &[BlockRef],
        below: &mut Below<'_>,
    ) -> Result<Option<Decoded>, Fault> {
        let key = Key::of(invocation, bits.len());
        let position = self.position;
        self.position += 1;
        let entry = {
            let mut entries = batch.entries.lock().unwrap_or_else(PoisonError::into_inner);
            if position == entries.len() {
                let entry = self.learn(py, batch, invocation, bits, ended, key.clone())?;
                entries.push(entry);
            }
            entries[position].clone()
        };
        if entry.key() != Some(&key) {
            // This shot took another path than the shots before it.
            return Ok(None);
        }
        let decoded = match entry {
            Entry::Shot(_) | Entry::Release(_) => return Ok(None),
            Entry::Fixed(_, corrections, decoded) => {
                for fix in corrections.iter() {
                    apply(below, fix.clone())?;
                }
                decoded
            }
            Entry::Table(_, values) => {
                // A table can't look up a lost record; the shot's session
                // decodes it, and may not need that record.
                let Some(index) = bits.iter().enumerate().try_fold(0usize, |index, (i, bit)| {
                    bit.map(|b| index | usize::from(b) << i)
                }) else {
                    return Ok(None);
                };
                let readouts = values
                    .get(index)
                    .ok_or_else(|| Fault::protocol("a readout table is too small"))?
                    .clone()?;
                let outcomes = self.model.upper.instructions
                    [self.model.gadgets[invocation.gadget.0].instruction]
                    .outcomes;
                let mut outcomes_and_flags = readouts;
                if outcomes > outcomes_and_flags.len() {
                    return Err(Fault::protocol("a readout table entry is too short"));
                }
                let flags = outcomes_and_flags.split_off(outcomes);
                (outcomes_and_flags, flags)
            }
        };
        self.skipped
            .push(Skipped::Decode(invocation.clone(), bits.to_vec()));
        Ok(Some(decoded))
    }

    /// Records a standalone release at the next shared batch position.
    fn shared_release(
        &mut self,
        py: Python<'_>,
        batch: &Batch,
        ended: &[BlockRef],
    ) -> Result<bool, Fault> {
        let position = self.position;
        self.position += 1;
        let mut entries = batch.entries.lock().unwrap_or_else(PoisonError::into_inner);
        if position == entries.len() {
            self.batch_discarded(py, batch, ended)?;
            entries.push(Entry::Release(ended.to_vec()));
            return Ok(true);
        }
        Ok(matches!(&entries[position], Entry::Release(prev) if prev == ended))
    }

    /// How every shot decodes the invocation at the next position, learned
    /// with the batch session.
    fn learn(
        &self,
        py: Python<'_>,
        batch: &Batch,
        invocation: &Invocation,
        bits: &[Option<bool>],
        ended: &[BlockRef],
        key: Key,
    ) -> Result<Entry, Fault> {
        let session = batch.session.bind(py);
        let py_invocation = self.invocation(py, invocation)?;
        if invocation.output_refs.is_empty() {
            let prepared =
                match session.call_method1("prepare_readouts", (py_invocation, bits.len())) {
                    Ok(prepared) => prepared,
                    Err(e) if e.is_instance(py, self.classes.batch_unsupported.bind(py)) => {
                        return Ok(Entry::Shot(key));
                    }
                    Err(e) => return Err(self.fault(py, &e)),
                };
            if prepared.is_none()
                || !prepared
                    .is_instance(self.classes.readout_table.bind(py))
                    .unwrap_or(false)
            {
                return Ok(Entry::Shot(key));
            }
            let values = prepared
                .getattr("values")
                .and_then(|v| v.try_iter())
                .map_err(|e| self.fault(py, &e))?
                .map(|value| {
                    let value = value.map_err(|e| self.fault(py, &e))?;
                    if value.is_instance_of::<pyo3::exceptions::PyBaseException>() {
                        Ok(Err(self.classify(py, &PyErr::from_value(value))))
                    } else {
                        value.extract().map(Ok).map_err(|e| self.fault(py, &e))
                    }
                })
                .collect::<Result<Vec<_>, Fault>>()?;
            self.batch_discarded(py, batch, ended)?;
            return Ok(Entry::Table(key, Arc::new(values)));
        }
        if !bits.is_empty() {
            return Ok(Entry::Shot(key));
        }
        let readouts = PyTuple::empty(py);
        let generator = session
            .call_method1("decode", (py_invocation, readouts))
            .map_err(|e| self.fault(py, &e))?;
        let mut corrections = Vec::new();
        let decoded = self.drive(py, &generator, &mut |fix| {
            corrections.push(fix);
            Ok(())
        })?;
        let decoded = self.decoded(py, &decoded)?;
        self.batch_discarded(py, batch, ended)?;
        Ok(Entry::Fixed(key, Arc::new(corrections), decoded))
    }

    fn batch_discarded(
        &self,
        py: Python<'_>,
        batch: &Batch,
        blocks: &[BlockRef],
    ) -> Result<(), Fault> {
        if !batch.discarded || blocks.is_empty() {
            return Ok(());
        }
        let blocks = blocks
            .iter()
            .map(|r| self.block_reference(py, r))
            .collect::<Result<Vec<_>, _>>()?;
        let blocks = PyTuple::new(py, blocks).map_err(|e| self.fault(py, &e))?;
        batch
            .session
            .bind(py)
            .call_method1("discarded", (blocks,))
            .map(drop)
            .map_err(|e| self.fault(py, &e))
    }

    /// Stops sharing decodings: the shot's session catches up on what it
    /// skipped, without applying again the corrections the shot applied.
    fn leave_batch(&mut self, py: Python<'_>) -> Result<(), Fault> {
        self.batch = None;
        let (session, ..) = self.session(py)?;
        for skipped in std::mem::take(&mut self.skipped) {
            match skipped {
                Skipped::Decode(invocation, bits) => {
                    let py_invocation = self.invocation(py, &invocation)?;
                    let readouts = PyTuple::new(py, &bits).map_err(|e| self.fault(py, &e))?;
                    let corrections = session
                        .call_method1("decode", (py_invocation, readouts))
                        .map_err(|e| self.fault(py, &e))?;
                    self.drive(py, &corrections, &mut |_| Ok(()))?;
                }
                Skipped::Discard(blocks) => self.discarded(py, &blocks)?,
            }
        }
        Ok(())
    }

    /// Tells the session, if it listens, that `blocks` ended.
    fn discarded(&mut self, py: Python<'_>, blocks: &[BlockRef]) -> Result<(), Fault> {
        let (session, _, discarded) = self.session(py)?;
        if !discarded {
            return Ok(());
        }
        let blocks = blocks
            .iter()
            .map(|r| self.block_reference(py, r))
            .collect::<Result<Vec<_>, _>>()?;
        let blocks = PyTuple::new(py, blocks).map_err(|e| self.fault(py, &e))?;
        session
            .call_method1("discarded", (blocks,))
            .map(drop)
            .map_err(|e| self.fault(py, &e))
    }

    /// Runs a session generator to its end: hands each correction it yields
    /// to `on_correction`, and returns its value.
    fn drive<'py>(
        &self,
        py: Python<'py>,
        corrections: &Bound<'py, PyAny>,
        on_correction: &mut dyn FnMut(Correction) -> Result<(), Fault>,
    ) -> Result<Bound<'py, PyAny>, Fault> {
        let mut reply = py.None().into_bound(py);
        loop {
            match corrections.call_method1("send", (reply,)) {
                Ok(correction) => {
                    let handled = self
                        .correction(py, &correction)
                        .and_then(&mut *on_correction);
                    if let Err(fault) = handled {
                        let _ = corrections.call_method0("close");
                        return Err(fault);
                    }
                    reply = PyTuple::empty(py).into_any();
                }
                Err(e) if e.is_instance_of::<PyStopIteration>(py) => {
                    return e.value(py).getattr("value").map_err(|e| self.fault(py, &e));
                }
                Err(e) => return Err(self.fault(py, &e)),
            }
        }
    }

    /// A Python `Correction` as a correction of this layer's blocks.
    fn correction(
        &self,
        py: Python<'_>,
        correction: &Bound<'_, PyAny>,
    ) -> Result<Correction, Fault> {
        let fault = |e: PyErr| self.fault(py, &e);
        let blocks = correction
            .getattr("blocks")
            .map_err(fault)?
            .try_iter()
            .map_err(fault)?
            .map(|block| {
                let block = block.map_err(fault)?;
                let field = |name| block.getattr(name).map_err(fault);
                Ok(BlockRef {
                    label: field("label")?.extract().map_err(fault)?,
                    generation: field("generation")?.extract().map_err(fault)?,
                    block_type: field("block_type")?.extract().map_err(fault)?,
                })
            })
            .collect::<Result<Vec<_>, Fault>>()?;
        let operation = correction.getattr("operation").map_err(fault)?;
        let field = |name| operation.getattr(name).map_err(fault);
        let name: String = field("name")?.extract().map_err(fault)?;
        let targets: Vec<usize> = field("targets")?.extract().map_err(fault)?;
        let angle: Option<f64> = field("angle")?.extract().map_err(fault)?;
        let invalid = || Fault::invalid(format!("a correction applies `{name}` on {targets:?}"));
        let axis = match name.as_str() {
            "x" | "rx" | "rxx" => Some(PauliOp::X),
            "y" | "ry" | "ryy" => Some(PauliOp::Y),
            "z" | "rz" | "rzz" => Some(PauliOp::Z),
            _ => None,
        };
        let pauli = || {
            let op = axis.ok_or_else(invalid)?;
            Pauli::new(false, targets.iter().map(|&t| (t, op)).collect()).map_err(|_| invalid())
        };
        let step = match (name.as_str(), targets.len(), angle) {
            ("x" | "y" | "z", _, None) => Step::Pauli(pauli()?),
            ("rx" | "ry" | "rz", 1, Some(angle)) | ("rxx" | "ryy" | "rzz", 2, Some(angle)) => {
                Step::Rotate {
                    pauli: pauli()?,
                    angle,
                }
            }
            (_, _, None) => Step::named(&name, targets.clone()).ok_or_else(invalid)?,
            _ => return Err(invalid()),
        };
        Ok(Correction { blocks, step })
    }

    /// A Python `Decoded` as outcomes and flags.
    fn decoded(&self, py: Python<'_>, decoded: &Bound<'_, PyAny>) -> Result<Decoded, Fault> {
        let field = |name| -> Result<Vec<Option<bool>>, Fault> {
            decoded
                .getattr(name)
                .and_then(|v| v.extract())
                .map_err(|e| self.fault(py, &e))
        };
        Ok((field("outcomes")?, field("flags")?))
    }

    /// The Python `Invocation` of `invocation`.
    fn invocation<'py>(
        &self,
        py: Python<'py>,
        invocation: &Invocation,
    ) -> Result<Bound<'py, PyAny>, Fault> {
        let gadget = &self.model.gadgets[invocation.gadget.0];
        let mnemonic = &self.model.upper.instructions[gadget.instruction].mnemonic;
        py_invocation(
            py,
            &self.classes,
            self.layer.bind(py),
            mnemonic,
            invocation,
            false,
        )
        .map_err(|e| self.fault(py, &e))
    }

    fn block_reference<'py>(
        &self,
        py: Python<'py>,
        r: &BlockRef,
    ) -> Result<Bound<'py, PyAny>, Fault> {
        py_block_reference(py, &self.classes, r).map_err(|e| self.fault(py, &e))
    }

    /// The invocation the encoder will make of `call`, for the session's
    /// `before`: the encoder numbers invocations in order, keeps the
    /// references of live inputs, and gives each output its label's next
    /// generation.
    fn predict(&self, call: &Call) -> Option<Invocation> {
        let gadget = (*self.model.gadget_of.get(call.instruction_id)?)?;
        let upper = &self.model.upper;
        let parsed = upper
            .parse_call(call.instruction_id, &call.parameters)
            .ok()?;
        let known: FxHashMap<u64, usize> = parsed
            .operands
            .iter()
            .filter_map(|l| Some((*l, upper.types.get(&self.live.get(l)?.block_type)?)))
            .collect();
        let (ins, outs) = upper.instructions[parsed.index]
            .bind(&upper.types, &parsed.operands, &known)
            .ok()?;
        Some(Invocation {
            id: self.invocations,
            gadget,
            input_refs: ins
                .iter()
                .map(|b| self.live.get(&b.label).cloned())
                .collect::<Option<_>>()?,
            output_refs: outs
                .iter()
                .map(|b| BlockRef {
                    label: b.label,
                    generation: self.generations.get(&b.label).copied().unwrap_or(0) + 1,
                    block_type: upper.types.names[b.block_type].clone(),
                })
                .collect(),
            operands: parsed.operands,
            args: parsed.args,
        })
    }

    /// Keeps the blocks a record ended and bound.
    fn track(&mut self, record: &Record) {
        for ended in record.ended() {
            if self.live.get(&ended.label) == Some(ended) {
                self.live.remove(&ended.label);
            }
        }
        if let Some(invocation) = &record.invocation {
            self.invocations = invocation.id + 1;
            for output in &invocation.output_refs {
                self.generations.insert(output.label, output.generation);
                self.live.insert(output.label, output.clone());
            }
        }
    }

    /// A fault for a Python exception: the exceptions that fail a shot fail
    /// it, and any other is an error, which the run raises again.
    fn fault(&self, py: Python<'_>, error: &PyErr) -> Fault {
        let fault = self.classify(py, error);
        if !matches!(fault.kind, FaultKind::Recoverable(_)) {
            self.classes.keep(py, error);
        }
        fault
    }

    /// The fault for a Python exception, as [`Self::fault`] makes it, but
    /// without keeping it to raise again.
    fn classify(&self, py: Python<'_>, error: &PyErr) -> Fault {
        let classes = &self.classes;
        let status = if error.is_instance(py, classes.rejected.bind(py)) {
            Some(Status::REJECTED)
        } else if error.is_instance(py, classes.unresolved.bind(py)) {
            Some(Status::UNRESOLVED)
        } else if error.is_instance(py, classes.inconsistent.bind(py)) {
            Some(Status::INCONSISTENT)
        } else {
            None
        };
        let detail = describe(py, error);
        match status {
            Some(status) => Fault::new(FaultKind::Recoverable(status), detail),
            None => Fault::protocol(format!("the decoder raised {detail}")),
        }
    }
}

/// The Python `Invocation` of `invocation`, a call of `mnemonic` whose
/// gadget is in `layer`, a Python `qodec.Layer`. If `clears_flags`, its
/// call selects only outcomes whose flags are all clear, as the Python
/// runtime selects for a call that receives no flags.
pub(crate) fn py_invocation<'py>(
    py: Python<'py>,
    classes: &Classes,
    layer: &Bound<'py, PyAny>,
    mnemonic: &str,
    invocation: &Invocation,
    clears_flags: bool,
) -> PyResult<Bound<'py, PyAny>> {
    let py_gadget = layer.getattr("gadgets")?.get_item(mnemonic)?;
    let arguments = PyDict::new(py);
    for (name, value) in &invocation.args {
        let value = match value {
            OwnedParam::Bool(b) => b.into_bound_py_any(py),
            OwnedParam::Int(i) => i.into_bound_py_any(py),
            OwnedParam::Float(f) => f.into_bound_py_any(py),
            OwnedParam::Text(t) => t.into_bound_py_any(py),
            OwnedParam::Block(b) => b.into_bound_py_any(py),
        }?;
        arguments.set_item(name, value)?;
    }
    let keywords = PyDict::new(py);
    keywords.set_item("operands", PyList::new(py, &invocation.operands)?)?;
    keywords.set_item("arguments", arguments)?;
    let call = classes
        .instruction_call
        .bind(py)
        .call((mnemonic,), Some(&keywords))?;
    if clears_flags {
        let flags = py_gadget.getattr("implements")?.getattr("flags")?;
        if flags.len()? > 0 {
            let clear = PyDict::new(py);
            for flag in flags.try_iter()? {
                clear.set_item(flag?, 0)?;
            }
            call.setattr("select", PyList::new(py, [clear])?)?;
        }
    }
    let references = |refs: &[BlockRef]| -> PyResult<Bound<'py, PyTuple>> {
        let refs = refs
            .iter()
            .map(|r| py_block_reference(py, classes, r))
            .collect::<PyResult<Vec<_>>>()?;
        PyTuple::new(py, refs)
    };
    classes.invocation.bind(py).call1((
        invocation.id,
        py_gadget,
        call,
        references(&invocation.input_refs)?,
        references(&invocation.output_refs)?,
    ))
}

/// The Python `BlockReference` of `r`.
pub(crate) fn py_block_reference<'py>(
    py: Python<'py>,
    classes: &Classes,
    r: &BlockRef,
) -> PyResult<Bound<'py, PyAny>> {
    classes
        .block_reference
        .bind(py)
        .call1((r.label, r.generation, r.block_type.as_str()))
}

/// `TypeName: message` of a Python exception.
fn describe(py: Python<'_>, error: &PyErr) -> String {
    let name = error
        .get_type(py)
        .name()
        .map_or_else(|_| "an exception".to_string(), |n| n.to_string());
    format!("{name}: {}", error.value(py))
}
