// Copyright (c) Microsoft Corporation.
// Licensed under the MIT License.

//! Sampling that engines may share: an engine's
//! [`sample`](crate::MpsEngine::sample) built from its conditional
//! probabilities.
//!
//! It exists so that an engine may write only its probability call:
//! [`sample_by_conditionals`] draws the values from it, the same way in
//! each engine that uses it. The reference engine samples so.
//!
//! The rest of the file: [`SampleOutOfMemory`], the draw's failure. The
//! uniforms come from [`SplitMix64`], which tests that need random circuits
//! use too.

mod splitmix64;

pub use splitmix64::SplitMix64;
use std::num::NonZeroUsize;

/// A sample that does not fit in memory: a reservation of the draw failed,
/// of the values or of what the draw keeps to make them (a shot's earlier
/// values, P(One) of each distinct prefix of values). It is a failure, not
/// a refusal, since the arguments break no rule. Each engine converts it
/// into its own out-of-memory error (`From`).
///
/// It names only the bytes: the caller knows the shots and sites of its
/// own call, and the error adds what the caller cannot know.
#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
#[error("the memory could not hold a sample's reservation of {bytes} bytes")]
pub struct SampleOutOfMemory {
    /// The size of the reservation that failed, its item count times its
    /// item's size; `usize::MAX` when it is more than a `usize` can count,
    /// as when `shots × sites` overflows.
    pub bytes: usize,
}

/// Draws `shots` shots of the values of `sites`, as
/// [`MpsEngine::sample`](crate::MpsEngine::sample) asks, each value from
/// P(One) of its site given the shot's earlier values, `(site, value)` in
/// the order of `sites`. The same `seed` and the same probabilities give
/// the same values, and a value of probability exactly zero is never
/// drawn. `values[s * sites.len() + t]` is shot `s`'s value of `sites[t]`.
///
/// The sites are not checked: an engine checks them first
/// ([`checks::sample`](crate::checks::sample)).
///
/// The current implementation draws a value as One when the next uniform
/// of the [`SplitMix64`] stream of `seed` is below its P(One), shot after
/// shot. It keeps each P(One) it asked for in a tree of the shot's earlier
/// values, because many shots share a prefix of values, and asking the
/// engine again would repeat its work.
///
/// # Errors
///
/// [`SampleOutOfMemory`], converted into `E`, when the sample does not fit
/// in memory, and an error of `conditional_probability_of_one` as it is.
/// Either may come mid-draw, after some probabilities were asked.
///
/// ```
/// use tensornet::sampling::{SampleOutOfMemory, sample_by_conditionals};
///
/// // Two sites that always agree: P(One) is ½, then the first value.
/// let values = sample_by_conditionals(&[0, 1], 100, 7, |_site, given| {
///     let p1 = match given.first() {
///         None => 0.5,
///         Some(&(_, one)) => f64::from(u8::from(one)),
///     };
///     Ok::<_, SampleOutOfMemory>(p1)
/// })?;
/// assert!(values.chunks_exact(2).all(|shot| shot[0] == shot[1]));
/// # Ok::<(), SampleOutOfMemory>(())
/// ```
pub fn sample_by_conditionals<E: From<SampleOutOfMemory>>(
    sites: &[usize],
    shots: usize,
    seed: u64,
    mut conditional_probability_of_one: impl FnMut(usize, &[(usize, bool)]) -> Result<f64, E>,
) -> Result<Vec<bool>, E> {
    let count = shots
        .checked_mul(sites.len())
        .ok_or(SampleOutOfMemory { bytes: usize::MAX })?;
    if count == 0 {
        return Ok(Vec::new());
    }
    let mut values = Vec::new();
    reserve_exact(&mut values, count)?;
    let mut given = Vec::new();
    reserve_exact(&mut given, sites.len())?;
    let mut uniforms = SplitMix64::new(seed);
    let mut prefixes = PrefixTree::default();
    for _ in 0..shots {
        given.clear();
        let mut position = Position::Start;
        for &site in sites {
            let (node, p1) =
                prefixes.p1_at(position, || conditional_probability_of_one(site, &given))?;
            let one = uniforms.next_uniform() < p1;
            values.push(one);
            given.push((site, one));
            position = Position::After { node, one };
        }
    }
    Ok(values)
}

/// Reserves room for `additional` more items in `items`, or fails naming
/// the bytes asked for.
fn reserve_exact<T>(items: &mut Vec<T>, additional: usize) -> Result<(), SampleOutOfMemory> {
    items
        .try_reserve_exact(additional)
        .map_err(|_| SampleOutOfMemory {
            bytes: items
                .len()
                .saturating_add(additional)
                .saturating_mul(size_of::<T>()),
        })
}

/// P(One) of the next value given each distinct prefix of values a shot
/// drew, so that shots sharing a prefix ask for it once.
///
/// It holds a node per prefix, whose next node for each value is the
/// prefix one value longer. A shot walks it from the empty prefix, one
/// node per value, and adds a node where its prefix is new:
///
/// ```text
///            (empty)            P(One) of the first site
///         Zero/  \One
///         (0)      (1)          P(One) of the second, given the first
///     Zero/ \One     \One
///   (0,0)  (0,1)     (1,1)      added when a shot first drew them
/// ```
#[derive(Default)]
struct PrefixTree {
    nodes: Vec<PrefixNode>,
}

/// A prefix: P(One) of the next value given it, and the node of the prefix
/// one value longer for each value (`next[0]` for Zero, `next[1]` for One),
/// once a shot drew it.
struct PrefixNode {
    p1: f64,
    // Node 0, the empty prefix, is no node's next.
    next: [Option<NonZeroUsize>; 2],
}

/// Where a shot is in the tree: before its first value, or after the value
/// `one` at the node `node`.
#[derive(Clone, Copy)]
enum Position {
    Start,
    After { node: usize, one: bool },
}

impl PrefixTree {
    /// The node of the prefix at `position`, and P(One) of the next value
    /// given it: kept, or asked of `ask` the first time a shot reaches it.
    fn p1_at<E: From<SampleOutOfMemory>>(
        &mut self,
        position: Position,
        ask: impl FnOnce() -> Result<f64, E>,
    ) -> Result<(usize, f64), E> {
        let known = match position {
            Position::Start => (!self.nodes.is_empty()).then_some(0),
            Position::After { node, one } => {
                self.nodes[node].next[usize::from(one)].map(NonZeroUsize::get)
            }
        };
        if let Some(node) = known {
            return Ok((node, self.nodes[node].p1));
        }
        let room = self.reserve_node();
        self.add(position, room, ask)
    }

    /// Room for one more node, or the bytes of the room the tree asked for.
    ///
    /// The current implementation grows a full tree's room by its length,
    /// at least 4 slots, as a `Vec` doubles, so that adding a node costs
    /// amortized constant time; it reserves explicitly so that a failure
    /// names the bytes asked for.
    fn reserve_node(&mut self) -> Result<(), SampleOutOfMemory> {
        if self.nodes.len() < self.nodes.capacity() {
            return Ok(());
        }
        let additional = self.nodes.len().max(4);
        reserve_exact(&mut self.nodes, additional)
    }

    /// Adds the node of the prefix at `position`, with P(One) asked of
    /// `ask`, and returns its index and P(One). A failed `room` is returned
    /// before `ask` is called, and leaves the tree as it was.
    fn add<E: From<SampleOutOfMemory>>(
        &mut self,
        position: Position,
        room: Result<(), SampleOutOfMemory>,
        ask: impl FnOnce() -> Result<f64, E>,
    ) -> Result<(usize, f64), E> {
        room?;
        let p1 = ask()?;
        self.nodes.push(PrefixNode {
            p1,
            next: [None; 2],
        });
        let node = self.nodes.len() - 1;
        if let Position::After { node: parent, one } = position {
            self.nodes[parent].next[usize::from(one)] = NonZeroUsize::new(node);
        }
        Ok((node, p1))
    }
}

#[cfg(test)]
mod tests;
