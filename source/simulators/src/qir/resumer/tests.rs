// Copyright (c) Microsoft Corporation.
// Licensed under the MIT License.

//! `expect_ready` gives the output of a ready future, and refuses one that
//! waits. `QirShotId::first_n` gives the shots of a run of `n` shots.

use std::future::{pending, ready};

use crate::qir::{QirShotId, expect_ready};

#[test]
fn expect_ready_gives_a_ready_futures_output() {
    assert_eq!(expect_ready(ready(7)), 7);
}

#[test]
#[should_panic(expected = "the future is pending")]
fn expect_ready_refuses_a_pending_future() {
    expect_ready(pending::<()>());
}

/// A run takes its shots' ids, not a count, because a shot's records depend
/// on its id alone. So a caller may run any distinct ids: a slice of a
/// larger run, to split it across devices, or one id, to rerun a failing
/// shot. `first_n(n)` is the plain run of `n` shots: ids 0 to `n - 1`, in
/// order. So a longer run's first shots are a shorter run's, with the same
/// records. The rows partition `n`: no shots, one shot, and several.
#[test]
fn the_first_n_shots_are_ids_0_to_n_so_a_longer_run_starts_with_a_shorter() {
    for (n, ids) in [(0, &[][..]), (1, &[0][..]), (4, &[0, 1, 2, 3][..])] {
        let shots = QirShotId::first_n(n);
        assert_eq!(
            shots,
            ids.iter().copied().map(QirShotId).collect::<Vec<_>>(),
            "n = {n}"
        );
        assert_eq!(
            shots[..],
            QirShotId::first_n(n + 3)[..shots.len()],
            "n = {n}"
        );
    }
}
