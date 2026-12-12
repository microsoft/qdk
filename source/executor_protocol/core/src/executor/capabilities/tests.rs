use std::num::NonZeroU32;

use serde_json::json;

use crate::fakes::{REPLAY, read_back};
use crate::{CallLimits, Capabilities};

/// A limit of `max_shots_per_call` shots per call, at least one.
fn limit(max_shots_per_call: u32) -> CallLimits {
    CallLimits {
        max_shots_per_call: Some(
            NonZeroU32::new(max_shots_per_call).expect("a limit of at least one shot"),
        ),
        ..CallLimits::default()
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
            "two calls in flight",
            Capabilities {
                features: REPLAY,
                limits: CallLimits {
                    max_calls_in_flight: NonZeroU32::new(2).expect("two calls"),
                    ..limit(1)
                },
            },
        ),
        (
            "the largest count, a limit like any other",
            Capabilities {
                features: REPLAY,
                limits: limit(u32::MAX),
            },
        ),
    ];

    for (scenario, capabilities) in scenarios {
        assert_eq!(
            read_back(&capabilities).expect("capabilities read back"),
            capabilities,
            "{scenario}"
        );
    }
}

/// No limit is written as none, not as a largest count, so a reader reads
/// it as no limit, not as a count.
#[test]
fn no_limit_is_written_as_none_and_read_back_as_no_limit() {
    let written = serde_json::to_value(CallLimits::default()).expect("written");

    assert_eq!(
        written,
        json!({ "max_shots_per_call": null, "max_calls_in_flight": 1 })
    );
    assert_eq!(
        serde_json::from_value::<CallLimits>(written).expect("read back"),
        CallLimits::default()
    );
}

/// A part in another process that states no limit on calls in flight, as
/// one written before that limit existed, takes one call at a time.
#[test]
fn limits_without_calls_in_flight_read_as_one_call_at_a_time() {
    let read = serde_json::from_value::<CallLimits>(json!({ "max_shots_per_call": 4 }))
        .expect("read back");

    assert_eq!(read.max_calls_in_flight, NonZeroU32::MIN);
}

/// A part in another process stating a limit of zero, zero shots per call
/// or zero calls in flight, which would leave no room for any work, is
/// refused when its capabilities are read, not read as no limit.
#[test]
fn a_limit_of_zero_is_refused_when_read() {
    for written in [
        json!({ "max_shots_per_call": 0 }),
        json!({ "max_shots_per_call": null, "max_calls_in_flight": 0 }),
    ] {
        assert!(
            serde_json::from_value::<CallLimits>(written.clone()).is_err(),
            "{written}"
        );
    }
}
