// Copyright (c) Microsoft Corporation.
// Licensed under the MIT License.

//! The replayed shot's rules: it gives each two-qubit call (a gate or a
//! joint measurement) each time the shot runs it, and none of a branch it
//! does not take nor on one qubit twice; it gives the same calls every
//! time; it replays at most its budget of calls, so a shot that would not
//! end still gives its calls; and a shot that traps gives the calls it ran
//! before the trap.

use crate::bytecode::encoding::{OPID_CX, OPID_H, OPID_MZY};
use crate::mps_simulator::qubit_order::shot_replay::for_each_replayed_two_qubit_call;
use crate::mps_simulator::test_utils::programs::{
    add, below, branch, gate1, gate2, gate2_from_registers, joint_measure, jump, mz, program,
    read_result, ret, set,
};
use crate::qir::QirProgram;

/// A shot gives each two-qubit call each time it runs it, in order, and
/// none of a branch it does not take, nor a gate on one qubit twice: a
/// loop runs `cx(0, 2)` three times, then a branch on a register holding 0
/// skips `cx(1, 2)`, and `cx(2, 2)`, `cx(0, 1)` and the joint measurement
/// `mzy(2, 1)` end the shot.
#[test]
fn a_two_qubit_call_is_given_each_time_the_shot_runs_it() {
    let (counter, again, flag) = (0, 1, 2);
    let (looped, skipped, last) = (1, 3, 4);
    let program = program(
        3,
        &[
            &[set(counter, 0), jump(looped)],
            &[
                gate2(OPID_CX, 0, 2),
                add(counter, counter, 1),
                below(again, counter, 3),
                branch(again, looped, 2),
            ],
            &[set(flag, 0), branch(flag, skipped, last)],
            &[gate2(OPID_CX, 1, 2), jump(last)],
            &[
                gate2(OPID_CX, 2, 2),
                gate2(OPID_CX, 0, 1),
                joint_measure(OPID_MZY, 2, 1, 0),
                ret(),
            ],
        ],
    );
    assert_eq!(
        replayed_calls(&program, usize::MAX),
        [(0, 2), (0, 2), (0, 2), (0, 1), (2, 1)]
    );
}

/// A replay gives the same calls every time, though they depend on what
/// it measures: 16 coins, each steering a `cx` onto qubits 0 and 1 or 0
/// and 2, give the same sequence twice, and both gates appear in it.
#[test]
fn a_replay_gives_the_same_calls_every_time() {
    let (counter, value, again) = (0, 1, 2);
    let (coin, one, zero, next) = (1, 2, 3, 4);
    let program = program(
        3,
        &[
            &[set(counter, 0), jump(coin)],
            &[
                gate1(OPID_H, 0),
                mz(0),
                read_result(value, 0),
                branch(value, one, zero),
            ],
            &[gate2(OPID_CX, 0, 1), jump(next)],
            &[gate2(OPID_CX, 0, 2), jump(next)],
            &[
                add(counter, counter, 1),
                below(again, counter, 16),
                branch(again, coin, 5),
            ],
            &[ret()],
        ],
    );
    let calls = replayed_calls(&program, usize::MAX);
    assert_eq!(calls.len(), 16, "a gate per coin");
    assert!(
        calls.contains(&(0, 1)) && calls.contains(&(0, 2)),
        "the coins read both values: {calls:?}"
    );
    assert_eq!(replayed_calls(&program, usize::MAX), calls);
}

/// A replay runs at most its budget of calls, part of a batch included,
/// so a shot that would not end still gives its calls: a loop of `mz(0)`
/// and `cx(0, 1)`, each pass a batch of two calls, never ends; a budget of
/// 11 calls gives five passes and the `mz` of a sixth, not its `cx`.
#[test]
fn a_replay_runs_at_most_its_budget_of_calls() {
    let endless = program(
        2,
        &[&[mz(0), gate2(OPID_CX, 0, 1), read_result(0, 0), jump(0)]],
    );
    assert_eq!(replayed_calls(&endless, 11), [(0, 1); 5]);
}

/// A shot that traps gives the calls it ran before the trap: `cx(0, 1)`
/// runs in the batch a read of its measurement ends, then a `cx` on qubit
/// 9 of a program of two traps.
#[test]
fn a_shot_that_traps_gives_the_calls_it_ran_before() {
    let (value, beyond) = (0, 1);
    let traps = program(
        2,
        &[&[
            gate2(OPID_CX, 0, 1),
            mz(0),
            read_result(value, 0),
            set(beyond, 9),
            gate2_from_registers(OPID_CX, beyond, value),
            ret(),
        ]],
    );
    assert_eq!(replayed_calls(&traps, usize::MAX), [(0, 1)]);
}

/// The two-qubit calls a replay of `program` gives, within `call_budget`.
fn replayed_calls(program: &QirProgram, call_budget: usize) -> Vec<(usize, usize)> {
    let mut calls = Vec::new();
    for_each_replayed_two_qubit_call(program, call_budget, |a, b| calls.push((a, b)));
    calls
}
