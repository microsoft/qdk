use super::{ErrorKind, ProtocolError, Retry, UnmetRequirement};
use crate::fakes::read_back;
use crate::protocol_rule::ProtocolRule;

/// A part leaves its error's name empty, and the composition holding the
/// part fills it in as the error leaves the part; an error from further
/// below keeps the part it names, so a part holding that part never takes
/// the blame for it.
#[test]
fn an_error_is_named_only_when_no_part_named_it() {
    let scenarios = [
        ("unnamed", ProtocolError::failed("lost power"), "Device"),
        (
            "named below",
            ProtocolError::failed("lost power").named("Simulator"),
            "Simulator",
        ),
        (
            "a mismatch, named when made",
            ProtocolError::mismatch("Simulator", "calibration lapsed"),
            "Simulator",
        ),
    ];

    for (scenario, error, part) in scenarios {
        assert_eq!(error.named("Device").part, part, "{scenario}");
    }
}

/// A caller decides from an error's kind what it may do next. A refusal or
/// a mismatch lets the run go on, promising its call left no lasting
/// effect; only a failure ends the run. A mismatch is no refusal: only a
/// refusal's [`Retry`] says whether the call sent again unchanged may
/// succeed, while a mismatch needs a setup that serves the call.
#[test]
fn only_a_failure_ends_the_run_and_a_mismatch_is_no_refusal() {
    let scenarios = [
        (
            ProtocolError::refused(Retry::Later, "busy"),
            ErrorKind::Refused(Retry::Later),
            true,
            false,
        ),
        (
            ProtocolError::refused(Retry::Never, "no such gate"),
            ErrorKind::Refused(Retry::Never),
            true,
            false,
        ),
        (
            ProtocolError::mismatch("Device", "calibration lapsed"),
            ErrorKind::Mismatch,
            false,
            false,
        ),
        (
            ProtocolError::failed("lost power"),
            ErrorKind::Failed,
            false,
            true,
        ),
    ];

    for (error, kind, refusal, ends_the_run) in scenarios {
        assert_eq!(
            (error.kind, error.is_refusal(), error.ends_the_run()),
            (kind, refusal, ends_the_run),
            "{error}"
        );
    }
}

/// Once a shot's state may have changed below during a call, the call
/// cannot be retried and the run must end the shots it reached: a refusal
/// (for later or for good) or a mismatch becomes a failure naming the
/// rule and keeping what went wrong. A failure stays as it was.
#[test]
fn once_a_shots_state_may_have_changed_below_every_error_ends_the_run() {
    let scenarios = [
        ("refused", ProtocolError::refused(Retry::Later, "busy")),
        (
            "refused for good",
            ProtocolError::refused(Retry::Never, "no such gate"),
        ),
        (
            "a mismatch",
            ProtocolError::mismatch("Device", "calibration lapsed"),
        ),
    ];

    for (scenario, error) in scenarios {
        let what_went_wrong = error.message.clone();
        let failure = error.once_shot_state_may_have_changed();

        assert!(failure.ends_the_run(), "{scenario}: {failure}");
        assert!(
            ProtocolRule::ErrorOnceShotStateMayHaveChanged.is_named_in(&failure.message)
                && failure.message.contains(&what_went_wrong),
            "{scenario}: {failure}"
        );
    }
    let failed = ProtocolError::failed("lost power").named("Device");
    assert_eq!(failed.clone().once_shot_state_may_have_changed(), failed);
}

/// A composition check reports every unmet requirement at once, in one
/// mismatch named for the first requirer, so a user fixes them all in one
/// pass; with none, the composition passes.
#[test]
fn every_unmet_requirement_is_reported_in_one_mismatch() {
    let unmet = vec![
        UnmetRequirement::new("Sampler", "Encoder", "three qubits".into()),
        UnmetRequirement::new("Encoder", "Device", "replay".into()),
    ];

    let error = ProtocolError::for_unmet_requirements(unmet.clone()).expect_err("two unmet");

    assert_eq!(
        (error.kind, error.part.as_str(), &error.unmet_requirements),
        (ErrorKind::Mismatch, "Sampler", &unmet)
    );
    assert!(
        error.message.contains("three qubits") && error.message.contains("replay"),
        "{error}"
    );
    assert_eq!(ProtocolError::for_unmet_requirements(Vec::new()), Ok(()));
}

/// An error made in another process reaches the caller here, who decides
/// from its kind whether to retry and reads which part to fix: an error
/// reads back as itself, in each kind, with its unmet requirements.
#[test]
fn an_error_reads_back_as_itself() {
    let unmet = vec![
        UnmetRequirement::new("Sampler", "Encoder", "three qubits".into()),
        UnmetRequirement::new("Encoder", "Device", "replay".into()),
    ];
    let errors = [
        ProtocolError::for_unmet_requirements(unmet).expect_err("a mismatch"),
        ProtocolError::refused(Retry::Later, "busy").named("Device"),
        ProtocolError::refused(Retry::Never, "no such gate").named("Device"),
        ProtocolError::failed("lost power").named("Device"),
    ];

    for error in errors {
        assert_eq!(read_back(&error).expect("an error reads back"), error);
    }
}
