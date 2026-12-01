use std::num::{NonZeroU32, NonZeroU64, NonZeroUsize};

use serde_json::json;

use super::shot_limit_as_u64::limit_read;
use crate::fakes::{REPLAY, read_back};
use crate::{CallLimits, Capabilities};

/// A limit of `max_shots_per_call` shots per call, at least one.
fn limit(max_shots_per_call: usize) -> CallLimits {
    CallLimits {
        max_shots_per_call: Some(
            NonZeroUsize::new(max_shots_per_call).expect("a limit of at least one shot"),
        ),
    }
}

/// An executor in another process states its capabilities, and the
/// composition here checks calls against its limit: capabilities read
/// back as themselves, with a limit or with none.
#[test]
fn capabilities_read_back_as_themselves() {
    let scenarios = [
        ("the default", Capabilities::default()),
        (
            "a limit of one shot",
            Capabilities {
                features: REPLAY,
                limits: limit(1),
            },
        ),
        (
            "the largest count, a limit like any other",
            Capabilities {
                features: REPLAY,
                limits: limit(usize::MAX),
            },
        ),
    ];
    #[cfg(target_pointer_width = "64")]
    let scenarios = scenarios.into_iter().chain([(
        "a count past 32 bits, on a 64-bit part",
        Capabilities {
            features: REPLAY,
            limits: limit(1 << 40),
        },
    )]);

    for (scenario, capabilities) in scenarios {
        assert_eq!(
            read_back(&capabilities).expect("capabilities read back"),
            capabilities,
            "{scenario}"
        );
    }
}

/// No limit is written as none, not as the writer's largest `usize`, so a
/// reader whose `usize` is narrower reads it as no limit, not as a count
/// it cannot hold.
#[test]
fn no_limit_is_written_as_none_and_read_back_as_no_limit() {
    let written = serde_json::to_value(CallLimits::default()).expect("written");

    assert_eq!(written, json!({ "max_shots_per_call": null }));
    assert_eq!(
        serde_json::from_value::<CallLimits>(written).expect("read back"),
        CallLimits::default()
    );
}

/// A part in another process stating a limit of zero shots per call, which
/// would leave no room for any work, is refused when its capabilities are
/// read, not read as no limit.
#[test]
fn a_limit_of_zero_shots_is_refused_when_read() {
    let written = json!({ "max_shots_per_call": 0 });

    assert!(serde_json::from_value::<CallLimits>(written).is_err());
}

/// A 64-bit part may state a limit that a reader with a 32-bit `usize`
/// cannot hold. That reader reads it as no limit, since no call it can make
/// holds that many shots. A count it can hold reads as itself. A
/// `NonZeroU32` stands for the reader's `NonZeroUsize`.
#[test]
fn a_count_past_the_readers_usize_reads_as_no_limit() {
    let scenarios = [
        ("no limit", None, None),
        ("one shot", NonZeroU64::new(1), NonZeroU32::new(1)),
        (
            "the largest count it holds",
            NonZeroU64::new(u64::from(u32::MAX)),
            NonZeroU32::new(u32::MAX),
        ),
        (
            "one past its usize",
            NonZeroU64::new(u64::from(u32::MAX) + 1),
            None,
        ),
        ("the largest 64-bit count", Some(NonZeroU64::MAX), None),
    ];

    for (scenario, written, read) in scenarios {
        assert_eq!(limit_read::<NonZeroU32>(written), read, "{scenario}");
    }
}
