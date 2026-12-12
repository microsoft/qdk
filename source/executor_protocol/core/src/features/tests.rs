use std::collections::BTreeSet;

use crate::Features;
use crate::fakes::{
    MID_SHOT_READOUTS as MID_SHOT, REPLAY, REPLAY_AND_MID_SHOT_READOUTS as BOTH, read_back,
};

/// No feature.
const NONE: Features = Features {
    replay: false,
    mid_shot_readouts: false,
};

/// A driver through an adapter requires of the executor what either part
/// requires: a debugger needing replay, through a loop needing mid-shot
/// readouts, needs both, in either order; a part requiring none adds none.
#[test]
fn two_parts_require_together_each_feature_either_requires() {
    let scenarios = [
        ("replay, then mid-shot", REPLAY, MID_SHOT, BOTH),
        ("mid-shot, then replay", MID_SHOT, REPLAY, BOTH),
        ("replay, then none", REPLAY, NONE, REPLAY),
        ("none, then mid-shot", NONE, MID_SHOT, MID_SHOT),
        ("both, then replay", BOTH, REPLAY, BOTH),
        ("none, then none", NONE, NONE, NONE),
    ];

    for (scenario, one, other, together) in scenarios {
        assert_eq!(one.union(other), together, "{scenario}");
    }
}

/// A composition check names each feature a part requires that the
/// executor lacks, and only those: a feature the part does not require is
/// never missing, and one the executor offers is met. The names come in no
/// promised order.
#[test]
fn a_requirement_misses_each_feature_it_holds_that_the_offer_lacks() {
    let scenarios = [
        (
            "both of none",
            BOTH,
            NONE,
            vec!["replay", "mid_shot_readouts"],
        ),
        ("both of replay", BOTH, REPLAY, vec!["mid_shot_readouts"]),
        ("both of mid-shot", BOTH, MID_SHOT, vec!["replay"]),
        ("replay of mid-shot", REPLAY, MID_SHOT, vec!["replay"]),
        (
            "mid-shot of replay",
            MID_SHOT,
            REPLAY,
            vec!["mid_shot_readouts"],
        ),
        ("replay of both", REPLAY, BOTH, vec![]),
        ("none of none", NONE, NONE, vec![]),
    ];

    for (scenario, required, offered, missing) in scenarios {
        assert_eq!(
            required.missing_from(offered).collect::<BTreeSet<_>>(),
            missing.into_iter().collect(),
            "{scenario}"
        );
    }
}

/// An executor in another process states its features, and a composition
/// check here refuses a part that requires one it lacks: features read
/// back as themselves, each present or not.
#[test]
fn features_read_back_as_themselves() {
    for features in [NONE, REPLAY, MID_SHOT, BOTH] {
        assert_eq!(read_back(&features).expect("features read back"), features);
    }
}
