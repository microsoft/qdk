// Copyright (c) Microsoft Corporation.
// Licensed under the MIT License.

//! A context as data: cloned, resumed in any order, moved to another
//! thread.

use super::{answers, built, records};
use crate::MeasurementResult::{One, Zero};
use crate::OutputRecord;
use crate::bytecode::AdaptiveProgram;
use crate::bytecode::encoding::{OP_READ_RESULT, OPID_MZ};
use crate::qir::test_utils::{measure, program, read, record_bool, record_result, ret};
use crate::qir::{QirMachine, QirOutcome, QirReadout, QirShotContext, QirStop};

/// A program of two batches: a measurement read and recorded as a `Bool`,
/// then a second measurement, recorded.
fn two_batches() -> AdaptiveProgram<u64> {
    program(&[&[
        measure(OPID_MZ, 0, 0),
        read(OP_READ_RESULT, 0, 0),
        record_bool(0),
        measure(OPID_MZ, 1, 1),
        record_result(1),
        ret(),
    ]])
}

/// A context of [`two_batches`] cloned between its two batches, both
/// answered alike, and another clone answered otherwise.
#[test]
fn a_cloned_context_runs_on_as_the_original_would() {
    let program = built(&two_batches());
    let machine = QirMachine::new(&program);
    let finish = |context: &mut _, first, second| {
        machine
            .resume(
                context,
                &[QirOutcome {
                    result: 0,
                    value: first,
                }],
            )
            .expect("the first batch is answered");
        match machine.resume(
            context,
            &[QirOutcome {
                result: 1,
                value: second,
            }],
        ) {
            Ok(QirStop::Ended(records)) => records.to_vec(),
            stop => panic!("the context runs on: {stop:?}"),
        }
    };
    let mut original = machine.start_shot();
    machine
        .resume(&mut original, &[])
        .expect("a context starts");
    let mut clone = original.clone();
    let mut other = original.clone();
    let records = finish(&mut original, QirReadout::One, QirReadout::Zero);
    assert_eq!(
        records,
        [OutputRecord::Bool(true), OutputRecord::Result(Zero)]
    );
    assert_eq!(
        finish(&mut clone, QirReadout::One, QirReadout::Zero),
        records
    );
    assert_eq!(
        finish(&mut other, QirReadout::Zero, QirReadout::One),
        [OutputRecord::Bool(false), OutputRecord::Result(One)]
    );
}

/// Two contexts of [`two_batches`], one answered `One` and the other `Zero`,
/// resumed in turn, the second first.
#[test]
fn contexts_resumed_in_any_order_run_as_each_would_alone() {
    let bytecode = two_batches();
    let program = built(&bytecode);
    let machine = QirMachine::new(&program);
    let answer = [QirReadout::One, QirReadout::Zero];
    let mut contexts = [machine.start_shot(), machine.start_shot()];
    let mut outcomes = [Vec::new(), Vec::new()];
    let mut ended = [None, None];
    while ended.iter().any(Option::is_none) {
        for index in [1, 0] {
            if ended[index].is_some() {
                continue;
            }
            match machine
                .resume(&mut contexts[index], &outcomes[index])
                .expect("the context does not trap")
            {
                QirStop::Batch(batch) => outcomes[index] = answers(batch, |_| answer[index]),
                QirStop::Ended(done) => ended[index] = Some(done.to_vec()),
            }
        }
    }
    assert_eq!(
        ended,
        answer.map(|outcome| Some(records(&bytecode, |_| outcome)))
    );
}

/// A resumer whose worker threads resume their contexts on one machine,
/// shared by reference, and hand a context from one thread to another:
/// the compiler accepts both.
#[test]
fn a_machine_may_be_shared_and_a_context_moved_between_threads() {
    fn shareable<T: Sync>() {}
    fn sendable<T: Send>() {}
    shareable::<QirMachine<'_>>();
    sendable::<QirShotContext>();
}
