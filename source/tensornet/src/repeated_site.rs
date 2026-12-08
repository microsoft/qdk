// Copyright (c) Microsoft Corporation.
// Licensed under the MIT License.

//! The first site a list names a second time, for the lists that must name
//! distinct sites.
//!
//! It exists so that the rule is written once for such lists: the sites of
//! an operator, of a shot's earlier outcomes and of a sample, which the
//! engines' argument checks ([`checks`](crate::checks)) refuse
//! with [`Refusal::RepeatedSite`](crate::Refusal::RepeatedSite), and the
//! factors of a [`PauliTerm`](crate::PauliTerm), which it refuses with
//! [`PauliSumError::RepeatedSite`](crate::PauliSumError::RepeatedSite).
//! Its cases: an engine checks each gate it applies, a short list, and a
//! sample's draw checks a shot's earlier outcomes, lists that grow with
//! the chain.

use rustc_hash::FxHashSet;

/// The longest list [`first_repeated_site`] checks by comparing each pair.
/// Up to it, the comparisons cost less than a set's allocation and hashes.
const LONGEST_LIST_COMPARED_PAIRWISE: usize = 16;

/// The first of `sites` equal to an earlier one, in the order given, or
/// `None` when they are distinct. A failed allocation does not abort the
/// process.
///
/// The current implementation compares each pair in a short list, which
/// allocates nothing, and collects a longer one in a set, in linear time,
/// because a sample's lists grow with the chain. `Clone` lets the pairwise
/// path read `sites` again without copying the caller's list.
pub(crate) fn first_repeated_site(
    mut sites: impl ExactSizeIterator<Item = usize> + Clone,
) -> Option<usize> {
    if sites.len() <= LONGEST_LIST_COMPARED_PAIRWISE {
        return first_repeated_site_pairwise(&sites);
    }
    let mut seen = FxHashSet::default();
    // Without room for the set, compare pairwise rather than abort.
    if seen.try_reserve(sites.len()).is_err() {
        return first_repeated_site_pairwise(&sites);
    }
    sites.find(|&site| !seen.insert(site))
}

/// [`first_repeated_site`] by comparing each pair, with no allocation.
fn first_repeated_site_pairwise(sites: &(impl Iterator<Item = usize> + Clone)) -> Option<usize> {
    sites
        .clone()
        .enumerate()
        .find(|&(index, site)| sites.clone().take(index).any(|earlier| earlier == site))
        .map(|(_, site)| site)
}

#[cfg(test)]
mod tests;
