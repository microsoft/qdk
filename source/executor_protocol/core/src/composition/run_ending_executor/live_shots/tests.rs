use std::panic::{self, AssertUnwindSafe};
use std::task::Poll;

use super::{LiveShots, RELEASE_GROUP, ShotRanges, release_groups};
use crate::composition::fakes::{FakeEndRecordingExecutor, FakeEnded};
use crate::fakes::{FakeGate, FakeGateSet, FakeSimulatorExecutor};
use crate::{Batch, ProtocolError, Retry, ShotId};

/// A run ends the listed shots it holds, in one call, and tells its
/// composition no other id: on a shared device, another id may be another
/// run's shot. The shots it did not end stay held, each once, and are ended
/// at the run's end. Each row holds the shots of some calls, then ends some
/// ids:
/// - from a few shots, an id never held, and shots each sent alone;
/// - from many shots: inside a held range, across a gap between held
///   ranges, from before one, out of order, after a later call on a shot
///   inside a held range, and after a later call over a held range and
///   past it;
/// - after the same shots were sent twice, as few or as many.
#[test]
fn ending_shots_ends_those_held_and_keeps_the_others() {
    let max = u32::MAX;
    let bulk: Vec<_> = (0..257).collect();
    let middle: Vec<_> = (10..=140).collect();
    let rows: [(&[&[u32]], &[u32]); 13] = [
        (&[&[0, 1, 2]], &[0, 1]),
        (&[&[0, 1]], &[1, 5]),
        (&[&[0], &[1]], &[0, 1]),
        (
            &[&[0, 1, 2, 7, 8, max - 1, max], &[2, 3, 4, 5, 6, 7]],
            &[3, 5, max],
        ),
        (&[&bulk], &[2, 129, 255]),
        (&[&bulk], &middle),
        (
            &[&[0, 1, 2, 3, 4, 8, 9, 10, 11, 12]],
            &[3, 4, 5, 6, 7, 8, 9],
        ),
        (&[&[8, 9, 10, 11, 12, 13, 14]], &[5, 6, 7, 8, 9, 10]),
        (&[&bulk], &[5, 2]),
        (&[&bulk, &[3]], &[2]),
        (&[&[5, 6, 7, 8, 9], &(0..12).collect::<Vec<_>>()], &[3]),
        (&[&[0, 1], &[0, 1]], &[0]),
        (&[&[0, 1, 2, 3, 4], &[0, 1, 2, 3, 4]], &[0]),
    ];
    for (calls, ended) in rows {
        let mut live = held_after(calls);
        let ends = FakeEnded::default();

        live.end(&ids_of(ended), &mut end_recording(&ends));

        let told = ends.take();
        let (held_ended, held_kept) = held_ids(calls)
            .into_iter()
            .partition::<Vec<_>, _>(|id| ended.contains(id));
        let row = format!("{calls:?}, ending {ended:?}");
        assert!(told.len() <= 1, "{row}: told in one call, {told:?}");
        assert_eq!(sorted(told.concat()), held_ended, "{row}: ended");
        assert_eq!(remaining(live), held_kept, "{row}: kept");
    }
}

/// A call's shots are the run's to end once the call was sent, unless it
/// was refused before it was ever pending: a refusal promises nothing ran.
/// A call that completes, fails, meets a mismatch (it may have run in
/// part), is pending, is refused after it was pending (it was tracked
/// then; ending it costs one `end_shots` at most), or whose send panics
/// leaves its shots to be ended.
#[test]
fn a_calls_shots_are_held_unless_it_was_refused() {
    let rows = [
        ("completed", Poll::Ready(Ok(())), HELD),
        (
            "refused for later",
            Poll::Ready(Err(ProtocolError::refused(Retry::Later, "busy"))),
            NONE,
        ),
        (
            "refused for good",
            Poll::Ready(Err(ProtocolError::refused(Retry::Never, "no qubit 5"))),
            NONE,
        ),
        (
            "failed",
            Poll::Ready(Err(ProtocolError::failed("the power glitched"))),
            HELD,
        ),
        (
            "a mismatch",
            Poll::Ready(Err(ProtocolError::mismatch("", "the calibration lapsed"))),
            HELD,
        ),
        ("pending", Poll::Pending, HELD),
    ];
    for (row, poll, held) in rows {
        let mut live = LiveShots::default();
        track(&mut live, HELD, poll);

        assert_eq!(remaining(live), held, "{row}");
    }

    let mut live = LiveShots::default();
    track(&mut live, HELD, Poll::Pending);
    let busy = ProtocolError::refused(Retry::Later, "busy");
    track(&mut live, HELD, Poll::Ready(Err(busy)));
    assert_eq!(remaining(live), HELD, "pending, then refused");

    let mut live = LiveShots::default();
    let held = ids_of(HELD);
    let call = call_on(&held);
    let sent = panic::catch_unwind(AssertUnwindSafe(|| {
        live.during(&call, || panic!("the send panics once the call is sent"))
    }));
    assert!(sent.is_err(), "the send panics");
    assert_eq!(remaining(live), HELD, "a panicking send");
}

/// A run that left state in 310 shots, 300 in one range and 10 apart,
/// ends them in bounded calls: groups of at most `RELEASE_GROUP` shots
/// (two full groups, then the rest), together every shot once, in id
/// order.
#[test]
fn many_live_shots_end_in_bounded_groups() {
    let ids: Vec<ShotId> = [0..300, 1000..1010]
        .into_iter()
        .flatten()
        .map(ShotId)
        .collect();
    let mut live = ShotRanges::default();
    live.extend(ids.iter().copied());

    let mut groups = Vec::new();
    release_groups(live, |group| groups.push(group.to_vec()));

    let sizes: Vec<usize> = groups.iter().map(Vec::len).collect();
    let rest = ids.len() - 2 * RELEASE_GROUP;
    assert_eq!(sizes, [RELEASE_GROUP, RELEASE_GROUP, rest]);
    assert_eq!(groups.concat(), ids);
}

/// The shots of the calls of the `during` table.
const HELD: &[u32] = &[0, 1];
/// No shot held.
const NONE: &[u32] = &[];

/// The live shots of a run whose calls, sent one after the other, each
/// completed on the shots `calls` lists.
fn held_after(calls: &[&[u32]]) -> LiveShots {
    let mut live = LiveShots::default();
    for shots in calls {
        track(&mut live, shots, Poll::Ready(Ok(())));
    }
    live
}

/// Sends a call on `shots` through `live`, its send giving `poll`.
fn track(live: &mut LiveShots, shots: &[u32], poll: Poll<Result<(), ProtocolError>>) {
    let ids = ids_of(shots);
    let _ = live.during(&call_on(&ids), || poll);
}

/// A call of one batch measuring qubit 0 of `ids`.
fn call_on(ids: &[ShotId]) -> [Batch<'_, FakeGateSet>; 1] {
    [Batch::new(ids, &[FakeGate::Mz(0)])]
}

/// `shots` as ids.
fn ids_of(shots: &[u32]) -> Vec<ShotId> {
    shots.iter().copied().map(ShotId).collect()
}

/// The ids `calls` name, each once, in increasing order.
fn held_ids(calls: &[&[u32]]) -> Vec<u32> {
    let mut ids: Vec<_> = calls.concat();
    ids.sort_unstable();
    ids.dedup();
    ids
}

/// `ids`, in increasing order.
fn sorted(mut ids: Vec<u32>) -> Vec<u32> {
    ids.sort_unstable();
    ids
}

/// The shots `live` still holds, as it ends them at the run's end, in
/// increasing order.
fn remaining(mut live: LiveShots) -> Vec<u32> {
    let ends = FakeEnded::default();
    live.end_remaining(&mut end_recording(&ends));
    sorted(ends.take().concat())
}

/// A one-qubit device recording in `ends` the ends it is told.
fn end_recording(ends: &FakeEnded) -> FakeEndRecordingExecutor {
    FakeEndRecordingExecutor::new(FakeSimulatorExecutor::new(FakeGateSet::all(1)), ends)
}
