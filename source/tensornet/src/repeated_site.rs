// Copyright (c) Microsoft Corporation.
// Licensed under the MIT License.

//! The first site a list names a second time, for the lists that must name
//! distinct sites.
//!
//! It exists so that the rule is written once for every such list: the
//! sites of an operator, of a shot's earlier outcomes and of a sample,
//! which the engines' argument checks ([`checks`](crate::checks)) refuse
//! with [`Refusal::RepeatedSite`](crate::Refusal::RepeatedSite), and the
//! factors of a [`PauliTerm`](crate::PauliTerm), which it refuses with
//! [`PauliSumError::RepeatedSite`](crate::PauliSumError::RepeatedSite).
//! Both report the same site. It takes time linear in the list's length:
//! a sample's draw checks a shot's earlier outcomes once per new prefix,
//! and those lists grow with the chain. Short lists, every gate's among
//! them, are checked without allocating: an engine checks every gate it
//! applies, so the check avoids an allocation per gate.

use rustc_hash::FxHashSet;

/// The longest list [`first_repeated_site`] checks by comparing each pair,
/// which allocates nothing. Up to this length the comparisons, at most
/// 120, cost less than building a set: one allocation and a hash per site.
/// Every gate's list, of one or two sites, is far below it.
const LONGEST_LIST_COMPARED_PAIRWISE: usize = 16;

/// The first of `sites` equal to an earlier one, in the order given, or
/// `None` when they are distinct. The pairwise path reads `sites` again
/// for each site, hence `Clone`: the callers pass an iterator over their
/// own lists, since a copy would be the allocation short lists avoid.
pub(crate) fn first_repeated_site(
    mut sites: impl ExactSizeIterator<Item = usize> + Clone,
) -> Option<usize> {
    if sites.len() <= LONGEST_LIST_COMPARED_PAIRWISE {
        sites
            .clone()
            .enumerate()
            .find(|&(index, site)| sites.clone().take(index).any(|earlier| earlier == site))
            .map(|(_, site)| site)
    } else {
        let mut seen = FxHashSet::with_capacity_and_hasher(sites.len(), Default::default());
        sites.find(|&site| !seen.insert(site))
    }
}

#[cfg(test)]
mod tests;
