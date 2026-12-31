// Copyright (c) Microsoft Corporation.
// Licensed under the MIT License.

//! Moving the orthogonality center, by one
//! [`qr_move`](SiteAlgebra::qr_move), which truncates nothing, per site
//! crossed.
//!
//! A read of a site and a split of two neighbors need the center on their
//! sites. There, the rest of the chain drops out of the read, and the split
//! is the state's Schmidt decomposition (the crate README's Concepts). A move
//! truncates nothing: it rewrites the state's representation without
//! changing the state. It rounds, so an amplitude below rounding relative to
//! the state's may be lost. A window applied as a matrix product operator
//! ([`mpo`](super::mpo)) uses the same moves to make the sites of its span
//! isometries again.
//!
//! ```text
//!  before:   Q → C ← Q ← Q ← Q      C: the center
//!  after:    Q → Q → Q → Q → C      Q: an isometry, its arrow toward C
//! ```
//!
//! [`move_center`](CanonicalMpsEngine::move_center) walks the center one
//! cut at a time. Each site it leaves becomes an isometry. A move whose
//! algebra reports another bond than [`SiteAlgebra::qr_move`]'s contract
//! fixes fails with [`CanonicalMpsError::BondOutOfRange`], before anything
//! is stored.

#[cfg(test)]
mod tests;

use super::chain::{Chain, check_reported_bond};
use super::{CanonicalMpsEngine, CanonicalMpsError};
use crate::site_algebra::{CenterSide, QrMoveCall, QrMoveOutcome, SiteAlgebra};
use num_complex::Complex64;

impl<A: SiteAlgebra> CanonicalMpsEngine<A> {
    /// Applies the pending window, if any, toward `site`, and moves the
    /// center to `site`. A read of that site alone needs this.
    pub(super) fn center_on(
        &self,
        chain: &mut Chain<A::Tensor>,
        site: usize,
    ) -> Result<(), CanonicalMpsError<A::Error>> {
        self.flush_window(chain, site)?;
        self.move_center(chain, site)
    }

    /// Moves the center to `to`, one site at a time. The chain has no
    /// pending window.
    ///
    /// ```text
    ///  site      0   1   2   3   4      C: the center
    ///  before    Q   C   Q   Q   Q      Q: an isometry towards it
    ///  cut 1     Q   Q   C   Q   Q      to = 4: one move per cut,
    ///  cut 2     Q   Q   Q   C   Q      in order
    ///  cut 3     Q   Q   Q   Q   C
    /// ```
    pub(super) fn move_center(
        &self,
        chain: &mut Chain<A::Tensor>,
        to: usize,
    ) -> Result<(), CanonicalMpsError<A::Error>> {
        debug_assert!(
            chain.window.is_none(),
            "a move of the center with a pending window"
        );
        while chain.center != to {
            let (cut, side) = next_cut_toward(chain.center, to);
            self.move_across(chain, cut, side)?;
        }
        Ok(())
    }

    /// Moves the center one site, across `cut`, to the site `side` names.
    /// The site the center leaves becomes an isometry, its pending gate
    /// applied: an isometry must hold the gates applied to it. The other
    /// takes the norm, and its pending gate stays pending.
    ///
    /// ```text
    ///  across cut 2, side Right:     across cut 2, side Left:
    ///  site     2        3           site     2        3
    ///  before   C(G) ─── Q           before   Q ─── C(G)
    ///  after    Q ──k─── C           after    C ──k─── Q
    ///
    ///  G: the gate pending on the center, applied into the new Q
    ///  k: the new bond (`pair_with_center_moved` says when it shrinks)
    /// ```
    fn move_across(
        &self,
        chain: &mut Chain<A::Tensor>,
        cut: usize,
        side: CenterSide,
    ) -> Result<(), CanonicalMpsError<A::Error>> {
        let gate = chain.pending[chain.center].take();
        let new_pair = self.pair_with_center_moved(chain, cut, gate, side)?;
        let bond = move_bond(chain, cut, side);
        check_reported_bond(new_pair.bond, bond, bond)?;
        chain.replace_pair(cut, new_pair.bond, new_pair.left, new_pair.right, side);
        chain.statistics.center_moves += 1;
        Ok(())
    }

    /// The pair at `cut` with the center moved to `side` by one
    /// [`qr_move`](SiteAlgebra::qr_move), `gate` applied to the site the
    /// center leaves. The chain is unchanged; the caller stores the pair.
    ///
    /// ```text
    ///  side Right, A the center:
    ///    ─ A ─── B ─        A, `gate` applied, is factored
    ///    A = Q · R          Q: an isometry; R: a k × bond matrix,
    ///                       k = min(bond, 2·A's left bond)
    ///    ─ Q ─k─ R·B ─      Q stays on A's site; R moves into B, the center
    ///
    ///  side Left, the mirror image, B the center:
    ///    B = L · Q          Q's rows orthonormal; L: a bond × k matrix,
    ///                       k = min(bond, 2·B's right bond)
    ///    ─ A·L ─k─ Q ─      Q stays on B's site; L moves into A, the center
    /// ```
    ///
    /// The new bond `k` is smaller than the old only where the old exceeded
    /// what the site's other bond and its qubit can carry, as after an MPO's
    /// multiply. [`QrMoveCall`] gives the matrices' indices.
    fn pair_with_center_moved(
        &self,
        chain: &Chain<A::Tensor>,
        cut: usize,
        gate: Option<[Complex64; 4]>,
        side: CenterSide,
    ) -> Result<QrMoveOutcome<A::Tensor>, CanonicalMpsError<A::Error>> {
        let (left, right) = (&chain.sites[cut], &chain.sites[cut + 1]);
        self.algebra
            .qr_move(&QrMoveCall {
                left: &left.tensor,
                right: &right.tensor,
                left_extent: left.left,
                bond: left.right,
                right_extent: right.right,
                gate,
                center: side,
            })
            .map_err(CanonicalMpsError::Algebra)
    }
}

/// The bond a move of the center across `cut` to `side` keeps, as
/// [`SiteAlgebra::qr_move`]'s contract fixes it: the smaller of the pair's
/// bond and the side of the site the center leaves, `2·left_extent` moving
/// right, `2·right_extent` moving left.
fn move_bond<T>(chain: &Chain<T>, cut: usize, side: CenterSide) -> usize {
    let (left, right) = (&chain.sites[cut], &chain.sites[cut + 1]);
    match side {
        CenterSide::Right => left.right.min(2 * left.left),
        CenterSide::Left => left.right.min(2 * right.right),
    }
}

/// The cut the center crosses next on its way from `center` to `to`, and
/// the side of it the center reaches.
///
/// ```text
///  center 1, to 3:   0 ─ C ┼ 2 ─ 3     cut 1, Right
///  center 3, to 0:   0 ─ 1 ─ 2 ┼ C     cut 2, Left
///
///  C: the center; ┼: the cut it crosses next
/// ```
fn next_cut_toward(center: usize, to: usize) -> (usize, CenterSide) {
    if center < to {
        (center, CenterSide::Right)
    } else {
        (center - 1, CenterSide::Left)
    }
}
