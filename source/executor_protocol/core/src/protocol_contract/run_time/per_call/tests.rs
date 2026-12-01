use super::{check_call_within_limit, expected_readouts};
use crate::fakes::{FakeGate, FakeGateSet, shots};
use crate::protocol_contract::ProtocolContract;
use crate::{Batch, ErrorKind, InstructionSet, ProtocolError, Retry, ShotId};
use serde::{Deserialize, Serialize};
use std::num::NonZeroUsize;

/// The two qubits' gates every test checks against.
fn two_qubits() -> FakeGateSet {
    FakeGateSet::all(2)
}

/// A measurement of a qubit the set lacks.
const OUTSIDE_SET: [FakeGate; 1] = [FakeGate::Mz(7)];

/// Two measurements in the set: two readouts a shot.
const MEASURE_BOTH: [FakeGate; 2] = [FakeGate::Mz(0), FakeGate::Mz(1)];

/// A batch measuring qubit 0 on `shots`.
fn on(shots: &[ShotId]) -> Batch<'_, FakeGateSet> {
    Batch::new(shots, &[FakeGate::Mz(0)])
}

/// Whether `result` is the refusal never to retry of an instruction the
/// set rejects, naming the contract.
fn is_rejected<T>(result: Result<T, ProtocolError>) -> bool {
    result.is_err_and(|error| {
        error.kind == ErrorKind::Refused(Retry::Never)
            && ProtocolContract::CheckedInstructions.is_named_in(&error.message)
    })
}

/// A call and the readouts the call checks expect of it.
struct Counted<'a> {
    name: &'static str,
    call: &'a [Batch<'a, FakeGateSet>],
    expected: usize,
}

/// A call's expected readouts count all its batches, checked and
/// unchecked: a batch's readouts a shot, times its shots.
#[test]
fn a_calls_readouts_count_every_batch() {
    let (two, three) = (shots(2), shots(3));
    let both_on_two = Batch::new(&two, &MEASURE_BOTH);
    let first_on_three = Batch::new(&three, &MEASURE_BOTH[..1]);
    let set = two_qubits();
    let counted = [
        Counted {
            name: "one checked batch",
            call: &[both_on_two.checked()],
            expected: 4,
        },
        Counted {
            name: "mixed",
            call: &[first_on_three, both_on_two.checked()],
            expected: 7,
        },
        Counted {
            name: "empty",
            call: &[],
            expected: 0,
        },
    ];
    for Counted {
        name,
        call,
        expected,
    } in counted
    {
        assert_eq!(expected_readouts(&set, call), Ok(expected), "{name}");
    }
}

/// The gates, each measurement's `check` counting two readouts where
/// `readouts` counts one, a set breaking `check`'s contract so that the two
/// counts tell apart.
#[derive(Clone, Serialize, Deserialize)]
struct FakeDoubledCheckCountSet(FakeGateSet);

impl InstructionSet for FakeDoubledCheckCountSet {
    type Instruction = FakeGate;
    type Readout = bool;
    type Status = ();

    fn readouts(&self, gate: &FakeGate) -> usize {
        self.0.readouts(gate)
    }

    fn check(&self, gate: &FakeGate) -> Result<usize, String> {
        self.0.check(gate).map(|readouts| 2 * readouts)
    }
}

/// A checked batch is counted by the set's `check`, which validates and
/// counts each instruction in one pass; any other batch by its `readouts`.
/// Here `check` counts two readouts a measurement and `readouts` one, so a
/// checked call of one measurement on two shots expects 4 readouts, and the
/// same batch unchecked beside it adds 2.
#[test]
fn a_checked_batch_is_counted_by_the_sets_check() {
    let two = shots(2);
    let first_on_two = Batch::new(&two, &MEASURE_BOTH[..1]);
    let set = FakeDoubledCheckCountSet(two_qubits());

    assert_eq!(expected_readouts(&set, &[first_on_two.checked()]), Ok(4));
    assert_eq!(
        expected_readouts(&set, &[first_on_two, first_on_two.checked()]),
        Ok(6)
    );
}

/// A checked batch with an instruction the set rejects is refused never to
/// retry, naming the contract, alone or beside other batches. Only the
/// checked batches' instructions are checked: a sender trusts the batches
/// it built itself and marks those it relays from a user, so an unmarked
/// batch naming a qubit the set lacks passes.
#[test]
fn only_a_checked_batch_outside_the_set_is_refused() {
    let two = shots(2);
    let first_on_two = Batch::new(&two, &MEASURE_BOTH[..1]);
    let outside = Batch::new(&two, &OUTSIDE_SET);
    let set = two_qubits();

    assert!(is_rejected(expected_readouts(&set, &[outside.checked()])));
    assert!(is_rejected(expected_readouts(
        &set,
        &[first_on_two, outside.checked()]
    )));
    assert!(
        expected_readouts(&set, &[outside, first_on_two.checked()]).is_ok(),
        "an unchecked batch outside the set passes"
    );
}

/// A call fits an executor's limit on shots per call when it holds at most
/// that many distinct shots, a shot counted once however many batches hold
/// it, as `CallLimits` says. Over it, the call is refused never to retry,
/// naming the contract and the facilities' call-splitting adapter. With a
/// limit of two:
/// - shots 0 and 1 fit: in one batch; in two batches each holding both,
///   as a driver's call over one list of shots is; in two batches holding
///   them in other orders; and in one batch naming shot 1 twice;
/// - shots 0, 1 and 2 do not: in one batch; in two batches each holding
///   all three; with shot 2 in a second batch; with shot 2 in a third
///   batch, or in a middle one, beside two batches holding 0 and 1; or in
///   two batches of two shots each.
#[test]
fn a_call_fits_the_limit_only_with_at_most_that_many_distinct_shots() {
    let (both, three, last) = (shots(2), shots(3), [ShotId(2)]);
    let (reversed, twice) = ([ShotId(1), ShotId(0)], [ShotId(0), ShotId(1), ShotId(1)]);
    let later_two = [ShotId(1), ShotId(2)];
    let rows: [(&str, &[Batch<'_, FakeGateSet>], bool); 10] = [
        ("two shots", &[on(&both)], true),
        ("two shots in two batches", &[on(&both), on(&both)], true),
        ("two shots in two orders", &[on(&both), on(&reversed)], true),
        ("a shot twice in one batch", &[on(&twice)], true),
        ("three shots", &[on(&three)], false),
        (
            "three shots in two batches",
            &[on(&three), on(&three)],
            false,
        ),
        (
            "a third shot in a second batch",
            &[on(&both), on(&last)],
            false,
        ),
        (
            "a third shot in a third batch",
            &[on(&both), on(&both), on(&last)],
            false,
        ),
        (
            "a third shot in a middle batch",
            &[on(&both), on(&last), on(&both)],
            false,
        ),
        (
            "three shots in two batches of two",
            &[on(&both), on(&later_two)],
            false,
        ),
    ];
    let limit = NonZeroUsize::new(2).expect("two is not zero");
    for (scenario, call, fits) in rows {
        match check_call_within_limit(call, limit) {
            Ok(()) => assert!(fits, "{scenario}: over the limit"),
            Err(error) => {
                assert!(!fits, "{scenario}: within the limit: {error}");
                assert_eq!(error.kind, ErrorKind::Refused(Retry::Never), "{scenario}");
                assert!(
                    ProtocolContract::CallWithinLimit.is_named_in(&error.message)
                        && error.message.contains("call-splitting adapter"),
                    "{scenario}: {error}"
                );
            }
        }
    }
}
