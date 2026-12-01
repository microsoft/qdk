//! The shots a run may have left state in, ended when it ends.
//!
//! It exists so that no shot's state outlives its run, even when the driver
//! ends no shot itself or the run is dropped mid-call. An executor may keep
//! state per shot (a simulator's state, a device's queued work) until it is
//! told the shot ended. [`RunEndingExecutor`](super::RunEndingExecutor)
//! records here the shots each call reaches, removes those the driver ends,
//! and at the run's end tells the executor below to end the rest.
//!
//! How Rust shapes it:
//! - **A drop guard records a call's shots.** They are recorded in the
//!   `Drop` of a guard, `TrackOnExit`, not by a line after the call,
//!   because that line would not run if the executor panics. A caller may
//!   catch the panic and keep the executor (an async runtime catches a
//!   task's panic), so its shots must still be ended. The guard is dropped
//!   on every path out of the call, the panic included.
//! - **No allocation for the common case.** The few shots a run steps
//!   across calls are kept in a `SmallVec`, an array of four held inline
//!   that moves to the heap only when it outgrows them. Past that,
//!   consecutive ids are kept as ranges.

mod shot_ranges;

use std::ops::Range;
use std::task::Poll;

use smallvec::SmallVec;

use crate::{Batch, Executor, InstructionSet, ProtocolError, ShotId};

use shot_ranges::ShotRanges;

/// A few live shots, held without allocating.
type ShotList = SmallVec<[ShotId; 4]>;
/// The most shots ended in one `end_shots` at a run's end, so a run of
/// many shots ends them in bounded calls.
const RELEASE_GROUP: usize = 128;

/// Shot ids for which this run may have live state. A single shot stepped
/// across calls never allocates, and a run's end tells the executor only
/// the shots this run reached.
pub(crate) enum LiveShots {
    /// A few shots, as a list.
    Few(ShotList),
    /// Many shots, as ranges of consecutive ids.
    Many(ShotRanges),
}

impl Default for LiveShots {
    fn default() -> Self {
        Self::Few(ShotList::new())
    }
}

impl LiveShots {
    /// Runs `execute` for `call`, then tracks the call's shots, even when
    /// `execute` panics or leaves the call pending. A call refused before
    /// it was ever pending is not tracked: only a refusal promises that
    /// nothing ran (a mismatch is tracked). Once pending, its shots stay
    /// tracked, which costs one `end_shots` at most.
    #[inline]
    pub(crate) fn during<S: InstructionSet>(
        &mut self,
        call: &[Batch<'_, S>],
        execute: impl FnOnce() -> Poll<Result<(), ProtocolError>>,
    ) -> Poll<Result<(), ProtocolError>> {
        let mut guard = TrackOnExit { live: self, call };
        let poll = execute();
        if let Poll::Ready(Err(error)) = &poll
            && error.is_refusal()
        {
            guard.call = &[];
        }
        poll
    }

    /// Tracks the shots of `call`; a call on the one shot already tracked
    /// costs nothing.
    fn track_call<S: InstructionSet>(&mut self, call: &[Batch<'_, S>]) {
        if let [batch] = call
            && let [shot] = batch.shots
            && let Self::Few(live) = self
            && live.as_slice() == [*shot]
        {
            return;
        }
        for batch in call {
            self.track(batch.shots);
        }
    }

    /// Tracks `shots`, switching to ranges when they outgrow the list.
    fn track(&mut self, shots: &[ShotId]) {
        let mut new = shots.iter().copied();
        match self {
            Self::Many(live) => live.extend(new),
            Self::Few(live) => {
                while let Some(shot) = new.next() {
                    if live.contains(&shot) {
                        continue;
                    }
                    if live.len() == live.inline_size() {
                        let mut ranges = ShotRanges::default();
                        ranges.extend(live.iter().copied());
                        ranges.extend([shot]);
                        ranges.extend(new);
                        *self = Self::Many(ranges);
                        return;
                    }
                    live.push(shot);
                }
            }
        }
    }

    /// Tells `below` to end those of `shots` this run tracks, in one call,
    /// and stops tracking them. Consecutive ids are removed a range at a
    /// time; with many tracked ids, when every id is tracked, `below` gets
    /// a slice of `shots` itself.
    pub(crate) fn end(&mut self, shots: &[ShotId], below: &mut (impl Executor + ?Sized)) {
        let ended = match self {
            Self::Few(live) => Ended::List(
                shots
                    .iter()
                    .copied()
                    .filter(|shot| remove_one(live, *shot))
                    .collect(),
            ),
            Self::Many(live) => end_held_runs(live, shots),
        };
        match ended {
            Ended::Within(at) if at.is_empty() => {}
            Ended::Within(at) => below.end_shots(&shots[at]),
            Ended::List(list) if list.is_empty() => {}
            Ended::List(list) => below.end_shots(&list),
        }
    }

    /// Ends every shot still live, at the run's end, and leaves the list
    /// empty.
    pub(crate) fn end_remaining(&mut self, below: &mut (impl Executor + ?Sized)) {
        match std::mem::take(self) {
            Self::Few(live) if !live.is_empty() => below.end_shots(&live),
            Self::Few(_) => {}
            Self::Many(live) => release_groups(live, |shots| below.end_shots(shots)),
        }
    }
}

/// The shots an `end` call ended: a slice of the caller's shots, or, when
/// the ended ones are not contiguous there, a list of them.
enum Ended {
    /// The ended shots are `shots[range]` of the caller's `shots`.
    Within(Range<usize>),
    /// The ended shots, in the order the caller's `shots` gives them.
    List(ShotList),
}

/// Removes `shot` from `live`, saying whether it was there.
fn remove_one(live: &mut ShotList, shot: ShotId) -> bool {
    live.iter()
        .position(|&tracked| tracked == shot)
        .is_some_and(|at| {
            live.swap_remove(at);
            true
        })
}

/// Removes `shots` from `live`, one run of consecutive ids at a time: the
/// ended shots, as positions in `shots` while they stay contiguous there.
fn end_held_runs(live: &mut ShotRanges, shots: &[ShotId]) -> Ended {
    let mut spans: SmallVec<[Range<usize>; 4]> = SmallVec::new();
    let mut run_start = 0;
    while run_start < shots.len() {
        let run_end = consecutive_run_end(shots, run_start);
        let first = shots[run_start].0;
        let last = shots[run_end - 1].0;
        live.remove_range(first, last, |start, end| {
            let span = position(run_start, first, start)..position(run_start, first, end) + 1;
            match spans.last_mut() {
                Some(before) if before.end == span.start => before.end = span.end,
                _ => spans.push(span),
            }
        });
        run_start = run_end;
    }
    match spans.as_slice() {
        [] => Ended::Within(0..0),
        [span] => Ended::Within(span.clone()),
        _ => Ended::List(
            spans
                .iter()
                .flat_map(|span| shots[span.clone()].iter().copied())
                .collect(),
        ),
    }
}

/// The end of the run of consecutive ids that starts at `start`.
fn consecutive_run_end(shots: &[ShotId], start: usize) -> usize {
    let mut end = start + 1;
    while end < shots.len() && shots[end - 1].0.checked_add(1) == Some(shots[end].0) {
        end += 1;
    }
    end
}

/// Where `id` sits in a run of consecutive ids that starts with `first` at
/// `run_start`.
fn position(run_start: usize, first: u32, id: u32) -> usize {
    run_start + (id - first) as usize
}

/// Ends the shots of `live` by `release`, at most [`RELEASE_GROUP`] at a
/// time.
fn release_groups(live: ShotRanges, mut release: impl FnMut(&[ShotId])) {
    let mut remaining = live.into_shots();
    let mut group: SmallVec<[ShotId; RELEASE_GROUP]> = SmallVec::new();
    loop {
        group.extend(remaining.by_ref().take(RELEASE_GROUP));
        if group.is_empty() {
            break;
        }
        release(&group);
        group.clear();
    }
}

/// Tracks a call's shots when dropped, so a panicking send still leaves
/// them to be ended.
struct TrackOnExit<'a, 'b, S: InstructionSet> {
    /// Where the shots are tracked.
    live: &'a mut LiveShots,
    /// The call whose shots to track; empty once the send was refused.
    call: &'a [Batch<'b, S>],
}

impl<S: InstructionSet> Drop for TrackOnExit<'_, '_, S> {
    fn drop(&mut self) {
        self.live.track_call(self.call);
    }
}

#[cfg(test)]
mod tests;
