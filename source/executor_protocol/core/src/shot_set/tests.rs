use std::panic;

use serde_json::json;

use crate::ShotSet;
use crate::fakes::read_back;

/// A run gives one output per shot of its shot set: an empty set has no
/// answer, and a shot named twice would get two outputs. Each list below
/// is refused both when the set is built and when it is read back from
/// another process, and the message says why:
///
/// - no shot at all, which needs at least one;
/// - shot 1 twice in increasing order, as two ranges that overlap give;
/// - shot 3 twice in a list in no order.
///
/// Neither repeat is the list's first shot, so a message naming the first
/// shot would not name the repeat.
#[test]
fn a_shot_set_refuses_no_shots_and_a_shot_named_twice() {
    let lists: [(&[u32], &str); 3] = [
        (&[], "at least one shot"),
        (&[0, 1, 1], "shot 1"),
        (&[5, 3, 1, 3], "shot 3"),
    ];

    for (ids, why) in lists {
        let payload = panic::catch_unwind(|| ShotSet::ids(ids.iter().copied()))
            .expect_err(&format!("{ids:?} is refused when built"));
        let message = payload
            .downcast_ref::<String>()
            .map(String::as_str)
            .or_else(|| payload.downcast_ref::<&str>().copied())
            .expect("the panic carries a message");
        assert!(message.contains(why), "{ids:?}: {message}");

        let read = serde_json::from_value::<ShotSet>(json!(ids))
            .expect_err(&format!("{ids:?} is refused when read back"));
        assert!(read.to_string().contains(why), "{ids:?}: {read}");
    }
}

/// A run's shot set crosses to another process, which gives one output per
/// shot in the set's order: a set reads back as itself, in its order.
#[test]
fn a_shot_set_reads_back_as_itself_in_its_order() {
    for shots in [
        ShotSet::ids([7]),
        ShotSet::ids([3, 1, 2]),
        ShotSet::ids(0..5),
    ] {
        assert_eq!(read_back(&shots).expect("a set reads back"), shots);
    }
}
