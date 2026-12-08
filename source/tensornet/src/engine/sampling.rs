// Copyright (c) Microsoft Corporation.
// Licensed under the MIT License.

//! The sampling every engine shares: an engine's
//! [`sample`](crate::MpsEngine::sample) built from its conditional
//! probabilities.
//!
//! It exists so that an engine that draws a sample's values itself writes
//! only its probability call. Drawing each value from P(One) given the
//! shot's earlier values is the same in every engine, so
//! [`sample_by_conditionals`] writes it once, with `sample`'s promises of
//! reproducibility, layout and memory. The reference engine samples so.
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
/// [`MpsEngine::sample`](crate::MpsEngine::sample) asks, from an engine's
/// conditional probabilities: `values[s * sites.len() + t]` is shot `s`'s
/// value of `sites[t]`.
///
/// The value of `sites[t]` is One when the next uniform of the
/// [`SplitMix64`] stream of `seed` is below
/// `conditional_probability_of_one(sites[t], given)`, where `given` holds
/// the shot's earlier values, `(sites[j], value)` for `j < t`, in order.
/// So:
///
/// - the same seed and the same probabilities give the same values;
/// - a value of probability zero is never drawn;
/// - each value draws exactly one uniform, shot after shot;
/// - P(One) is asked once per distinct `given`, however many shots share
///   it.
///
/// The sites are not checked: an engine checks them first
/// ([`checks::sample`](crate::checks::sample)), so its probability call
/// may skip its own checks.
///
/// # Errors
///
/// [`SampleOutOfMemory`], converted into `E`, when the sample does not fit
/// in memory; when its values alone do not, before any probability is
/// asked. An error of `conditional_probability_of_one` is returned as it
/// is. Either stops the draw. No sites, or no shots, give no values and
/// ask nothing.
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

/// Reserves room for exactly `additional` more items in `items`, or fails
/// naming the bytes the allocator was asked for: room for `items.len()`
/// and `additional` more.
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

/// P(One) of the next value given each distinct prefix of values that a
/// shot drew, kept in a tree of the prefixes: a node per prefix, whose next
/// node for each value is the prefix one value longer. A shot walks it one
/// node per value, so a prefix is asked for once, and the tree holds at
/// most one node per value drawn.
#[derive(Default)]
struct PrefixTree {
    nodes: Vec<PrefixNode>,
}

/// A prefix: P(One) of the next value given it, and the node of the prefix
/// one value longer for each value (`next[0]` for Zero, `next[1]` for One),
/// once a shot drew it. Node 0, the empty prefix, is no node's next, so a
/// next node's index is never zero.
struct PrefixNode {
    p1: f64,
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
    /// Fails with [`SampleOutOfMemory`] when the tree cannot grow to keep
    /// it.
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

    /// Room for one more node. A full tree doubles its room (to 4 nodes at
    /// first), as a `Vec` grows, so that adding a node costs amortized
    /// constant time; the reservation is explicit so that its failure names
    /// the bytes asked for.
    fn reserve_node(&mut self) -> Result<(), SampleOutOfMemory> {
        if self.nodes.len() < self.nodes.capacity() {
            return Ok(());
        }
        let additional = self.nodes.len().max(4);
        reserve_exact(&mut self.nodes, additional)
    }

    /// Adds the node of the prefix at `position`, with P(One) asked of
    /// `ask`, and returns its index and P(One). `room`, the outcome of
    /// reserving the node's slot, is an argument so that a test can fail
    /// it. When it failed, returns its error before `ask` is called, and
    /// leaves the tree as it was.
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
