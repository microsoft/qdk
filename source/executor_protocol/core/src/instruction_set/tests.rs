use serde::{Deserialize, Serialize};

use crate::InstructionSet;
use crate::fakes::{FakeCoinSet, FakeFlip};

/// The smallest set: one instruction, a coin flip that reads one coin. Its
/// instruction type admits only valid instructions, so the set states only
/// its readouts, and checks each flip as valid, with that width.
#[test]
fn a_set_that_states_only_its_readouts_checks_each_instruction_with_them() {
    assert_eq!(FakeCoinSet.readouts(&FakeFlip), 1);
    assert_eq!(FakeCoinSet.check(&FakeFlip), Ok(1));
}

/// Coins read from a device's specification at run time: one type for
/// every device, each value named by its specification. It keeps the
/// default `fits`.
#[derive(Clone, Serialize, Deserialize)]
struct FakeSpecifiedCoinSet(String);

impl InstructionSet for FakeSpecifiedCoinSet {
    type Instruction = FakeFlip;
    type Readout = bool;
    type Status = ();

    fn name(&self) -> &str {
        &self.0
    }

    fn readouts(&self, _: &FakeFlip) -> usize {
        1
    }
}

/// A lab's coins and the QDK's coins are one type, read at run time under
/// two names: by default, a set fits itself and any set of its name, and
/// refuses another, naming the set it does not fit.
#[test]
fn a_set_fits_by_default_only_a_set_of_its_own_name() {
    let lab = FakeSpecifiedCoinSet("lab coins".into());
    let qdk = FakeSpecifiedCoinSet("QDK coins".into());

    assert_eq!(lab.fits(&lab), Ok(()), "itself");
    assert_eq!(
        lab.fits(&FakeSpecifiedCoinSet("lab coins".into())),
        Ok(()),
        "its name"
    );
    let why = qdk.fits(&lab).expect_err("another name");
    assert!(why.contains("lab coins"), "{why}");
}
