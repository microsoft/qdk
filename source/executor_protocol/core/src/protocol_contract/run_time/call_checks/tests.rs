use std::task::Poll;

use super::CallChecks;
use crate::fakes::{FakeGate, FakeGateSet, FakeMark, FakeMarkSet, FakeMarkStatus, shots};
use crate::protocol_contract::ProtocolContract;
use crate::{Batch, ErrorKind, ProtocolError, Replies, Retry};

/// Two measurements: two readouts a shot.
const MEASURE_BOTH: [FakeGate; 2] = [FakeGate::Mz(0), FakeGate::Mz(1)];

/// The two qubits' gates every call is checked against.
fn two_qubits() -> FakeGateSet {
    FakeGateSet::all(2)
}

/// Replies holding `readouts` readouts.
fn holding(readouts: usize) -> Replies<FakeGateSet> {
    let mut replies = Replies::default();
    append(&mut replies, readouts);
    replies
}

/// Appends `readouts` readouts to `replies`, as a part's work does.
fn append(replies: &mut Replies<FakeGateSet>, readouts: usize) {
    replies
        .readouts
        .resize(replies.readouts.len() + readouts, false);
}

/// Whether `result` is a failure naming `contract`.
fn fails_naming(result: Poll<Result<(), ProtocolError>>, contract: ProtocolContract) -> bool {
    matches!(result, Poll::Ready(Err(error))
        if error.kind == ErrorKind::Failed && contract.is_named_in(&error.message))
}

/// The checks cover a call holding a checked batch, and any call while a
/// checked call is pending, which that call must be; not an unchecked call
/// otherwise, which no check slows.
#[test]
fn the_checks_cover_checked_calls_and_any_call_while_one_is_pending() {
    let two = shots(2);
    let unchecked: [Batch<'_, FakeGateSet>; 1] = [Batch::new(&two, &MEASURE_BOTH)];
    let checked = [Batch::new(&two, &MEASURE_BOTH).checked()];
    let mut replies = holding(0);
    let mut checks = CallChecks::default();

    assert!(!checks.cover(&unchecked), "an unchecked call");
    assert!(checks.cover(&checked), "a checked call");

    checks
        .before(&two_qubits(), &checked, &replies)
        .expect("a call in the set passes");
    append(&mut replies, 1);
    assert!(checks.after(&checked, &replies, Poll::Pending).is_pending());
    assert!(
        checks.cover(&unchecked),
        "an unchecked call while a checked call is pending"
    );
}

/// A checked call's reply holds the readouts its batches give, counted from
/// where the replies ended at its first `execute`, across a `Pending`: the
/// replies held one readout before; a call of two shots measuring two
/// qubits gives four. Fewer or more fails naming the contract.
#[test]
fn a_checked_calls_reply_holds_its_readouts_from_where_it_started() {
    let two = shots(2);
    let call = [Batch::new(&two, &MEASURE_BOTH).checked()];
    for (before_pending, after_pending, counted_right) in
        [(2, 2, true), (2, 1, false), (2, 3, false), (0, 4, true)]
    {
        let scenario = format!("{before_pending} then {after_pending} readouts");
        let mut replies = holding(1);
        let mut checks = CallChecks::default();
        checks
            .before(&two_qubits(), &call, &replies)
            .expect("a call in the set passes");
        append(&mut replies, before_pending);
        assert!(checks.after(&call, &replies, Poll::Pending).is_pending());

        checks
            .before(&two_qubits(), &call, &replies)
            .expect("the pending call, called again, passes");
        append(&mut replies, after_pending);
        let result = checks.after(&call, &replies, Poll::Ready(Ok(())));
        if counted_right {
            assert_eq!(result, Poll::Ready(Ok(())), "{scenario}");
        } else {
            assert!(
                fails_naming(result, ProtocolContract::ReadoutCount),
                "{scenario}"
            );
        }
    }
}

/// A checked call's reply holds one status per shot when its set reports
/// them: a call of two shots, with one, two or three statuses appended.
#[test]
fn a_checked_calls_reply_holds_one_status_per_shot() {
    let two = shots(2);
    let mark = [FakeMark(1)];
    let call = [Batch::new(&two, &mark).checked()];
    let set = FakeMarkSet { marks: 1 };
    for (statuses, counted_right) in [(2, true), (1, false), (3, false)] {
        let mut replies = Replies::<FakeMarkSet>::default();
        let mut checks = CallChecks::default();
        checks
            .before(&set, &call, &replies)
            .expect("a call of marks reads nothing");
        replies.statuses.resize(statuses, FakeMarkStatus(1));
        let result = checks.after(&call, &replies, Poll::Ready(Ok(())));
        if counted_right {
            assert_eq!(result, Poll::Ready(Ok(())), "{statuses} statuses");
        } else {
            assert!(
                fails_naming(result, ProtocolContract::OneStatusPerShot),
                "{statuses} statuses"
            );
        }
    }
}

/// While a checked call is pending, another call is refused for good,
/// naming the contract, and the pending call stays pending: called again,
/// it passes and its reply is counted as before.
#[test]
fn a_call_while_a_checked_call_is_pending_must_be_it() {
    let (two, one) = (shots(2), shots(1));
    let call = [Batch::new(&two, &MEASURE_BOTH).checked()];
    let another = [Batch::new(&one, &MEASURE_BOTH)];
    let mut replies = holding(0);
    let mut checks = CallChecks::default();
    checks
        .before(&two_qubits(), &call, &replies)
        .expect("a call in the set passes");
    assert!(checks.after(&call, &replies, Poll::Pending).is_pending());

    let refusal = checks
        .before(&two_qubits(), &another, &replies)
        .expect_err("another call is refused");
    assert_eq!(refusal.kind, ErrorKind::Refused(Retry::Never), "{refusal}");
    assert!(
        ProtocolContract::OneCallAtATime.is_named_in(&refusal.message),
        "{refusal}"
    );

    checks
        .before(&two_qubits(), &call, &replies)
        .expect("the pending call, called again, passes");
    append(&mut replies, 4);
    assert_eq!(
        checks.after(&call, &replies, Poll::Ready(Ok(()))),
        Poll::Ready(Ok(()))
    );
}

/// How a checked call ends, given the checks, the call and its replies.
type Ending = fn(&mut CallChecks, &[Batch<'_, FakeGateSet>], &Replies<FakeGateSet>);

/// A checked call that fails, or is forgotten by its part's `finish`, ends:
/// the next call is a fresh one, counted from where it starts, though the
/// call before was pending.
#[test]
fn a_failed_or_forgotten_checked_call_ends() {
    let (two, one) = (shots(2), shots(1));
    let call = [Batch::new(&two, &MEASURE_BOTH).checked()];
    let next = [Batch::new(&one, &MEASURE_BOTH).checked()];
    let ends: [(&str, Ending); 2] = [
        ("an error", |checks, call, replies| {
            let error = ProtocolError::failed("the work failed");
            assert!(
                checks
                    .after(call, replies, Poll::Ready(Err(error)))
                    .is_ready()
            );
        }),
        ("a finish", |checks, _, _| checks.forget()),
    ];
    for (end, ending) in ends {
        let mut replies = holding(0);
        let mut checks = CallChecks::default();
        checks
            .before(&two_qubits(), &call, &replies)
            .expect("a call in the set passes");
        append(&mut replies, 1);
        assert!(checks.after(&call, &replies, Poll::Pending).is_pending());
        ending(&mut checks, &call, &replies);

        let unchecked: [Batch<'_, FakeGateSet>; 1] = [Batch::new(&one, &MEASURE_BOTH)];
        assert!(!checks.cover(&unchecked), "{end}");
        checks
            .before(&two_qubits(), &next, &replies)
            .unwrap_or_else(|error| panic!("{end}: a fresh call passes: {error}"));
        append(&mut replies, 2);
        assert_eq!(
            checks.after(&next, &replies, Poll::Ready(Ok(()))),
            Poll::Ready(Ok(())),
            "{end}"
        );
    }
}
