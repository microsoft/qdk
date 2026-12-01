use std::task::Poll;

use super::RunFailure;
use crate::{ProtocolError, Retry};

/// A failure is given to every later call of its run, without calling
/// below. A refusal or a mismatch says nothing ran, so the run goes on and
/// the later call is executed.
#[test]
fn only_a_failure_is_given_to_every_later_call_without_executing_it() {
    let scenarios = [
        ("a failure", ProtocolError::failed("lost power"), true),
        (
            "a refusal",
            ProtocolError::refused(Retry::Later, "busy"),
            false,
        ),
        (
            "a mismatch",
            ProtocolError::mismatch("Device", "the calibration lapsed"),
            false,
        ),
    ];

    for (scenario, error, ends_the_run) in scenarios {
        let mut failure = RunFailure::default();
        let first = failure.during(|| Poll::Ready(Err(error.clone())));
        let mut executed = false;
        let later = failure.during(|| {
            executed = true;
            Poll::Ready(Ok(()))
        });

        assert_eq!(first, Poll::Ready(Err(error.clone())), "{scenario}");
        assert_eq!(
            (later, executed),
            if ends_the_run {
                (Poll::Ready(Err(error)), false)
            } else {
                (Poll::Ready(Ok(())), true)
            },
            "{scenario}"
        );
    }
}
