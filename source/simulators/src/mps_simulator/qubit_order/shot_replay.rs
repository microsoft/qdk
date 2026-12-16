// Copyright (c) Microsoft Corporation.
// Licensed under the MIT License.

//! The replayed shot: one shot of a program run on its classical part
//! alone, each measurement read from a coin, to learn which two-qubit
//! calls a shot runs ([`for_each_replayed_two_qubit_call`]).
//!
//! It exists so that the qubit order weighs the calls a shot runs on two
//! qubits, on the qubits it runs them on. A program that takes its qubits
//! from registers names them only when a shot reaches the call, and a loop
//! runs a call many times. Without the replay, the order would see
//! neither, and would scatter the qubits those calls join. For instance:
//!
//! - qdk-chemistry's phase estimation (SOSSA) reads most of its qubits
//!   from arrays in loops: for H₂, N₂ and benzene, the gates whose qubits
//!   the program names as constants are a third to a twentieth of the
//!   two-qubit gates a shot runs;
//! - a QFT over a register, a Trotter step looped over its terms, and a
//!   table lookup take their qubits from registers too.
//!
//! The replay's draws are not a shot's: a coin reads each measurement,
//! whatever the state, so a branch the replay takes may be rare in real
//! shots. That is safe, as the order changes a run's cost, not what its
//! shots record on an engine that does not truncate, up to rounding
//! (`qubit_order.rs`'s header).

#[cfg(test)]
mod tests;

use tensornet::sampling::SplitMix64;

use crate::qir::{QirCall, QirMachine, QirOutcome, QirProgram, QirReadout, QirStop};

/// The seed of the replay's coin. It is a constant, so that the order
/// depends on the program alone: every run of a program, at any seed,
/// starts with the same order, and so at the same cost.
const COIN_SEED: u64 = 0;

/// The quantum calls a replay runs at most. It bounds a replay whose coin
/// keeps a loop going that real shots leave at once. It is a count, not a
/// time, so that the order does not depend on the machine's speed. It
/// covers a whole shot of SOSSA's N₂ and benzene, about 7 million calls
/// each. It does not bound the classical work between calls, which every
/// shot of the program does too.
pub(super) const REPLAY_CALL_BUDGET: usize = 1 << 24;

/// Replays one shot of `program`, and calls `two_qubit_call` with the
/// qubits of each two-qubit call the shot runs (a two-qubit gate or a
/// joint measurement), in the order it runs them, each time it runs it. It
/// skips a call on one qubit twice. It stops once it has replayed
/// `call_budget` quantum calls, even within a batch. A shot that traps
/// gives the calls it ran before the trap.
///
/// The current implementation resumes one machine context as a resumer
/// would ([`QirMachine`]'s example), but runs no quantum state: it answers
/// each call that writes a result with one flip of the coin.
pub(super) fn for_each_replayed_two_qubit_call(
    program: &QirProgram,
    call_budget: usize,
    mut two_qubit_call: impl FnMut(usize, usize),
) {
    let machine = QirMachine::new(program);
    let mut context = machine.start_shot();
    let mut coin = SplitMix64::new(COIN_SEED);
    let mut outcomes = Vec::new();
    let mut calls_left = call_budget;
    while calls_left > 0 {
        let Ok(QirStop::Batch(batch)) = machine.resume(&mut context, &outcomes) else {
            // The shot ended, or trapped, which the run itself reports.
            return;
        };
        let replayed = &batch[..batch.len().min(calls_left)];
        calls_left -= replayed.len();
        outcomes.clear();
        for call in replayed {
            replay_call(call, &mut coin, &mut outcomes, &mut two_qubit_call);
        }
    }
}

/// Gives `two_qubit_call` the qubits of `call` when it is a gate or a
/// joint measurement on two distinct qubits, and adds to `outcomes` a flip
/// of `coin` when it writes a result.
fn replay_call(
    call: &QirCall,
    coin: &mut SplitMix64,
    outcomes: &mut Vec<QirOutcome>,
    two_qubit_call: &mut impl FnMut(usize, usize),
) {
    if let QirCall::Gate {
        qubits: (q1, Some(q2)),
        ..
    }
    | QirCall::JointMeasure {
        qubits: (q1, q2), ..
    } = *call
        && q1 != q2
    {
        two_qubit_call(q1 as usize, q2 as usize);
    }
    if let Some(result) = call.result() {
        outcomes.push(QirOutcome {
            result,
            value: flip(coin),
        });
    }
}

/// `Zero` or `One`, from the top bit of `coin`'s next value.
fn flip(coin: &mut SplitMix64) -> QirReadout {
    if coin.next_u64() >> 63 == 0 {
        QirReadout::Zero
    } else {
        QirReadout::One
    }
}
