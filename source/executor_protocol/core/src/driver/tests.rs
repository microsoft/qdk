use crate::block_on;

use crate::fakes::{FakeGateSet, FakeInterpreterDriver, FakeSimulatorExecutor};
use crate::prelude::*;
use crate::{Runner, ShotSet};

/// An interpreter reads each shot's coin, then sends the instructions the
/// coin decided: copy it onto a second qubit, or not. Run as a driver, each
/// shot's copy reads its own coin, so each shot continued with what its
/// own readout decided. Over 64 shots both coin values occur, so a driver
/// sending the same instructions to every shot would miscopy some.
#[test]
fn a_shot_continues_with_the_instructions_its_readout_decided() {
    let shots = ShotSet::ids(0..64);

    let records = FakeInterpreterDriver(FakeGateSet::all(2))
        .on(FakeSimulatorExecutor::new(FakeGateSet::all(2)))
        .and_then(|mut runner| block_on(runner.run(&shots, 7)))
        .expect("the simulator runs the interpreter");

    assert!(
        records.iter().any(|[coin, _]| *coin) && records.iter().any(|[coin, _]| !coin),
        "the coins differ across the shots"
    );
    assert!(records.iter().all(|[coin, copy]| coin == copy));
}
