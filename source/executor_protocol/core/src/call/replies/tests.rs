use crate::fakes::{FakeGateSet, FakeMarkSet, FakeMarkStatus};
use crate::{Replies, Reply};

/// An adapter joining the replies of two calls below appends the second
/// after the first, as the second call's replies hold it: readouts and
/// statuses keep the order of the calls.
#[test]
fn extending_appends_a_reply_after_what_the_replies_hold() {
    let mut joined = Replies::<FakeMarkSet> {
        readouts: vec![()],
        statuses: vec![FakeMarkStatus(1)],
    };
    let second = Replies::<FakeMarkSet> {
        readouts: vec![(), ()],
        statuses: vec![FakeMarkStatus(2), FakeMarkStatus(4)],
    };

    joined.extend(second.reply());

    assert_eq!(
        (joined.readouts.len(), joined.statuses),
        (
            3,
            vec![FakeMarkStatus(1), FakeMarkStatus(2), FakeMarkStatus(4)]
        )
    );
}

/// A set whose status is `()` reports none, so its replies hold no status
/// even when extended with a reply that carries some: the composition
/// counts no status for it.
#[test]
fn a_set_reporting_no_status_keeps_none_when_extended() {
    let mut joined = Replies::<FakeGateSet>::default();

    joined.extend(Reply {
        readouts: &[true, false],
        statuses: &[(), ()],
    });

    assert_eq!(
        (joined.readouts, joined.statuses.len()),
        (vec![true, false], 0)
    );
}
