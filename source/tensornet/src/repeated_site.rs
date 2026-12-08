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
//! Both report the same site. Its cases: an engine checks every gate it
//! applies, so a gate's check allocates nothing; a sample's draw checks a
//! shot's earlier outcomes once per new prefix, lists that grow with the
//! chain, so a long list takes linear time.

use rustc_hash::FxHashSet;

/// The longest list [`first_repeated_site`] checks by comparing each pair,
/// which allocates nothing: up to this length, the at most 120 comparisons
/// cost less than a set's allocation and hashes.
const LONGEST_LIST_COMPARED_PAIRWISE: usize = 16;

/// The first of `sites` equal to an earlier one, in the order given, or
/// `None` when they are distinct. It never aborts the process: above
/// [`LONGEST_LIST_COMPARED_PAIRWISE`] sites it collects them in a set, in
/// linear time, and where the allocator cannot give the set it compares
/// each pair, as it does for shorter lists. `Clone` lets the pairwise path
/// read `sites` again without copying the caller's list.
pub(crate) fn first_repeated_site(
    mut sites: impl ExactSizeIterator<Item = usize> + Clone,
) -> Option<usize> {
    if sites.len() <= LONGEST_LIST_COMPARED_PAIRWISE {
        return first_repeated_site_pairwise(&sites);
    }
    let mut seen = FxHashSet::default();
    if seen.try_reserve(sites.len()).is_err() {
        return first_repeated_site_pairwise(&sites);
    }
    sites.find(|&site| !seen.insert(site))
}

/// [`first_repeated_site`] by comparing each site with every earlier one:
/// quadratic time, no allocation.
fn first_repeated_site_pairwise(sites: &(impl Iterator<Item = usize> + Clone)) -> Option<usize> {
    sites
        .clone()
        .enumerate()
        .find(|&(index, site)| sites.clone().take(index).any(|earlier| earlier == site))
        .map(|(_, site)| site)
}

#[cfg(test)]
mod tests;
