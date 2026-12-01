use super::check_one_output_per_shot;
use crate::ErrorKind;
use crate::protocol_contract::ProtocolContract;

/// The runner pairs each output with its shot, so a driver's outputs pass
/// only one per shot; fewer or more fail, naming the contract.
#[test]
fn a_run_accepts_exactly_one_output_per_shot() {
    assert_eq!(check_one_output_per_shot(4, 4), Ok(()));
    for (outputs, shots) in [(1, 4), (2, 1)] {
        let error = check_one_output_per_shot(outputs, shots).expect_err("the outputs miscount");

        assert_eq!(
            error.kind,
            ErrorKind::Failed,
            "{outputs} outputs for {shots} shots"
        );
        assert!(
            ProtocolContract::OneOutputPerShot.is_named_in(&error.message),
            "{error}"
        );
    }
}
