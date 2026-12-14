// Copyright (c) Microsoft Corporation.
// Licensed under the MIT License.

//! [`GateActionSimulator`]: an action simulator that runs each action as QIR
//! gates on a noiseless [`Simulator`], and samples their noise itself.

use super::{
    full_state::{Gate as Synthesized, synthesize},
    paulis::clifford as to_paulimer,
};
use crate::{
    MeasurementResult, QubitID, Simulator,
    noise_config::{
        CumulativeNoiseConfig, CumulativeNoiseTable, Fault, FaultTerm, LossPolicy, NoiseConfig,
    },
};
use qodec_runtime_interface::{
    actions::{ActionOp, Generator, Guard, tableau},
    backend::Backend,
    pauli::{Clifford, Pauli, PauliOp},
};
use rand::{RngExt as _, SeedableRng as _, rngs::StdRng};
use rustc_hash::{FxHashMap, FxHashSet};
use std::{
    cell::Cell,
    collections::{BTreeMap, BTreeSet},
    sync::Arc,
};

thread_local! {
    /// How many [`without_noise`] scopes this thread is in.
    static NOISELESS_SCOPES: Cell<usize> = const { Cell::new(0) };
}

/// Runs `f` with every [`GateActionSimulator`] on this thread noiseless: each
/// batch it runs inside `f` samples no noise. A decoder's Pauli corrections
/// run this way, as updates of a Pauli frame rather than as gates.
pub fn without_noise<T>(f: impl FnOnce() -> T) -> T {
    struct Scope;
    impl Drop for Scope {
        fn drop(&mut self) {
            NOISELESS_SCOPES.with(|n| n.set(n.get() - 1));
        }
    }
    NOISELESS_SCOPES.with(|n| n.set(n.get() + 1));
    let _scope = Scope;
    f()
}

fn in_noiseless_scope() -> bool {
    NOISELESS_SCOPES.with(|n| n.get() > 0)
}

/// A gate of the simulator, on backend qubits.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Gate {
    X(QubitID),
    Y(QubitID),
    Z(QubitID),
    H(QubitID),
    S(QubitID),
    SAdj(QubitID),
    Sx(QubitID),
    SxAdj(QubitID),
    Cx(QubitID, QubitID),
    Cy(QubitID, QubitID),
    Cz(QubitID, QubitID),
    Swap(QubitID, QubitID),
    Rx(f64, QubitID),
    Ry(f64, QubitID),
    Rz(f64, QubitID),
    Rxx(f64, QubitID, QubitID),
    Ryy(f64, QubitID, QubitID),
    Rzz(f64, QubitID, QubitID),
}

impl Gate {
    /// The gate's qubits: its first, and its second if it has two.
    fn operands(self) -> (QubitID, Option<QubitID>) {
        match self {
            Gate::X(q)
            | Gate::Y(q)
            | Gate::Z(q)
            | Gate::H(q)
            | Gate::S(q)
            | Gate::SAdj(q)
            | Gate::Sx(q)
            | Gate::SxAdj(q)
            | Gate::Rx(_, q)
            | Gate::Ry(_, q)
            | Gate::Rz(_, q) => (q, None),
            Gate::Cx(a, b)
            | Gate::Cy(a, b)
            | Gate::Cz(a, b)
            | Gate::Swap(a, b)
            | Gate::Rxx(_, a, b)
            | Gate::Ryy(_, a, b)
            | Gate::Rzz(_, a, b) => (a, Some(b)),
        }
    }

    /// The gate's QIR name, and the table of `noise` it samples.
    fn table(self, noise: &CumulativeNoiseConfig) -> (&'static str, &CumulativeNoiseTable) {
        match self {
            Gate::X(_) => ("x", &noise.x),
            Gate::Y(_) => ("y", &noise.y),
            Gate::Z(_) => ("z", &noise.z),
            Gate::H(_) => ("h", &noise.h),
            Gate::S(_) => ("s", &noise.s),
            Gate::SAdj(_) => ("s_adj", &noise.s_adj),
            Gate::Sx(_) => ("sx", &noise.sx),
            Gate::SxAdj(_) => ("sx_adj", &noise.sx_adj),
            Gate::Cx(..) => ("cx", &noise.cx),
            Gate::Cy(..) => ("cy", &noise.cy),
            Gate::Cz(..) => ("cz", &noise.cz),
            Gate::Swap(..) => ("swap", &noise.swap),
            Gate::Rx(..) => ("rx", &noise.rx),
            Gate::Ry(..) => ("ry", &noise.ry),
            Gate::Rz(..) => ("rz", &noise.rz),
            Gate::Rxx(..) => ("rxx", &noise.rxx),
            Gate::Ryy(..) => ("ryy", &noise.ryy),
            Gate::Rzz(..) => ("rzz", &noise.rzz),
        }
    }

    /// The one-qubit rotation a two-qubit rotation degrades to on `q`, under
    /// [`LossPolicy::Degrade`].
    fn degraded(self, q: QubitID) -> Option<Gate> {
        match self {
            Gate::Rxx(angle, ..) => Some(Gate::Rx(angle, q)),
            Gate::Ryy(angle, ..) => Some(Gate::Ry(angle, q)),
            Gate::Rzz(angle, ..) => Some(Gate::Rz(angle, q)),
            _ => None,
        }
    }

    /// The gate's QIR name and qubits, if it has no angle.
    fn clifford(self) -> Option<(&'static str, Vec<QubitID>)> {
        Some(match self {
            Gate::X(q) => ("x", vec![q]),
            Gate::Y(q) => ("y", vec![q]),
            Gate::Z(q) => ("z", vec![q]),
            Gate::H(q) => ("h", vec![q]),
            Gate::S(q) => ("s", vec![q]),
            Gate::SAdj(q) => ("s_adj", vec![q]),
            Gate::Sx(q) => ("sx", vec![q]),
            Gate::SxAdj(q) => ("sx_adj", vec![q]),
            Gate::Cx(a, b) => ("cx", vec![a, b]),
            Gate::Cy(a, b) => ("cy", vec![a, b]),
            Gate::Cz(a, b) => ("cz", vec![a, b]),
            Gate::Swap(a, b) => ("swap", vec![a, b]),
            Gate::Rx(..)
            | Gate::Ry(..)
            | Gate::Rz(..)
            | Gate::Rxx(..)
            | Gate::Ryy(..)
            | Gate::Rzz(..) => return None,
        })
    }
}

type OneQubit = fn(QubitID) -> Gate;
type TwoQubit = fn(QubitID, QubitID) -> Gate;

/// The one-qubit Cliffords that run as one gate, by name.
const ONE_QUBIT: [(&str, OneQubit); 8] = [
    ("x", Gate::X),
    ("y", Gate::Y),
    ("z", Gate::Z),
    ("h", Gate::H),
    ("s", Gate::S),
    ("s_adj", Gate::SAdj),
    ("sx", Gate::Sx),
    ("sx_adj", Gate::SxAdj),
];

/// The two-qubit Cliffords that run as one gate, by name.
const TWO_QUBIT: [(&str, TwoQubit); 4] = [
    ("cx", Gate::Cx),
    ("cy", Gate::Cy),
    ("cz", Gate::Cz),
    ("swap", Gate::Swap),
];

/// Where the gates that realize actions go. A gate, measurement or reset
/// that isn't `noisy` runs without noise.
trait GateTarget {
    fn apply(&mut self, gate: Gate, noisy: bool) -> Result<(), String>;

    /// Measures Z on `q`: `None` if `q` is lost. A noisy measurement samples
    /// the `mresetz` table.
    fn measure(&mut self, q: QubitID, noisy: bool) -> Result<Option<bool>, String>;

    /// Resets `q` to `|0⟩`.
    fn reset(&mut self, q: QubitID, noisy: bool) -> Result<(), String>;

    /// Called before a guarded step: whether the target can follow a step
    /// that depends on earlier outcomes.
    fn branch(&mut self) -> Result<(), String> {
        Ok(())
    }
}

/// Lowers actions to the gates a [`GateTarget`] runs, as
/// [`GateActionSimulator`] documents.
struct Lowering<T> {
    target: T,
    live: Vec<bool>,
    /// Whether the batch being run samples no noise (see [`without_noise`]).
    exact: bool,
}

impl<T: GateTarget> Lowering<T> {
    fn new(target: T, qubits: usize) -> Self {
        Self {
            target,
            live: vec![false; qubits],
            exact: false,
        }
    }

    fn check(&self, qubits: impl IntoIterator<Item = usize>) -> Result<(), String> {
        match qubits
            .into_iter()
            .find(|&q| !self.live.get(q).copied().unwrap_or(false))
        {
            Some(q) => Err(format!("qubit {q} is not in use")),
            None => Ok(()),
        }
    }

    /// Applies `gate`, which samples the action's noise.
    fn apply(&mut self, gate: Gate) -> Result<(), String> {
        self.target.apply(gate, !self.exact)
    }

    fn noiseless(&mut self, gates: &[Gate]) -> Result<(), String> {
        gates
            .iter()
            .try_for_each(|&gate| self.target.apply(gate, false))
    }

    fn clifford(&mut self, images: &[(Generator, Pauli)]) -> Result<(), String> {
        let (qubits, gate) = tableau(images)?;
        self.check(qubits.iter().copied())?;
        if gate == Clifford::identity(qubits.len()) {
            return Ok(());
        }
        if let Some(named) = named_gate(&gate, &qubits) {
            return self.apply(named);
        }
        for g in synthesize(&to_paulimer(&gate)?) {
            self.apply(match g {
                Synthesized::H(q) => Gate::H(qubits[q]),
                Synthesized::S(q) => Gate::S(qubits[q]),
                Synthesized::SAdj(q) => Gate::SAdj(qubits[q]),
                Synthesized::Sx(q) => Gate::Sx(qubits[q]),
                Synthesized::SxAdj(q) => Gate::SxAdj(qubits[q]),
                Synthesized::X(q) => Gate::X(qubits[q]),
                Synthesized::Z(q) => Gate::Z(qubits[q]),
                Synthesized::Cx(a, b) => Gate::Cx(qubits[a], qubits[b]),
                Synthesized::Swap(a, b) => Gate::Swap(qubits[a], qubits[b]),
            })?;
        }
        Ok(())
    }

    fn pauli(&mut self, p: &Pauli) -> Result<(), String> {
        self.check(p.support())?;
        for &(q, op) in p.terms() {
            self.apply(match op {
                PauliOp::X => Gate::X(q),
                PauliOp::Y => Gate::Y(q),
                PauliOp::Z => Gate::Z(q),
            })?;
        }
        Ok(())
    }

    fn rotate(&mut self, p: &Pauli, angle: f64) -> Result<(), String> {
        self.check(p.support())?;
        let terms = p.terms();
        let Some(&(_, axis)) = terms.first() else {
            // A rotation about the identity is a global phase.
            return Ok(());
        };
        let one_axis = terms.iter().all(|&(_, op)| op == axis);
        match (terms, axis) {
            ([(q, _)], _) if !p.negative => self.apply(match axis {
                PauliOp::X => Gate::Rx(angle, *q),
                PauliOp::Y => Gate::Ry(angle, *q),
                PauliOp::Z => Gate::Rz(angle, *q),
            }),
            ([(a, _), (b, _)], _) if !p.negative && one_axis => self.apply(match axis {
                PauliOp::X => Gate::Rxx(angle, *a, *b),
                PauliOp::Y => Gate::Ryy(angle, *a, *b),
                PauliOp::Z => Gate::Rzz(angle, *a, *b),
            }),
            _ => {
                let (basis, pivot) = basis(p);
                self.noiseless(&basis)?;
                self.apply(Gate::Rz(if p.negative { -angle } else { angle }, pivot))?;
                self.noiseless(&adjoint(&basis))
            }
        }
    }

    /// Measures `p`: `true` for its `-1` eigenvalue, `None` if the measured
    /// qubit is lost. A negative sign flips the measured qubit around the
    /// measurement, with noiseless X gates.
    fn observe(&mut self, p: &Pauli) -> Result<Option<bool>, String> {
        self.check(p.support())?;
        if p.is_identity() {
            return Ok(Some(p.negative));
        }
        let (basis, pivot) = basis(p);
        let sign: &[Gate] = if p.negative { &[Gate::X(pivot)] } else { &[] };
        self.noiseless(&basis)?;
        self.noiseless(sign)?;
        let outcome = self.target.measure(pivot, !self.exact)?;
        self.noiseless(sign)?;
        self.noiseless(&adjoint(&basis))?;
        Ok(outcome)
    }

    /// Prepares the `+1` eigenspace of each Pauli in turn, without branching
    /// on an outcome. Measuring a Pauli and recovering a `-1` outcome equals,
    /// as a channel, this fixed sequence: map the Pauli to Z on its last
    /// qubit, apply the rest of the recovery controlled on that qubit, and
    /// reset it. Only the reset samples noise.
    ///
    /// The recovery is X on that qubit unless it would disturb an earlier
    /// Pauli of the step; then it is solved for.
    fn stabilize(&mut self, paulis: &[Pauli]) -> Result<(), String> {
        self.check(paulis.iter().flat_map(Pauli::support))?;
        let mut previous: Vec<&Pauli> = Vec::new();
        for p in paulis {
            if p.is_identity() {
                if p.negative {
                    return Err("the negative identity has no positive eigenspace".to_string());
                }
                continue;
            }
            let (basis, pivot) = basis(p);
            let disturbs = previous.iter().any(|c| {
                commute(c, p) && conjugate(bits(c), &basis).get(&pivot).is_some_and(|b| b.1)
            });
            let correction = if disturbs {
                conjugate(bits(&recovery(p, &previous)), &basis)
            } else {
                BTreeMap::from([(pivot, (true, false))])
            };
            if !correction.get(&pivot).is_some_and(|b| b.0) {
                return Err(format!("no recovery anticommutes with `{p}` alone"));
            }
            let controlled = correction.iter().filter_map(|(&t, &b)| {
                (t != pivot).then_some(match b {
                    (true, false) => Some(Gate::Cx(pivot, t)),
                    (false, true) => Some(Gate::Cz(pivot, t)),
                    (true, true) => Some(Gate::Cy(pivot, t)),
                    (false, false) => None,
                })?
            });
            // A negative sign makes the pivot's |0⟩ the outcome that needs
            // recovery.
            let sign: &[Gate] = if p.negative { &[Gate::X(pivot)] } else { &[] };
            let before: Vec<Gate> = basis
                .iter()
                .chain(sign)
                .copied()
                .chain(controlled)
                .collect();
            self.noiseless(&before)?;
            self.target.reset(pivot, !self.exact)?;
            let after: Vec<Gate> = sign.iter().copied().chain(adjoint(&basis)).collect();
            self.noiseless(&after)?;
            previous.push(p);
        }
        Ok(())
    }

    /// Whether a step with `guard` runs, given the batch's outcomes so far.
    fn holds(&mut self, guard: Option<&Guard>, outcomes: &[Option<bool>]) -> Result<bool, String> {
        match guard {
            None => Ok(true),
            Some(guard) => {
                self.target.branch()?;
                guard.holds(outcomes)
            }
        }
    }

    fn run(&mut self, ops: &[ActionOp]) -> Result<Vec<Option<bool>>, String> {
        self.exact = in_noiseless_scope();
        let mut outcomes = Vec::new();
        for op in ops {
            match op {
                ActionOp::Allocate(q) => match self.live.get_mut(*q) {
                    None => {
                        return Err(format!(
                            "qubit {q} is past the {} qubits this simulator has",
                            self.live.len()
                        ));
                    }
                    Some(true) => return Err(format!("qubit {q} is already in use")),
                    Some(live) => *live = true,
                },
                ActionOp::Release(q) => {
                    self.check([*q])?;
                    self.target.reset(*q, false)?;
                    self.live[*q] = false;
                }
                ActionOp::Clifford { images, guard } => {
                    if self.holds(guard.as_ref(), &outcomes)? {
                        self.clifford(images)?;
                    }
                }
                ActionOp::Pauli { pauli, guard } => {
                    if self.holds(guard.as_ref(), &outcomes)? {
                        self.pauli(pauli)?;
                    }
                }
                ActionOp::Rotate {
                    pauli,
                    angle,
                    guard,
                } => {
                    if self.holds(guard.as_ref(), &outcomes)? {
                        self.rotate(pauli, *angle)?;
                    }
                }
                ActionOp::Observe(paulis) => {
                    for p in paulis {
                        let outcome = self.observe(p)?;
                        outcomes.push(outcome);
                    }
                }
                ActionOp::Stabilize { paulis, guard } => {
                    if self.holds(guard.as_ref(), &outcomes)? {
                        self.stabilize(paulis)?;
                    }
                }
            }
        }
        Ok(outcomes)
    }
}

/// A noiseless simulator as a [`GateTarget`] that samples the noise itself:
/// after each noisy operation, a fault from its table, which it applies
/// with the simulator's noiseless gates and its loss. Lost qubits are the
/// simulator's.
struct Noisy<S> {
    /// The simulator, which runs every operation without noise, and draws its
    /// own randomness for measurement outcomes.
    sim: S,
    noise: CumulativeNoiseConfig,
    /// The randomness of the noise.
    rng: StdRng,
}

fn apply_gate<S: Simulator>(s: &mut S, gate: Gate) {
    match gate {
        Gate::X(q) => s.x(q),
        Gate::Y(q) => s.y(q),
        Gate::Z(q) => s.z(q),
        Gate::H(q) => s.h(q),
        Gate::S(q) => s.s(q),
        Gate::SAdj(q) => s.s_adj(q),
        Gate::Sx(q) => s.sx(q),
        Gate::SxAdj(q) => s.sx_adj(q),
        Gate::Cx(a, b) => s.cx(a, b),
        Gate::Cy(a, b) => s.cy(a, b),
        Gate::Cz(a, b) => s.cz(a, b),
        Gate::Swap(a, b) => s.swap(a, b),
        Gate::Rx(angle, q) => s.rx(angle, q),
        Gate::Ry(angle, q) => s.ry(angle, q),
        Gate::Rz(angle, q) => s.rz(angle, q),
        Gate::Rxx(angle, a, b) => s.rxx(angle, a, b),
        Gate::Ryy(angle, a, b) => s.ryy(angle, a, b),
        Gate::Rzz(angle, a, b) => s.rzz(angle, a, b),
    }
}

impl<S: Simulator> Noisy<S> {
    fn is_lost(&mut self, q: QubitID) -> bool {
        // The simulator writes whether `q` is lost to the result that
        // measurements use, which is read right after each.
        self.sim.peek_loss(q, 0);
        self.sim.measurements()[0] == MeasurementResult::One
    }

    /// Loses `q`, as a fault does.
    fn lose(&mut self, q: QubitID) {
        self.sim.apply_loss_noise(1.0, q);
    }

    /// Applies `fault`, if any, to `qubits`, except the lost ones.
    fn apply_fault(&mut self, fault: Option<Fault>, qubits: &[QubitID]) {
        let Some(Fault(terms)) = fault else {
            return;
        };
        for (term, &q) in terms.iter().zip(qubits) {
            if self.is_lost(q) {
                continue;
            }
            match term {
                FaultTerm::I => {}
                FaultTerm::X => self.sim.x(q),
                FaultTerm::Y => self.sim.y(q),
                FaultTerm::Z => self.sim.z(q),
                FaultTerm::Loss => self.lose(q),
            }
        }
    }

    /// Applies `gate`, then a fault from its table. A gate with a lost qubit
    /// follows the table's [`LossPolicy`], as QIR gates do.
    fn noisy_gate(&mut self, gate: Gate) -> Result<(), String> {
        let (first, second) = gate.operands();
        let Some(second) = second else {
            // A gate on a lost qubit does nothing, and samples no noise.
            if !self.is_lost(first) {
                apply_gate(&mut self.sim, gate);
                let fault = gate.table(&self.noise).1.sample_noise(&mut self.rng);
                self.apply_fault(fault, &[first]);
            }
            return Ok(());
        };
        match (self.is_lost(first), self.is_lost(second)) {
            // No fault can apply.
            (true, true) => return Ok(()),
            (false, false) => apply_gate(&mut self.sim, gate),
            (first_lost, _) => {
                let (lost, remaining) = if first_lost {
                    (first, second)
                } else {
                    (second, first)
                };
                let (name, table) = gate.table(&self.noise);
                let unsupported = |policy| {
                    Err(format!(
                        "the `{name}` gate does not support the {policy} loss policy"
                    ))
                };
                match (table.on_loss, gate) {
                    (LossPolicy::Skip, _) => {}
                    (LossPolicy::Propagate, _) => self.lose(remaining),
                    // A noiseless simulator's swap applies anyway: the
                    // states, and the loss, trade places.
                    (LossPolicy::ApplyAnyway, Gate::Swap(..)) => apply_gate(&mut self.sim, gate),
                    (LossPolicy::ResidualSDagger, Gate::Swap(..)) => {
                        apply_gate(&mut self.sim, gate);
                        self.sim.s_adj(lost);
                    }
                    (LossPolicy::ResidualSDagger, _) => self.sim.s_adj(remaining),
                    (LossPolicy::Degrade, _) => {
                        // The one-qubit rotation samples its own table instead.
                        return match gate.degraded(remaining) {
                            Some(rotation) => self.noisy_gate(rotation),
                            None => unsupported("Degrade"),
                        };
                    }
                    (LossPolicy::ApplyAnyway, _) => return unsupported("ApplyAnyway"),
                }
            }
        }
        // Faults are sampled even when loss prevents the gate.
        let fault = gate.table(&self.noise).1.sample_noise(&mut self.rng);
        self.apply_fault(fault, &[first, second]);
        Ok(())
    }
}

impl<S: Simulator> GateTarget for Noisy<S> {
    fn apply(&mut self, gate: Gate, noisy: bool) -> Result<(), String> {
        if noisy {
            return self.noisy_gate(gate);
        }
        apply_gate(&mut self.sim, gate);
        Ok(())
    }

    fn measure(&mut self, q: QubitID, noisy: bool) -> Result<Option<bool>, String> {
        self.sim.mz(q, 0);
        let outcome = match self.sim.measurements()[0] {
            MeasurementResult::Zero => Some(false),
            MeasurementResult::One => Some(true),
            MeasurementResult::Loss => None,
        };
        if noisy {
            // As after a program's `mresetz`.
            let fault = self.noise.mresetz.sample_noise(&mut self.rng);
            self.apply_fault(fault, &[q]);
        }
        Ok(outcome)
    }

    fn reset(&mut self, q: QubitID, noisy: bool) -> Result<(), String> {
        self.sim.resetz(q);
        if noisy {
            let fault = self.noise.mresetz.sample_noise(&mut self.rng);
            self.apply_fault(fault, &[q]);
        }
        Ok(())
    }
}

/// An [`ActionBackend`](qodec_runtime_interface::ActionBackend) that runs
/// each action step as the QIR gates a program would run, and samples a
/// [`NoiseConfig`] for them as a noisy simulator samples it for a QIR
/// program's gates:
///
/// - A `pauli` step is an `x`, `y` or `z` per qubit.
/// - A `clifford` step is the gate it is, such as `h` or `cx`, or else the
///   gates it decomposes into.
/// - A `rotate` step about a positive Pauli with one axis on at most two
///   qubits is the rotation gate, such as `rx` or `rzz`. Any other rotation
///   is an `rz` between noiseless basis changes.
/// - An `observe` step measures each Pauli with one Z measurement between
///   noiseless basis changes. The measurement samples the `mresetz` table.
/// - A `stabilize` step resets one qubit per Pauli between noiseless gates
///   (see [`Lowering::stabilize`]). The reset samples the `mresetz` table.
/// - A released qubit is reset without noise.
///
/// Only the gates an action names sample noise: the gates that change a
/// basis, and fix a sign, exist only to realize a step, so they don't. A gate
/// samples its table, by name, and a lost qubit follows the table's
/// [`LossPolicy`]. A measurement of a lost qubit is `None`. Idle noise and
/// correlated-noise intrinsics don't apply.
///
/// The simulator underneath, a
/// [`StabilizerSimulator`](crate::stabilizer_simulator::StabilizerSimulator),
/// which keeps non-Clifford rotations as branches, or a
/// [`FullStateSimulator`](crate::cpu_full_state_simulator::FullStateSimulator),
/// runs without noise: this simulator samples the noise, and applies the
/// faults with the simulator's gates. Its qubits are fixed when it is made.
pub struct GateActionSimulator<S>(Lowering<Noisy<S>>);

impl<S: Simulator<Noise = Arc<CumulativeNoiseConfig>>> GateActionSimulator<S> {
    /// A simulator for at most `qubits` qubits at once, that samples `noise`,
    /// its randomness from `seed`.
    #[must_use]
    pub fn new(qubits: usize, seed: u32, noise: &NoiseConfig<f64, f64>) -> Self {
        let mut rng = StdRng::seed_from_u64(u64::from(seed));
        let sim = S::new(
            qubits,
            1,
            rng.random(),
            Arc::new(NoiseConfig::NOISELESS.into()),
        );
        let target = Noisy {
            sim,
            noise: noise.clone().into(),
            rng,
        };
        Self(Lowering::new(target, qubits))
    }
}

impl<S: Simulator> Backend<Vec<ActionOp>, Result<Vec<Option<bool>>, String>>
    for GateActionSimulator<S>
{
    fn execute(&mut self, ops: Vec<ActionOp>) -> Result<Vec<Option<bool>>, String> {
        self.0.run(&ops)
    }
}

/// One operation of a [`RecordedCircuit`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RecordedOp {
    /// A Clifford gate, by its QIR name (`"h"`, `"cx"`, ...).
    Gate {
        /// The gate's QIR name.
        name: &'static str,
        /// Its qubits, in order.
        qubits: Vec<QubitID>,
    },
    /// A Z measurement, the circuit's measurement `index`.
    Measure {
        /// The measured qubit.
        qubit: QubitID,
        /// The measurement's place among the circuit's measurements.
        index: usize,
    },
    /// A reset to `|0⟩`.
    Reset(QubitID),
}

/// The fixed circuit a [`CircuitRecorder`] recorded.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct RecordedCircuit {
    /// The operations, in order.
    pub ops: Vec<RecordedOp>,
    /// The positions in [`Self::ops`] of the gates that run without noise.
    pub noiseless: Vec<usize>,
    /// The qubits the circuit uses.
    pub qubits: usize,
    /// The measurements it makes.
    pub measurements: usize,
}

/// The gates that may run without noise in a [`RecordedCircuit`].
const NOISELESS_GATES: [&str; 9] = ["x", "y", "z", "h", "s", "s_adj", "cx", "cy", "cz"];

/// The most operations a [`RecordedCircuit`] holds.
const MAX_RECORDED_OPS: usize = 100_000;

/// The most qubits a [`RecordedCircuit`] adds for released qubits (see
/// [`CircuitRecorder::new`]).
const MAX_FRESH_QUBITS: usize = 1024;

/// Records a fixed circuit as a [`GateTarget`].
struct Recording {
    circuit: RecordedCircuit,
    noisy_reset: bool,
    /// Released qubits whose reset waits for their next use.
    pending: FxHashSet<QubitID>,
    /// The circuit qubit that stands for each moved backend qubit.
    moved: FxHashMap<QubitID, QubitID>,
    fresh: usize,
}

impl Recording {
    fn push(&mut self, op: RecordedOp) -> Result<(), String> {
        if self.circuit.ops.len() >= MAX_RECORDED_OPS {
            return Err(format!(
                "the circuit has more than {MAX_RECORDED_OPS} operations"
            ));
        }
        self.circuit.ops.push(op);
        Ok(())
    }

    /// The circuit qubit of backend qubit `q`, used for an operation other
    /// than a reset: a pending qubit moves to a fresh one, in `|0⟩`.
    fn target(&mut self, q: QubitID) -> Result<QubitID, String> {
        if self.pending.remove(&q) {
            if self.fresh >= MAX_FRESH_QUBITS {
                return Err(format!(
                    "the circuit reuses more than {MAX_FRESH_QUBITS} released qubits without preparing them"
                ));
            }
            self.moved.insert(q, self.circuit.qubits);
            self.circuit.qubits += 1;
            self.fresh += 1;
        }
        Ok(self.placed(q))
    }

    fn placed(&self, q: QubitID) -> QubitID {
        self.moved.get(&q).copied().unwrap_or(q)
    }
}

impl GateTarget for Recording {
    fn apply(&mut self, gate: Gate, noisy: bool) -> Result<(), String> {
        let (name, qubits) = gate
            .clifford()
            .ok_or_else(|| "a rotation gate cannot be recorded".to_string())?;
        if !noisy {
            if !NOISELESS_GATES.contains(&name) {
                return Err(format!("a noiseless `{name}` cannot be recorded"));
            }
            self.circuit.noiseless.push(self.circuit.ops.len());
        }
        let qubits = qubits
            .into_iter()
            .map(|q| self.target(q))
            .collect::<Result<_, _>>()?;
        self.push(RecordedOp::Gate { name, qubits })
    }

    fn measure(&mut self, q: QubitID, noisy: bool) -> Result<Option<bool>, String> {
        if !noisy {
            return Err("a noiseless measurement cannot be recorded".to_string());
        }
        let qubit = self.target(q)?;
        let index = self.circuit.measurements;
        self.push(RecordedOp::Measure { qubit, index })?;
        self.circuit.measurements += 1;
        Ok(Some(false))
    }

    fn reset(&mut self, q: QubitID, noisy: bool) -> Result<(), String> {
        if !noisy && self.noisy_reset {
            self.pending.insert(q);
            return Ok(());
        }
        self.pending.remove(&q);
        self.push(RecordedOp::Reset(self.placed(q)))
    }

    fn branch(&mut self) -> Result<(), String> {
        Err("a step that depends on a measurement outcome cannot be recorded".to_string())
    }
}

/// An [`ActionBackend`](qodec_runtime_interface::ActionBackend) that
/// records, instead of running, the gates a [`GateActionSimulator`] would
/// run, as one fixed circuit: a measurement is `false`, and a step that
/// depends on an outcome is an error. So are rotations, and the noiseless
/// gates and measurements that a circuit of noisy QIR gates can't express
/// (see [`RecordedCircuit::noiseless`]).
pub struct CircuitRecorder(Lowering<Recording>);

impl CircuitRecorder {
    /// A recorder for at most `qubits` qubits at once.
    ///
    /// If `noisy_reset`, a circuit's resets sample noise, so a released
    /// qubit, which is reset without noise, isn't reset: its next use
    /// prepares it, with a noisy reset, or else moves to a fresh qubit.
    #[must_use]
    pub fn new(qubits: usize, noisy_reset: bool) -> Self {
        let target = Recording {
            circuit: RecordedCircuit {
                qubits,
                ..RecordedCircuit::default()
            },
            noisy_reset,
            pending: FxHashSet::default(),
            moved: FxHashMap::default(),
            fresh: 0,
        };
        Self(Lowering::new(target, qubits))
    }

    /// The circuit recorded so far.
    #[must_use]
    pub fn circuit(&self) -> &RecordedCircuit {
        &self.0.target.circuit
    }

    /// The circuit qubit that holds backend qubit `q` now. A released qubit
    /// whose reset waits moves to a fresh qubit (see [`Self::new`]).
    pub fn qubit(&mut self, q: QubitID) -> Result<QubitID, String> {
        self.0.target.target(q)
    }
}

impl Backend<Vec<ActionOp>, Result<Vec<Option<bool>>, String>> for CircuitRecorder {
    fn execute(&mut self, ops: Vec<ActionOp>) -> Result<Vec<Option<bool>>, String> {
        self.0.run(&ops)
    }
}

/// The single gate that `gate`, on `qubits`, is.
fn named_gate(gate: &Clifford, qubits: &[QubitID]) -> Option<Gate> {
    match qubits {
        [q] => ONE_QUBIT
            .iter()
            .find(|(name, _)| Clifford::named(name, 1).as_ref() == Some(gate))
            .map(|(_, make)| make(*q)),
        [_, _] => TWO_QUBIT.iter().find_map(|(name, make)| {
            let named = Clifford::named(name, 2)?;
            [[0, 1], [1, 0]]
                .into_iter()
                .find(|order| named.embed(order, 2) == *gate)
                .map(|order| make(qubits[order[0]], qubits[order[1]]))
        }),
        _ => None,
    }
}

/// The gates that map `p` to Z on its last qubit, up to sign, and that qubit:
/// each qubit's basis to Z, then their parity onto the last one.
fn basis(p: &Pauli) -> (Vec<Gate>, QubitID) {
    let terms = p.terms();
    let pivot = terms[terms.len() - 1].0;
    let mut gates = Vec::new();
    for &(q, op) in terms {
        if op == PauliOp::Y {
            gates.push(Gate::SAdj(q));
        }
        if op != PauliOp::Z {
            gates.push(Gate::H(q));
        }
    }
    gates.extend(
        terms[..terms.len() - 1]
            .iter()
            .map(|&(q, _)| Gate::Cx(q, pivot)),
    );
    (gates, pivot)
}

/// The inverse of a basis change.
fn adjoint(gates: &[Gate]) -> Vec<Gate> {
    gates
        .iter()
        .rev()
        .map(|&g| match g {
            Gate::SAdj(q) => Gate::S(q),
            Gate::S(q) => Gate::SAdj(q),
            g => g,
        })
        .collect()
}

/// A Pauli's (X, Z) bits per qubit, up to sign.
type Bits = BTreeMap<QubitID, (bool, bool)>;

fn bits(p: &Pauli) -> Bits {
    p.terms()
        .iter()
        .map(|&(q, op)| (q, (op.has_x(), op.has_z())))
        .collect()
}

/// The bits of a Pauli after a basis change, up to sign.
fn conjugate(mut bits: Bits, basis: &[Gate]) -> Bits {
    for &gate in basis {
        match gate {
            Gate::Cx(control, target) => {
                let (cx, cz) = bits.get(&control).copied().unwrap_or_default();
                let (tx, tz) = bits.get(&target).copied().unwrap_or_default();
                bits.insert(control, (cx, cz != tz));
                bits.insert(target, (tx != cx, tz));
            }
            Gate::H(q) => {
                let (x, z) = bits.get(&q).copied().unwrap_or_default();
                bits.insert(q, (z, x));
            }
            Gate::S(q) | Gate::SAdj(q) => {
                let (x, z) = bits.get(&q).copied().unwrap_or_default();
                bits.insert(q, (x, z != x));
            }
            _ => unreachable!("a basis change is made of h, s, s_adj and cx"),
        }
    }
    bits
}

fn commute(a: &Pauli, b: &Pauli) -> bool {
    a.terms()
        .iter()
        .filter(|&&(q, op)| b.get(q).is_some_and(|other| other != op))
        .count()
        % 2
        == 0
}

/// A Pauli that anticommutes with `p` and commutes with each of `previous`
/// that commutes with `p`, as far as they agree.
fn recovery(p: &Pauli, previous: &[&Pauli]) -> Pauli {
    // Variable 2q is the recovery's X on q, and 2q + 1 its Z.
    let commutation = |op: &Pauli| -> BTreeSet<usize> {
        let mut vars = BTreeSet::new();
        for &(q, o) in op.terms() {
            if o.has_z() {
                vars.insert(2 * q);
            }
            if o.has_x() {
                vars.insert(2 * q + 1);
            }
        }
        vars
    };
    let mut system = BinarySystem::default();
    system.add(commutation(p), true);
    for c in previous {
        if commute(c, p) {
            system.add(commutation(c), false);
        }
    }
    let values = system.solution();
    let value = |v: usize| values.get(&v).copied().unwrap_or(false);
    let qubits: BTreeSet<QubitID> = p
        .support()
        .chain(previous.iter().flat_map(|c| c.support()))
        .collect();
    let terms = qubits
        .into_iter()
        .filter_map(|q| match (value(2 * q), value(2 * q + 1)) {
            (true, false) => Some((q, PauliOp::X)),
            (true, true) => Some((q, PauliOp::Y)),
            (false, true) => Some((q, PauliOp::Z)),
            (false, false) => None,
        })
        .collect();
    Pauli::new(false, terms).unwrap_or_default()
}

/// Parity equations over GF(2), solved as Python's `BinarySystem` does: each
/// row keeps its smallest variable as pivot, and a solution sets free
/// variables to 0. An equation that contradicts the earlier ones is dropped.
#[derive(Default)]
struct BinarySystem {
    rows: Vec<(usize, BTreeSet<usize>, bool)>,
}

impl BinarySystem {
    fn add(&mut self, mut vars: BTreeSet<usize>, mut constant: bool) {
        for (pivot, row, c) in &self.rows {
            if vars.contains(pivot) {
                vars = vars.symmetric_difference(row).copied().collect();
                constant ^= c;
            }
        }
        if let Some(&pivot) = vars.first() {
            self.rows.push((pivot, vars, constant));
        }
    }

    fn solution(&self) -> BTreeMap<usize, bool> {
        let mut values = BTreeMap::new();
        for (pivot, row, constant) in self.rows.iter().rev() {
            let rest = row.iter().filter(|&&v| v != *pivot).fold(false, |acc, v| {
                acc ^ values.get(v).copied().unwrap_or(false)
            });
            values.insert(*pivot, constant ^ rest);
        }
        values
    }
}
