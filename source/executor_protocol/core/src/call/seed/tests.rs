use std::collections::BTreeSet;

use crate::fakes::read_back;
use crate::{Seed, ShotId};

/// Seeds drawn from a run's seed and a shot's id.
type SeedsOf = fn(Seed, ShotId) -> Vec<u64>;

/// A run's seed is the caller's, so that a seeded run replays; with none,
/// it is drawn afresh, so that two unseeded runs differ.
#[test]
fn a_runs_seed_is_the_callers_or_a_fresh_draw() {
    assert_eq!(Seed::of_run(Some(7)), Seed(7), "the caller's seed");
    assert_ne!(Seed::of_run(None), Seed::of_run(None), "two fresh draws");
}

/// A part draws each shot's randomness from `Seed::shot`, and a second source
/// of randomness, such as a noise model, from `Seed::derive`. Each group below
/// holds seeds that must be unrelated, or two shots would flip the same coins,
/// or the noise would follow the executor's draws:
///
/// - sixteen shots of one run;
/// - one shot in two runs;
/// - a shot, and another shot in a nearby run (seeds 7 and 6, shots 3 and
///   2), as a user who repeats an experiment with consecutive seeds;
/// - a run and the seeds it derives, in two namespaces;
/// - a run's draws and its derived seeds, in namespaces 0 and 1, as a
///   part that takes both a stream and a noise model's seed;
/// - a shot in the executor's seed and in a derived one.
///
/// Each seed is also the same when drawn again.
#[test]
fn separate_shots_runs_and_sources_draw_separate_seeds() {
    let run = Seed(7);
    let shot = ShotId(3);
    let groups: [(&str, SeedsOf); 6] = [
        ("shots of a run", |run, _| {
            (0..16).map(|id| run.shot(ShotId(id))).collect()
        }),
        ("a shot in two runs", |run, shot| {
            vec![run.shot(shot), Seed(run.0 + 1).shot(shot)]
        }),
        ("another shot of a nearby run", |run, shot| {
            vec![run.shot(shot), Seed(run.0 ^ 1).shot(ShotId(shot.0 ^ 1))]
        }),
        ("a run and its derived seeds", |run, _| {
            vec![run.0, run.derive(1).0, run.derive(2).0]
        }),
        ("a run's draws and its derived seeds", |run, _| {
            let mut seeds: Vec<u64> = run.draws().take(4).collect();
            seeds.extend([run.derive(0).0, run.derive(1).0]);
            seeds
        }),
        ("a shot in two sources", |run, shot| {
            vec![run.shot(shot), run.derive(1).shot(shot)]
        }),
    ];

    for (group, seeds) in groups {
        let drawn = seeds(run, shot);
        let distinct: BTreeSet<_> = drawn.iter().collect();
        assert_eq!(distinct.len(), drawn.len(), "{group}: {drawn:?}");
        assert_eq!(seeds(run, shot), drawn, "{group} drawn again");
    }
}

/// A part that needs many draws from one seed, such as a noise model or a
/// shuffled order, takes them from `Seed::draws`, the `SplitMix64` stream
/// from the seed. The same seed gives the same draws on every platform, so a
/// run replays, and a part that repeats the generator elsewhere draws the
/// same values. The expected values are the first five outputs of any
/// `SplitMix64` implementation seeded with 0 and with 1234567.
#[test]
fn draws_are_split_mix64_from_the_seed() {
    let streams: [(u64, [u64; 5]); 2] = [
        (
            0,
            [
                0xE220_A839_7B1D_CDAF,
                0x6E78_9E6A_A1B9_65F4,
                0x06C4_5D18_8009_454F,
                0xF88B_B8A8_724C_81EC,
                0x1B39_896A_51A8_749B,
            ],
        ),
        (
            1_234_567,
            [
                6_457_827_717_110_365_317,
                3_203_168_211_198_807_973,
                9_817_491_932_198_370_423,
                4_593_380_528_125_082_431,
                16_408_922_859_458_223_821,
            ],
        ),
    ];

    for (seed, expected) in streams {
        let drawn: Vec<u64> = Seed(seed).draws().take(5).collect();
        assert_eq!(drawn, expected, "seed {seed}");
    }
}

/// A run's seed crosses to another process with each call, and a part
/// there draws each shot's randomness from it: a seed reads back as
/// itself, the largest one included, so a replayed shot draws the same.
#[test]
fn a_seed_reads_back_as_itself() {
    for seed in [Seed(0), Seed(7), Seed(u64::MAX)] {
        assert_eq!(read_back(&seed).expect("a seed reads back"), seed);
    }
}
