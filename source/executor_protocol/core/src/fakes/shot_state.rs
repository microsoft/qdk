//! One shot's state for the fakes: qubits that are 0, 1 or random until
//! read, and the draws, from the shot's seed, that decide them.
//!
//! The simulator and the coin flipper keep one per shot, so that a shot's
//! readouts depend on its seed alone, as a replaying simulator's do. That
//! is what lets tests compare the records of two compositions or two
//! groupings of the same shots.
//!
//! Also here: [`FakeQubits`], the qubits, and [`FakeShotRng`], the draws.

use crate::Seed;

use super::FakeGate;

/// Each qubit 0, 1, or random until a gate reads it: enough for the toys'
/// circuits (Bell pairs, repetition codes, coin flips).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct FakeQubits {
    /// Each qubit's value, as a bit, once decided.
    bits: u64,
    /// Which qubits are random until read, as bits.
    random: u64,
}

impl FakeQubits {
    /// The qubit `gate` reads that is still random, which a draw must decide
    /// first.
    pub fn undecided(&self, gate: FakeGate) -> Option<u32> {
        let read = match gate {
            FakeGate::Cx(control, _) => control,
            FakeGate::Mz(qubit) => qubit,
            FakeGate::Reset(_) | FakeGate::X(_) | FakeGate::H(_) => return None,
        };
        (self.random & (1 << read) != 0).then_some(read)
    }

    /// Sets `qubit` to `value`, no longer random.
    pub fn decide(&mut self, qubit: u32, value: bool) {
        self.random &= !(1 << qubit);
        self.bits = (self.bits & !(1 << qubit)) | (u64::from(value) << qubit);
    }

    /// Applies `gate`, once no qubit it reads is undecided.
    pub fn apply(&mut self, gate: FakeGate) -> Option<bool> {
        match gate {
            FakeGate::Reset(qubit) => self.decide(qubit, false),
            FakeGate::X(qubit) => self.bits ^= 1 << qubit,
            FakeGate::H(qubit) => self.random |= 1 << qubit,
            FakeGate::Cx(control, target) => self.bits ^= ((self.bits >> control) & 1) << target,
            FakeGate::Mz(qubit) => return Some(self.bits & (1 << qubit) != 0),
        }
        None
    }
}

/// A shot's stream of draws, from its seed: the same seed, the same draws.
#[derive(Clone, Debug)]
pub struct FakeShotRng(u64);

impl FakeShotRng {
    /// The draws from `seed`.
    pub fn new(seed: u64) -> Self {
        Self(seed)
    }

    /// The next draw.
    pub fn next(&mut self) -> u64 {
        self.0 = Seed(self.0).derive(0).0;
        self.0
    }

    /// The next draw as a fair coin.
    pub fn coin(&mut self) -> bool {
        self.next() & 1 == 1
    }
}

/// One shot's qubits and its draws, seeded by the shot's own seed.
#[derive(Clone, Debug)]
pub struct FakeShotState {
    /// Its qubits.
    qubits: FakeQubits,
    /// The draws that decide its random qubits.
    rng: FakeShotRng,
}

impl FakeShotState {
    /// A shot with every qubit 0, drawing from `seed`.
    pub fn new(seed: u64) -> Self {
        Self {
            qubits: FakeQubits::default(),
            rng: FakeShotRng::new(seed),
        }
    }

    /// Applies `gate`, drawing first any qubit it reads that is random;
    /// the readout, when `gate` reads one.
    pub fn apply(&mut self, gate: FakeGate) -> Option<bool> {
        if let Some(qubit) = self.qubits.undecided(gate) {
            let value = self.rng.coin();
            self.qubits.decide(qubit, value);
        }
        self.qubits.apply(gate)
    }
}
