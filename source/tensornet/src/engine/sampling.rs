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
use std::collections::TryReserveError;
use std::num::NonZeroUsize;

/// A sample that does not fit in memory: `shots × sites` overflows a
/// `usize`, or an allocation fails, of the values or of what the draw
/// keeps to make them (a shot's earlier values, P(One) of each distinct
/// prefix of values, at most one per value). It is a failure, not a
/// refusal, since the arguments break no rule. An engine's error converts
/// it into its own (`From`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
#[error("{shots} shots of {sites} sites are more values than memory holds")]
pub struct SampleOutOfMemory {
    /// The shots asked for.
    pub shots: usize,
    /// How many sites each shot draws.
    pub sites: usize,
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
    let out_of_memory = SampleOutOfMemory {
        shots,
        sites: sites.len(),
    };
    let count = shots.checked_mul(sites.len()).ok_or(out_of_memory)?;
    if count == 0 {
        return Ok(Vec::new());
    }
    let mut values = Vec::new();
    values.try_reserve_exact(count).map_err(|_| out_of_memory)?;
    let mut given = Vec::new();
    given
        .try_reserve_exact(sites.len())
        .map_err(|_| out_of_memory)?;
    let mut uniforms = SplitMix64::new(seed);
    let mut prefixes = PrefixTree::default();
    for _ in 0..shots {
        given.clear();
        let mut position = Position::Start;
        for &site in sites {
            let (node, p1) = prefixes.p1_at(position, out_of_memory, || {
                conditional_probability_of_one(site, &given)
            })?;
            let one = uniforms.next_uniform() < p1;
            values.push(one);
            given.push((site, one));
            position = Position::After { node, one };
        }
    }
    Ok(values)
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
    /// Fails with `out_of_memory` when the tree cannot grow to keep it.
    fn p1_at<E: From<SampleOutOfMemory>>(
        &mut self,
        position: Position,
        out_of_memory: SampleOutOfMemory,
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
        let room = self.nodes.try_reserve(1);
        self.add(position, room, out_of_memory, ask)
    }

    /// Adds the node of the prefix at `position`, with P(One) asked of
    /// `ask`, and returns its index and P(One). `room`, the outcome of
    /// reserving the node's slot, is an argument so that a test can fail
    /// it. When it failed, fails with `out_of_memory` before `ask` is
    /// called, and leaves the tree as it was.
    fn add<E: From<SampleOutOfMemory>>(
        &mut self,
        position: Position,
        room: Result<(), TryReserveError>,
        out_of_memory: SampleOutOfMemory,
        ask: impl FnOnce() -> Result<f64, E>,
    ) -> Result<(usize, f64), E> {
        room.map_err(|_| out_of_memory)?;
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
