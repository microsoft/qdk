use super::PendingCall;
use crate::fakes::{FakeMark, FakeMarkSet, FakeMarkStatus, shots};
use crate::protocol_contract::ProtocolContract;
use crate::{Batch, ErrorKind, Replies, Retry};

/// Replies holding `readouts` readouts and `statuses` statuses.
fn holding(readouts: usize, statuses: usize) -> Replies<FakeMarkSet> {
    let mut replies = Replies::default();
    replies.readouts.resize(readouts, ());
    replies.statuses.resize(statuses, FakeMarkStatus(0));
    replies
}

/// A scenario: what it does, the call made, the replies it is made on, and the
/// kind of error it gets, if any.
type Scenario<'a> = (
    &'a str,
    &'a [Batch<'a, FakeMarkSet>],
    Replies<FakeMarkSet>,
    Option<ErrorKind>,
);

/// A pending call is resumed only by itself, on replies that kept what they
/// held when it was left: a call with another count of batches or of shots
/// is another call, refused for good; replies holding fewer readouts or
/// statuses lost part of the call's reply, a failure. Each error names the
/// contract. The call left pending is mark 0 on two shots, on replies
/// holding one readout and one status; replies holding more pass, as the
/// executor may append to them meanwhile.
#[test]
fn a_pending_call_is_resumed_only_by_itself_on_replies_that_kept_what_they_held() {
    let (two, one) = (shots(2), shots(1));
    let mark = [FakeMark(0)];
    let pending = [Batch::new(&two, &mark)];
    let left = PendingCall::left(&pending, &holding(1, 1));
    let scenarios: [Scenario<'_>; 7] = [
        ("the pending call", &pending, holding(1, 1), None),
        ("the pending call, on more", &pending, holding(2, 2), None),
        (
            "fewer shots",
            &[Batch::new(&one, &mark)],
            holding(1, 1),
            Some(ErrorKind::Refused(Retry::Never)),
        ),
        (
            "its shots in two batches",
            &[Batch::new(&two[..1], &mark), Batch::new(&two[1..], &mark)],
            holding(1, 1),
            Some(ErrorKind::Refused(Retry::Never)),
        ),
        (
            "one more batch",
            &[Batch::new(&two, &mark), Batch::new(&one, &mark)],
            holding(1, 1),
            Some(ErrorKind::Refused(Retry::Never)),
        ),
        (
            "replies lost a readout",
            &pending,
            holding(0, 1),
            Some(ErrorKind::Failed),
        ),
        (
            "replies lost a status",
            &pending,
            holding(1, 0),
            Some(ErrorKind::Failed),
        ),
    ];

    for (scenario, call, replies, expected) in scenarios {
        match left.resumed_by(call, &replies) {
            Ok(()) => assert_eq!(expected, None, "{scenario}"),
            Err(error) => {
                assert_eq!(Some(error.kind), expected, "{scenario}: {error}");
                assert!(
                    ProtocolContract::OneCallAtATime.is_named_in(&error.message),
                    "{scenario}: {error}"
                );
            }
        }
    }
}
