use serde::{Deserialize, Serialize};

use crate::InstructionSet;
use crate::fakes::{FakeCoinSet, FakeFlip};

/// The smallest instruction set: one instruction, a coin flip that reads
/// one coin. Its instruction type admits only valid instructions, so the
/// set states only its readouts, and checks each flip as valid, with that
/// width.
#[test]
fn a_set_that_states_only_its_readouts_checks_each_instruction_with_them() {
    assert_eq!(FakeCoinSet.readouts(&FakeFlip), 1);
    assert_eq!(FakeCoinSet.check(&FakeFlip), Ok(1));
}

/// Coins read from a device's specification at run time: one type for
/// every device, each value named by its specification and holding the
/// device's coin count. It keeps the default `fits`.
#[derive(Clone, PartialEq, Serialize, Deserialize)]
struct FakeSpecifiedCoinSet {
    /// The specification's name for the instruction set.
    name: String,
    /// How many coins the device holds.
    coins: u32,
}

impl FakeSpecifiedCoinSet {
    /// The instruction set a specification of `name` gives, with `coins`
    /// coins.
    fn read(name: &str, coins: u32) -> Self {
        Self {
            name: name.into(),
            coins,
        }
    }
}

impl InstructionSet for FakeSpecifiedCoinSet {
    type Instruction = FakeFlip;
    type Readout = bool;
    type Status = ();

    fn name(&self) -> &str {
        &self.name
    }

    fn readouts(&self, _: &FakeFlip) -> usize {
        1
    }
}

/// Two devices' coins are one type, read at run time: by default, an
/// instruction set fits only an equal set, built apart or not. Two devices
/// whose specifications share a name but not a coin count do not fit, nor
/// do two sets named otherwise; each refusal names the set not fitted.
#[test]
fn a_set_fits_by_default_only_an_equal_set() {
    let lab = FakeSpecifiedCoinSet::read("lab coins", 2);

    assert_eq!(lab.fits(&lab), Ok(()), "itself");
    assert_eq!(
        lab.fits(&FakeSpecifiedCoinSet::read("lab coins", 2)),
        Ok(()),
        "an equal set built apart"
    );
    for (case, receiver) in [
        ("the same name", FakeSpecifiedCoinSet::read("lab coins", 5)),
        ("another name", FakeSpecifiedCoinSet::read("QDK coins", 2)),
    ] {
        let why = lab.fits(&receiver).expect_err(case);
        assert!(why.contains(&receiver.name), "{case}: {why}");
    }
}
