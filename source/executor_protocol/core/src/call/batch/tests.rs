use crate::ShotId;
use crate::fakes::{FakeGate, FakeGateSet, read_back};

use super::{Batch, readouts_by_shot};

/// A call of two batches whose shots give different readout counts: shots
/// 0 and 1 measure both qubits, shot 2 measures none. Its four readouts
/// split two for each of the first batch's shots, none for the third; a
/// short reply of three leaves the second shot one readout, and a long
/// reply of five splits as four, its fifth readout ignored.
#[test]
fn a_calls_readouts_split_by_shot_in_call_order() {
    let set = FakeGateSet::all(2);
    let measured = [ShotId(0), ShotId(1)];
    let unmeasured = [ShotId(2)];
    let measure_both = [FakeGate::Mz(0), FakeGate::Mz(1)];
    let flip = [FakeGate::X(0)];
    let call = [
        Batch::new(&measured, &measure_both),
        Batch::new(&unmeasured, &flip),
    ];
    let readouts = [false, true, true, true];
    let long = [false, true, true, true, true];
    let replies: [(&[bool], [&[bool]; 3]); 3] = [
        (&readouts, [&[false, true], &[true, true], &[]]),
        (&readouts[..3], [&[false, true], &[true], &[]]),
        (&long, [&[false, true], &[true, true], &[]]),
    ];

    for (reply, expected) in replies {
        let split: Vec<_> = readouts_by_shot(&call, &set, reply).collect();
        assert_eq!(
            split,
            [
                (ShotId(0), expected[0]),
                (ShotId(1), expected[1]),
                (ShotId(2), expected[2]),
            ],
            "{} readouts",
            reply.len()
        );
    }
}

/// A part that moves a batch's shots into other calls counts each shot's
/// readouts: one shot of a batch that flips a qubit and measures two gives
/// the two measurements' readouts, not one per instruction, and the batch
/// gives them once for each of its three shots; a batch that measures
/// nothing gives none.
#[test]
fn a_batch_gives_its_instructions_readouts_once_per_shot() {
    let set = FakeGateSet::all(2);
    let shots = [ShotId(0), ShotId(1), ShotId(2)];
    let flip_and_measure = [FakeGate::X(0), FakeGate::Mz(0), FakeGate::Mz(1)];
    let flip = [FakeGate::X(0)];

    for (instructions, per_shot) in [(&flip_and_measure[..], 2), (&flip[..], 0)] {
        let batch = Batch::new(&shots, instructions);

        assert_eq!(
            (batch.readouts_per_shot(&set), batch.readouts(&set)),
            (per_shot, per_shot * shots.len()),
            "{instructions:?}"
        );
    }
}

/// An adapter that rewrites a batch, as a translation does, keeps whether
/// its sender checked it, so that the executor composition below checks
/// what the sender asked for, and only that.
#[test]
fn a_rewritten_batch_keeps_its_senders_check_mark() {
    let sent_shots = [ShotId(0), ShotId(1)];
    let sent = [FakeGate::X(0)];
    let rewritten_shots = [ShotId(0), ShotId(1), ShotId(2)];
    let rewritten = [FakeGate::X(0), FakeGate::X(1), FakeGate::X(2)];

    for checked in [false, true] {
        let batch: Batch<'_, FakeGateSet> = Batch::new(&sent_shots, &sent).checked_if(checked);

        let rewrite: Batch<'_, FakeGateSet> = batch.with(&rewritten_shots, &rewritten);

        assert_eq!(rewrite.is_checked(), checked);
    }
}

/// A shot's id crosses to another process with its batch, and a part there
/// keeps the shot's state under it: an id reads back as itself, the
/// largest one included.
#[test]
fn a_shot_id_reads_back_as_itself() {
    for shot in [ShotId(0), ShotId(7), ShotId(u32::MAX)] {
        assert_eq!(read_back(&shot).expect("an id reads back"), shot);
    }
}
