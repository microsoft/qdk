use super::{RUN_WITH_A_FIXED_SEED, check_fixed_seed};
use crate::composition::{AdapterExecutorComposition, ExecutorLast};
use crate::fakes::{
    FakeForwardingAdapter, FakeGateSet, FakeSimulatorExecutor, MID_SHOT_READOUTS, REPLAY,
};
use crate::protocol_contract::ProtocolContract;
use crate::{Capabilities, ErrorKind, Features};

/// A simulator offering `features`, alone as an executor composition, as
/// composing places it.
fn simulator(features: Features) -> ExecutorLast<FakeSimulatorExecutor> {
    ExecutorLast::new(
        FakeSimulatorExecutor::new(FakeGateSet::all(2)).with_capabilities(Capabilities {
            features,
            ..Capabilities::default()
        }),
    )
}

/// A run with a fixed seed promises that a rerun records the same, so it
/// passes only on an executor that replays. Otherwise it is a mismatch: the
/// run needs replay from the executor, named, even under an adapter, which
/// replays only what its executor replays.
#[test]
fn a_fixed_seed_passes_only_on_an_executor_that_replays() {
    assert_eq!(check_fixed_seed(&simulator(REPLAY)), Ok(()));
    let through_profiler = AdapterExecutorComposition::new(
        FakeForwardingAdapter::new("Profiler"),
        simulator(MID_SHOT_READOUTS),
    );

    for refused in [
        check_fixed_seed(&simulator(MID_SHOT_READOUTS)),
        check_fixed_seed(&through_profiler),
    ] {
        let refused = refused.expect_err("an executor that does not replay");

        assert_eq!(refused.kind, ErrorKind::Mismatch);
        let [unmet] = refused.unmet_requirements.as_slice() else {
            panic!("one unmet requirement: {refused}");
        };
        assert_eq!(
            (unmet.requirer.as_str(), unmet.provider.as_str()),
            (RUN_WITH_A_FIXED_SEED, "FakeSimulatorExecutor")
        );
        assert!(
            ProtocolContract::RequiredFeatures.is_named_in(&unmet.reason)
                && unmet.reason.contains("replay"),
            "{unmet}"
        );
    }
}
