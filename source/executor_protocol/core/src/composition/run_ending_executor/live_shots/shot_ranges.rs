//! Many live shots, as ranges of consecutive ids: a run's shots usually
//! have consecutive ids, so a run of many shots takes a few entries.

use std::collections::BTreeMap;

use crate::ShotId;

/// Coalesces the consecutive ids of bulk calls, while allowing arbitrary
/// ids to end.
#[derive(Default)]
pub(crate) struct ShotRanges(
    /// Each range's first id to its last, inclusive. The ranges are
    /// disjoint and never adjacent: adding a range merges it with its
    /// neighbours.
    BTreeMap<u32, u32>,
);

impl ShotRanges {
    /// Adds `shots`, merging each run of consecutive ids into its range.
    pub(super) fn extend(&mut self, shots: impl IntoIterator<Item = ShotId>) {
        let mut ids = shots.into_iter().map(|shot| shot.0);
        let Some(mut first) = ids.next() else {
            return;
        };
        let mut last = first;
        for id in ids {
            if last.checked_add(1) != Some(id) {
                self.insert(first, last);
                first = id;
            }
            last = id;
        }
        self.insert(first, last);
    }

    /// Removes the ids `first..=last`, a range at a time rather than an id
    /// at a time, and passes each range of them that was held to `removed`,
    /// in increasing order.
    pub(super) fn remove_range(
        &mut self,
        first: u32,
        last: u32,
        mut removed: impl FnMut(u32, u32),
    ) {
        let mut from = first;
        loop {
            let held = self
                .0
                .range(..=from)
                .next_back()
                .filter(|&(_, &end)| end >= from)
                .or_else(|| self.0.range(from..=last).next());
            let Some((&start, &end)) = held else {
                return;
            };
            self.0.remove(&start);
            if start < first {
                self.0.insert(start, first - 1);
            }
            if end > last {
                self.0.insert(last + 1, end);
            }
            removed(start.max(first), end.min(last));
            if end >= last {
                return;
            }
            from = end + 1;
        }
    }

    /// The shots held, in increasing order.
    pub(super) fn into_shots(self) -> impl Iterator<Item = ShotId> {
        self.0
            .into_iter()
            .flat_map(|(first, last)| first..=last)
            .map(ShotId)
    }

    /// Adds the ids `first..=last`, merging the ranges they touch.
    fn insert(&mut self, mut first: u32, mut last: u32) {
        if let Some((&start, &end)) = self.0.range(..=first).next_back()
            && end.saturating_add(1) >= first
        {
            if end >= last {
                return;
            }
            self.0.remove(&start);
            first = start;
        }
        while let Some((&start, &end)) = self.0.range(first..).next()
            && last.saturating_add(1) >= start
        {
            self.0.remove(&start);
            last = last.max(end);
        }
        self.0.insert(first, last);
    }
}
