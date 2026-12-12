use super::of;
use crate::InstructionSet;

mod sim {
    use serde::{Deserialize, Serialize};

    #[derive(Clone, PartialEq, Serialize, Deserialize)]
    pub struct FakeGates;
    pub struct FakeSimulator<G>(pub G);
}

use sim::{FakeGates, FakeSimulator};

impl InstructionSet for FakeGates {
    type Instruction = ();
    type Readout = ();
    type Status = ();

    fn readouts(&self, (): &()) -> usize {
        0
    }
}

/// A fault names the part at fault by its default name, so a reader finds the
/// part's type from the message; an instruction set that does not name itself
/// is named the same way. A part's type is often generic over its instruction
/// set (`FakeSimulator<FakeGates>`), and its full name holds its module path
/// and its parameters' paths, which hide the part's own name. The default
/// name drops both: `FakeSimulator` for every simulator, whatever its set.
#[test]
fn a_default_name_is_the_type_name_without_path_or_generic_parameters() {
    let gates = FakeGates;
    let cases = [
        ("a plain type", of::<FakeGates>(), "FakeGates"),
        ("a set's default name", gates.name(), "FakeGates"),
        (
            "a generic type",
            of::<FakeSimulator<FakeGates>>(),
            "FakeSimulator",
        ),
        (
            "a nested generic type",
            of::<FakeSimulator<FakeSimulator<FakeGates>>>(),
            "FakeSimulator",
        ),
    ];

    for (case, name, expected) in cases {
        assert_eq!(name, expected, "{case}");
    }
}
