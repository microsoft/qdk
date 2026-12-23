// Copyright (c) Microsoft Corporation.
// Licensed under the MIT License.

use std::convert::Into;

use crate::system::LogicalResourceCounts;
use expect_test::{Expect, expect};
use indoc::indoc;
use miette::Report;
use qsc::{
    LanguageFeatures, PackageType, SourceMap, TargetCapabilityFlags,
    interpret::{GenericReceiver, Interpreter, PackageGlobal, Value},
    target::Profile,
};

use crate::{logical_counts_call, logical_counts_expr};

use super::LogicalCounter;

fn run_logical_counts_result(
    source: &str,
    entry: Option<&str>,
) -> Result<LogicalResourceCounts, String> {
    run_logical_counts_with_quantum_seed(source, entry, None)
}

fn run_logical_counts_with_quantum_seed(
    source: &str,
    entry: Option<&str>,
    quantum_seed: Option<u64>,
) -> Result<LogicalResourceCounts, String> {
    let source_map = SourceMap::new([("test".into(), source.into())], entry.map(Into::into));
    let (std_id, store) = qsc::compile::package_store_with_stdlib(TargetCapabilityFlags::all());

    let mut interpreter = match Interpreter::new(
        source_map,
        PackageType::Exe,
        Profile::Unrestricted.into(),
        LanguageFeatures::default(),
        store,
        &[(std_id, None)],
        Default::default(),
    ) {
        Ok(interpreter) => interpreter,
        Err(err) => {
            let mut messages = Vec::new();
            for e in err {
                let report = Report::from(e);
                messages.push(format!("{report:?}"));
            }
            return Err(format!("compilation failed:\n{}", messages.join("\n")));
        }
    };
    if quantum_seed.is_some() {
        interpreter.set_quantum_seed(quantum_seed);
    }
    let mut counter = LogicalCounter::default();
    let mut stdout = std::io::sink();
    let mut out = GenericReceiver::new(&mut stdout);

    match interpreter.eval_entry_with_sim(&mut counter, &mut out, 0) {
        Ok(_) => Ok(counter.logical_resources()),
        Err(err) => {
            let mut messages = Vec::new();
            for e in err {
                let report = Report::from(e);
                messages.push(format!("{report:?}"));
            }
            Err(format!("evaluation failed:\n{}", messages.join("\n")))
        }
    }
}

fn run_logical_counts(source: &str) -> LogicalResourceCounts {
    run_logical_counts_result(source, None)
        .unwrap_or_else(|err| panic!("failed to compute logical counts: {err}"))
}

fn verify_logical_counts(source: &str, entry: Option<&str>, expect: &Expect) {
    let logical_counts = run_logical_counts_result(source, entry)
        .unwrap_or_else(|err| panic!("failed to compute logical counts: {err}"));
    expect.assert_debug_eq(&logical_counts);
}
fn source_global(interpreter: &Interpreter, name: &str) -> Value {
    interpreter
        .source_globals()
        .into_iter()
        .find_map(
            |PackageGlobal {
                 name: global_name,
                 value,
                 ..
             }| (global_name.as_ref() == name).then_some(value),
        )
        .unwrap_or_else(|| panic!("{name} should be present in source globals"))
}

#[test]
fn gates_are_counted() {
    verify_logical_counts(
        indoc! {"
            namespace Test {
                operation Rotate(qs: Qubit[]) : Unit {
                    for q in qs {
                        Rx(1.0, q);
                        Ry(1.0, q);
                        Rz(1.0, q);
                    }
                }

                @EntryPoint()
                operation Main() : Result[] {
                    use qs = Qubit[10];
                    within {
                        T(qs[0]);
                        CCNOT(qs[0], qs[1], qs[2]);
                    }
                    apply {
                        Rotate(qs);
                    }
                    MResetEachZ(qs)
                }
            }
        "},
        None,
        &expect![["
            LogicalResourceCounts {
                num_qubits: 10,
                t_count: 2,
                rotation_count: 30,
                rotation_depth: 5,
                ccz_count: 2,
                ccix_count: 0,
                measurement_count: 10,
                num_compute_qubits: None,
                read_from_memory_count: None,
                write_to_memory_count: None,
                approximate_replay_count: None,
            }
        "]],
    );
}

#[test]
fn lookup_caching_respects_table_contents_under_placement() {
    let counts = run_logical_counts(indoc! {r#"
        namespace Test {
            import Std.ResourceEstimation.*;
            @EntryPoint()
            operation Main() : Unit {
                EnableMemoryComputeArchitecture(2, LeastRecentlyUsed());
                use qs = Qubit[3];
                Controlled Std.TableLookup.Select([qs[0]], ([[false]], [], [qs[1]]));
                Controlled Std.TableLookup.Select([qs[0]], ([[true]], [], [qs[1]]));
                T(qs[2]);
            }
        }
    "#});
    assert_eq!(counts.read_from_memory_count, Some(3));
    assert_eq!(counts.write_to_memory_count, Some(1));
}

#[test]
fn cache_names_and_signed_variants_are_distinct() {
    let mut counter = LogicalCounter::default();
    for (name, variant) in [("A-", 1), ("A", -1)] {
        assert!(counter.begin_caching(name, variant));
        counter.end_caching().expect("matching cache scope");
    }
    assert!(!counter.begin_caching("A-", 1));
    assert!(!counter.begin_caching("A", -1));
}

#[test]
fn automatic_placement_matches_explicit_accesses_after_cached_region() {
    for strategy in [0, 1] {
        let run = |caching: bool| {
            let mut counter = LogicalCounter::default();
            counter.enable_memory_compute(2, strategy);
            for _ in 0..2 {
                if !caching || counter.begin_caching("pair", 0) {
                    counter.assert_compute_qubits([0, 1]).expect("pair fits");
                    if caching {
                        counter.end_caching().expect("matching pair scope");
                    }
                }
                counter.assert_compute_qubits([2]).expect("singleton fits");
            }
            (counter.rfm_count(), counter.wtm_count())
        };
        assert_eq!(run(true), run(false));
    }
}

#[test]
fn automatic_placement_bypasses_existing_entries_and_balances_nested_scopes() {
    let mut counter = LogicalCounter::default();
    assert!(counter.begin_caching("cached", 0));
    counter.end_caching().expect("initial cache entry");
    assert!(!counter.begin_caching("cached", 0));
    assert!(counter.begin_caching("outer", 0));
    counter.enable_memory_compute(2, 0);
    assert!(counter.begin_caching("cached", 0));
    assert!(counter.begin_caching("cached", 0));
    for _ in 0..3 {
        counter.end_caching().expect("matching nested scope");
    }
    assert!(counter.end_caching().is_err());
}

#[test]
fn nested_caching_with_reused_qubits_matches_explicit_execution() {
    let source = indoc! {r#"
        namespace Test {
            import Std.ResourceEstimation.*;
            @EntryPoint()
            operation Main() : Unit {
                EnableMemoryComputeArchitecture(2, LeastRecentlyUsed());
                use qs = Qubit[3];
                for i in 0..5 {
                    if BeginEstimateCaching("outer", 0) {
                        use aux = Qubit();
                        if BeginEstimateCaching("inner", 0) {
                            CNOT(qs[i % 3], aux);
                            Rz(0.3, aux);
                            EndEstimateCaching();
                        }
                        EndEstimateCaching();
                    }
                    H(qs[(i + 1) % 3]);
                }
                T(qs[0]);
            }
        }
    "#};
    let explicit = source
        .replace("BeginEstimateCaching(\"outer\", 0)", "true")
        .replace("BeginEstimateCaching(\"inner\", 0)", "true")
        .replace("EndEstimateCaching();", "");
    let actual = run_logical_counts(source);
    let expected = run_logical_counts(&explicit);
    assert_eq!(actual.num_qubits, 4);
    assert_eq!(actual.rotation_count, 6);
    assert_eq!(actual.rotation_depth, expected.rotation_depth);
    assert_eq!(
        actual.read_from_memory_count,
        expected.read_from_memory_count
    );
    assert_eq!(actual.write_to_memory_count, expected.write_to_memory_count);
}

#[test]
fn cached_lookup_counts_helpers_on_top_of_live_qubits() {
    let counts = run_logical_counts(indoc! {r#"
        namespace Test {
            @EntryPoint()
            operation Main() : Unit {
                use ctl = Qubit();
                use address = Qubit[2];
                use target = Qubit();
                let data = [[true], [false], [true]];
                for i in 0..1 {
                    use held = Qubit[4 * i];
                    Controlled Std.TableLookup.Select([ctl], (data, address, [target]));
                    Controlled Adjoint Std.TableLookup.Select([ctl], (data, address, [target]));
                }
            }
        }
    "#});
    // Four operands, four held qubits, and two nested lookup helpers.
    assert_eq!(counts.num_qubits, 10);
}

#[test]
fn cached_peak_includes_helpers_of_nested_fragments() {
    let counts = run_logical_counts(indoc! {r#"
        namespace Test {
            import Std.ResourceEstimation.*;

            @EntryPoint()
            operation Main() : Unit {
                use ctl = Qubit();
                use address = Qubit[2];
                use target = Qubit();
                let data = [[true], [false], [true]];
                for i in 0..1 {
                    use held = Qubit[4 * i];
                    if BeginEstimateCaching("Lookups", SingleVariant()) {
                        Controlled Std.TableLookup.Select([ctl], (data, address, [target]));
                        Controlled Adjoint Std.TableLookup.Select([ctl], (data, address, [target]));
                        EndEstimateCaching();
                    }
                }
            }
        }
    "#});
    // Four operands, four held qubits, and two helpers of the lookups inside the cached estimate.
    assert_eq!(counts.num_qubits, 10);
}

#[test]
fn cached_peak_includes_nested_hits_and_reused_qubits() {
    use qsc::Backend;

    let mut counter = LogicalCounter::default();
    let allocate = |c: &mut LogicalCounter| c.qubit_allocate().expect("allocation");
    let spare = allocate(&mut counter);
    counter.qubit_release(spare).expect("release");
    assert!(counter.begin_caching("inner", 0));
    let helper = allocate(&mut counter);
    counter.qubit_release(helper).expect("release");
    counter.end_caching().expect("inner");

    assert!(counter.begin_caching("outer", 0));
    let local = allocate(&mut counter);
    assert!(!counter.begin_caching("inner", 0));
    counter.qubit_release(local).expect("release");
    counter.end_caching().expect("outer");
    assert_eq!(counter.logical_resources().num_qubits, 2);

    allocate(&mut counter);
    assert!(!counter.begin_caching("outer", 0));
    assert_eq!(counter.logical_resources().num_qubits, 3);
}

#[test]
fn manual_memory_preserves_cache_hits_and_balanced_transfers() {
    let counts = run_logical_counts(indoc! {r#"
        namespace Test {
            import Std.ResourceEstimation.*;
            @EntryPoint()
            operation Main() : Unit {
                EnableManualMemoryComputeArchitecture();
                use q = Qubit();
                mutable executions = 0;
                for _ in 1..5 {
                    if BeginEstimateCaching("round trip", 0) {
                        Std.Memory.Store(q);
                        Std.Memory.Load(q);
                        set executions += 1;
                        EndEstimateCaching();
                    }
                }
                for _ in 1..executions {
                    T(q);
                }
            }
        }
    "#});
    assert_eq!(counts.t_count, 1);
    assert_eq!(counts.read_from_memory_count, Some(5));
    assert_eq!(counts.write_to_memory_count, Some(5));
}

#[test]
fn estimate_caching_works() {
    verify_logical_counts(
        indoc! {r#"
            namespace Test {
                import Std.ResourceEstimation.*;

                operation Rotate(qs: Qubit[]) : Unit {
                    for q in qs {
                        Rx(1.0, q);
                        Ry(1.0, q);
                        Rz(1.0, q);
                    }
                }

                @EntryPoint()
                operation Main() : Unit {
                    use qs = Qubit[10];
                    mutable count = 0;
                    for _ in 1..10 {
                        if BeginEstimateCaching("Rotate", SingleVariant()) {
                            Rotate(qs);
                            set count += 1;
                            EndEstimateCaching();
                        }
                    }
                    for _ in 1..count {
                        T(qs[0]);
                    }
                }
            }
        "#},
        None,
        &expect![["
            LogicalResourceCounts {
                num_qubits: 10,
                t_count: 1,
                rotation_count: 300,
                rotation_depth: 30,
                ccz_count: 0,
                ccix_count: 0,
                measurement_count: 0,
                num_compute_qubits: None,
                read_from_memory_count: None,
                write_to_memory_count: None,
                approximate_replay_count: None,
            }
        "]],
    );
}

#[test]
fn single_repeat_matches_direct_execution() -> Result<(), String> {
    use qsc::Backend;

    let run = |repeat: bool| -> Result<_, String> {
        let mut counter = LogicalCounter::default();
        let a = counter.qubit_allocate()?;
        let b = counter.qubit_allocate()?;
        let c = counter.qubit_allocate()?;
        counter.rz(0.3, a)?;
        if repeat {
            counter.begin_repeat(1)?;
        }
        counter.rz(0.3, b)?;
        if repeat {
            counter.end_repeat();
        }
        counter.rz(0.3, c)?;
        let counts = counter.logical_resources();
        Ok((counts.rotation_count, counts.rotation_depth))
    };

    assert_eq!(run(false)?, (3, 1));
    assert_eq!(run(true)?, run(false)?);
    Ok(())
}

/// Compare compressed and explicit transfers both inside the block and after it.
#[test]
fn lru_repeated_accesses_match_explicit_execution() {
    let run = |prefix: &[usize], body: &[usize], compact: bool| {
        let mut counter = LogicalCounter::default();
        counter.enable_memory_compute(2, 0);
        let access = |counter: &mut LogicalCounter, qubits: &[usize]| {
            for &q in qubits {
                counter.assert_compute_qubits([q]).expect("one operand");
            }
        };
        access(&mut counter, prefix);
        if compact {
            counter.begin_repeat(1000).expect("valid count");
            access(&mut counter, body);
            counter.end_repeat();
        } else {
            for _ in 0..1000 {
                access(&mut counter, body);
            }
        }
        let before_suffix = (counter.rfm_count(), counter.wtm_count());
        // Probe the exit order: matching totals alone can hide a different
        // eviction victim on the next miss.
        access(&mut counter, &[2, 0, 1]);
        (before_suffix, counter.rfm_count(), counter.wtm_count())
    };
    for (prefix, body) in [
        // Cold start: the two IDs fit, so only the first pass needs reads.
        (&[][..], &[0, 1][..]),
        // Warm start: the first two accesses hit only on the first pass.
        (&[0, 1], &[0, 1, 2]),
        // A duplicate must not consume a prefix slot. Later accesses to 0
        // and 2 still contribute to the measured body cost and exit order.
        (&[0], &[1, 1, 2, 0, 2]),
    ] {
        assert_eq!(run(prefix, body, true), run(prefix, body, false));
    }
}

/// Check that the outer repeat includes first uses from the inner repeat.
/// This fixture reuses the auxiliary ID across iterations; it does not model
/// an allocator that supplies a different ID on each pass.
#[test]
fn nested_lru_repeats_with_a_reused_qubit_id_match_explicit_execution() {
    let source = indoc! {r#"
        namespace Test {
            import Std.ResourceEstimation.*;
            @EntryPoint()
            operation Main() : Unit {
                EnableMemoryComputeArchitecture(3, LeastRecentlyUsed());
                use qs = Qubit[3];
                H(qs[0]);
                within { RepeatEstimates(5); } apply {
                    within { RepeatEstimates(3); } apply {
                        use aux = Qubit();
                        CNOT(qs[1], aux);
                        T(aux);
                    }
                    CNOT(qs[2], qs[0]);
                }
                T(qs[1]);
            }
        }
    "#};
    let explicit = source
        .replace("within { RepeatEstimates(5); } apply", "for _ in 1..5")
        .replace("within { RepeatEstimates(3); } apply", "for _ in 1..3");
    let actual = run_logical_counts(source);
    let expected = run_logical_counts(&explicit);
    assert_eq!(actual.t_count, expected.t_count);
    assert_eq!(actual.num_qubits, expected.num_qubits);
    assert_eq!(
        actual.read_from_memory_count,
        expected.read_from_memory_count
    );
    assert_eq!(actual.write_to_memory_count, expected.write_to_memory_count);
}

/// The first uses of a repeat include the accesses of fragments that are replayed in it.
#[test]
fn fragments_replayed_in_lru_repeats_match_explicit_execution() {
    let source = indoc! {r#"
        namespace Test {
            import Std.ResourceEstimation.*;
            operation Fragment(q : Qubit) : Unit {
                if BeginEstimateCachingWithArguments("Fragment", 0, [], [q]) {
                    T(q);
                    EndEstimateCaching();
                }
            }
            @EntryPoint()
            operation Main() : Unit {
                EnableMemoryComputeArchitecture(3, LeastRecentlyUsed());
                use qs = Qubit[5];
                Fragment(qs[0]);
                within { RepeatEstimates(5); } apply {
                    for q in qs {
                        Fragment(q);
                    }
                }
                T(qs[1]);
            }
        }
    "#};
    let explicit = source
        .replace("within { RepeatEstimates(5); } apply", "for _ in 1..5")
        .replace(
            "if BeginEstimateCachingWithArguments(\"Fragment\", 0, [], [q])",
            "if true",
        )
        .replace("EndEstimateCaching();", "");
    let actual = run_logical_counts(source);
    let expected = run_logical_counts(&explicit);
    assert_eq!(actual.t_count, expected.t_count);
    assert_eq!(
        actual.read_from_memory_count,
        expected.read_from_memory_count
    );
    assert_eq!(actual.write_to_memory_count, expected.write_to_memory_count);
}

#[test]
fn estimate_repeat_works() {
    verify_logical_counts(
        indoc! {r#"
            namespace Test {
                import Std.ResourceEstimation.*;

                operation Rotate(qs: Qubit[]) : Unit {
                    for q in qs {
                        Rx(1.0, q);
                        Ry(1.0, q);
                        Rz(1.0, q);
                    }
                }

                @EntryPoint()
                operation Main() : Unit {
                    use qs = Qubit[10];
                    mutable count = 0;
                    within {
                        RepeatEstimates(10);
                    }
                    apply {
                        Rotate(qs);
                        set count += 1;
                    }
                    for _ in 1..count {
                        T(qs[0]);
                    }
                }
            }
        "#},
        None,
        &expect![[r#"
            LogicalResourceCounts {
                num_qubits: 10,
                t_count: 1,
                rotation_count: 300,
                rotation_depth: 30,
                ccz_count: 0,
                ccix_count: 0,
                measurement_count: 0,
                num_compute_qubits: None,
                read_from_memory_count: None,
                write_to_memory_count: None,
                approximate_replay_count: None,
            }
        "#]],
    );
}

#[test]
fn account_for_estimates_works() {
    verify_logical_counts(
        indoc! {"
            namespace Test {
                import Std.ResourceEstimation.*;

                @EntryPoint()
                operation Main() : Unit {
                    use qs = Qubit[10];
                    AccountForEstimates(
                        [
                            AuxQubitCount(1),
                            TCount(2),
                            RotationCount(3),
                            RotationDepth(4),
                            CczCount(5),
                            MeasurementCount(6),
                        ],
                        PSSPCLayout(),
                        qs);
                }
            }
        "},
        None,
        &expect![["
            LogicalResourceCounts {
                num_qubits: 11,
                t_count: 2,
                rotation_count: 3,
                rotation_depth: 1,
                ccz_count: 5,
                ccix_count: 0,
                measurement_count: 6,
                num_compute_qubits: None,
                read_from_memory_count: None,
                write_to_memory_count: None,
                approximate_replay_count: None,
            }
        "]],
    );
}

#[test]
fn logical_counts_call_counts_callable_with_udt_output() {
    // The callable returns a UDT so stricter backend-preparation paths would
    // impose output-shape constraints here. logical_counts_call should still
    // count gates by invoking the live interpreter directly.
    let source = indoc! {r#"
        namespace Test {
            struct Data {
                tally : Int
            }

            operation Counted() : Data {
                use q = Qubit();
                T(q);
                MResetZ(q);
                new Data { tally = 0 }
            }
        }
    "#};
    let source_map = SourceMap::new([("test".into(), source.into())], None);
    let (std_id, store) = qsc::compile::package_store_with_stdlib(Profile::Base.into());

    let mut interpreter = Interpreter::new(
        source_map,
        PackageType::Lib,
        Profile::Base.into(),
        LanguageFeatures::default(),
        store,
        &[(std_id, None)],
        Default::default(),
    )
    .expect("compilation should succeed");

    let callable = source_global(&interpreter, "Counted");
    let counts = logical_counts_call(&mut interpreter, callable, Value::unit())
        .expect("logical counting should stay on the live interpreter path");

    expect![[r#"
        LogicalResourceCounts {
            num_qubits: 1,
            t_count: 1,
            rotation_count: 0,
            rotation_depth: 0,
            ccz_count: 0,
            ccix_count: 0,
            measurement_count: 1,
            num_compute_qubits: None,
            read_from_memory_count: None,
            write_to_memory_count: None,
            approximate_replay_count: None,
        }
    "#]]
    .assert_debug_eq(&counts);
}

#[test]
fn pauli_i_rotation_for_global_phase_is_noop() {
    verify_logical_counts(
        indoc! {"
            namespace Test {
                @EntryPoint()
                operation Main() : Unit {
                    use q = Qubit();
                    T(q);
                    R(PauliI, 1.0, q);
                }
            }
        "},
        None,
        &expect![[r#"
            LogicalResourceCounts {
                num_qubits: 1,
                t_count: 1,
                rotation_count: 0,
                rotation_depth: 0,
                ccz_count: 0,
                ccix_count: 0,
                measurement_count: 0,
                num_compute_qubits: None,
                read_from_memory_count: None,
                write_to_memory_count: None,
                approximate_replay_count: None,
            }
        "#]],
    );
}

#[test]
fn memory_annotations_work() {
    verify_logical_counts(
        indoc! {"
            namespace Test {
                import Std.Convert.*;
                import Std.Math.*;
                import Std.ResourceEstimation.*;

                @EntryPoint()
                operation Main() : Unit {
                    EnableMemoryComputeArchitecture(10, LeastRecentlyUsed());

                    use controls = Qubit[3];
                    use targets = Qubit[8];
                    use rotations = Qubit[8];

                    for i in 0..7 {
                        ApplyControlledOnInt(i, X, controls, targets[i]);
                    }

                    for i in 0..7 {
                        Controlled Rz([targets[i]], ((PI() / 4.0) * IntAsDouble(i), rotations[i]));
                    }

                    ResetAll(controls + targets + rotations);
                }
            }
        "},
        None,
        &expect![[r#"
            LogicalResourceCounts {
                num_qubits: 20,
                t_count: 4,
                rotation_count: 8,
                rotation_depth: 5,
                ccz_count: 24,
                ccix_count: 0,
                measurement_count: 0,
                num_compute_qubits: Some(
                    10,
                ),
                read_from_memory_count: Some(
                    28,
                ),
                write_to_memory_count: Some(
                    18,
                ),
                approximate_replay_count: None,
            }
        "#]],
    );
}

fn library_interpreter(source: &str) -> Interpreter {
    let source_map = SourceMap::new([("test".into(), source.into())], None);
    let (std_id, store) = qsc::compile::package_store_with_stdlib(TargetCapabilityFlags::all());
    Interpreter::new(
        source_map,
        PackageType::Lib,
        Profile::Unrestricted.into(),
        LanguageFeatures::default(),
        store,
        &[(std_id, None)],
        Default::default(),
    )
    .expect("compilation should succeed")
}

#[test]
#[allow(clippy::too_many_lines)]
fn estimate_caching_matches_execution_with_automatic_memory() {
    // `Fragment` stands in for a table lookup: its estimate is cached by operand count.
    // Each history stops after `steps` steps so that the counts can be compared at every
    // boundary, with caching off and on. The measurement count reports how often the body
    // of `Fragment` was executed.
    let mut interpreter = library_interpreter(indoc! {r#"
        namespace Test {
            import Std.ResourceEstimation.*;

            operation Fragment(cache : Bool, qs : Qubit[]) : Int {
                if not cache or BeginEstimateCachingWithArguments("Fragment", Length(qs), [], qs) {
                    for q in qs {
                        T(q);
                        Rz(0.3, q);
                    }
                    if cache {
                        EndEstimateCaching();
                    }
                    return 1;
                }
                return 0;
            }

            operation WarmThenCold(cache : Bool, capacity : Int, steps : Int) : Unit {
                EnableMemoryComputeArchitecture(capacity, LeastRecentlyUsed());
                use (a, b, c) = (Qubit(), Qubit(), Qubit());
                X(a);
                mutable executions = Fragment(cache, [a]);
                if steps > 1 {
                    X(b);
                    X(c);
                }
                if steps > 2 {
                    executions += Fragment(cache, [a]);
                }
                if steps > 3 {
                    X(b);
                }
                AccountForEstimates([MeasurementCount(executions)], PSSPCLayout(), []);
            }

            operation ColdThenWarm(cache : Bool, capacity : Int, steps : Int) : Unit {
                EnableMemoryComputeArchitecture(capacity, LeastRecentlyUsed());
                use (a, b, c) = (Qubit(), Qubit(), Qubit());
                X(b);
                X(c);
                mutable executions = Fragment(cache, [a]);
                if steps > 1 {
                    X(b);
                }
                if steps > 2 {
                    executions += Fragment(cache, [a]);
                }
                if steps > 3 {
                    X(c);
                }
                if steps > 4 {
                    X(a);
                }
                AccountForEstimates([MeasurementCount(executions)], PSSPCLayout(), []);
            }

            operation OtherRegister(cache : Bool, capacity : Int, steps : Int) : Unit {
                EnableMemoryComputeArchitecture(capacity, LeastRecentlyUsed());
                use (a, b, c) = (Qubit(), Qubit(), Qubit());
                X(a);
                mutable executions = Fragment(cache, [a]);
                if steps > 1 {
                    executions += Fragment(cache, [b]);
                }
                if steps > 2 {
                    X(c);
                }
                if steps > 3 {
                    X(a);
                }
                AccountForEstimates([MeasurementCount(executions)], PSSPCLayout(), []);
            }
        }
    "#});

    // `ledger` lists the (reads, writes) totals after each step. A qubit that is not in
    // compute is read on use, including its first use; when compute is full, the least
    // recently used qubit is written to memory first.
    let mut check = |history: &str, capacity: usize, ledger: &[(u64, u64)], depth: u64| {
        for (step, transfers) in ledger.iter().enumerate() {
            let [explicit, cached] = [false, true].map(|cache| {
                let expr = format!("Test.{history}({cache}, {capacity}, {})", step + 1);
                let counts = logical_counts_expr(&mut interpreter, &expr)
                    .expect("logical counting should succeed");
                assert_eq!(
                    (counts.read_from_memory_count, counts.write_to_memory_count),
                    (Some(transfers.0), Some(transfers.1)),
                    "{expr}"
                );
                if step + 1 == ledger.len() {
                    // Two single-qubit calls, each with one native T and one rotation. With
                    // caching, the second call reuses the operations of the first.
                    assert_eq!(
                        (
                            counts.t_count,
                            counts.rotation_count,
                            counts.rotation_depth,
                            counts.measurement_count
                        ),
                        (2, 2, depth, if cache { 1 } else { 2 }),
                        "{expr}"
                    );
                }
                format!(
                    "{:?}",
                    LogicalResourceCounts {
                        measurement_count: 0,
                        ..counts
                    }
                )
            });
            assert_eq!(cached, explicit, "{history} at capacity {capacity}");
        }
    };

    // The second call has to bring `a` back, which evicts `b`; the probe then reloads `b`.
    check("WarmThenCold", 2, &[(1, 0), (3, 1), (4, 2), (5, 3)], 2);
    // The second call finds `a` in compute and refreshes it, so `X(c)` evicts `b` and the
    // final `X(a)` is free.
    check(
        "ColdThenWarm",
        2,
        &[(3, 1), (4, 2), (4, 2), (5, 3), (5, 3)],
        2,
    );
    // Everything fits: only the three first uses are charged.
    check("ColdThenWarm", 3, &[(3, 0); 5], 2);
    // The second call acts on `b`, so `a` is the qubit that `X(c)` evicts, and its rotation
    // is in the same layer as the rotation on `a`.
    check("OtherRegister", 2, &[(1, 0), (2, 0), (3, 1), (4, 2)], 1);
}

#[test]
fn estimate_caching_follows_measurement_results() {
    // `Uncompute` acts on its arguments depending on a measurement result, like
    // `Adjoint AND`, and is nested in the cached `Chain`. The layer of each rotation depends
    // on the gates before it. The T count reports how often the body of `Chain` was executed.
    let mut interpreter = library_interpreter(indoc! {r#"
        namespace Test {
            import Std.ResourceEstimation.*;

            operation Uncompute(cache : Bool, control : Qubit, target : Qubit) : Unit {
                if not cache or BeginEstimateCachingWithArguments("Uncompute", SingleVariant(), [], [control, target]) {
                    CNOT(control, target);
                    Rz(0.3, target);
                    use helper = Qubit();
                    CCNOT(control, target, helper);
                    H(helper);
                    if MResetZ(helper) == One {
                        CZ(control, target);
                    }
                    if cache {
                        EndEstimateCaching();
                    }
                }
            }

            operation Chain(cache : Bool, qs : Qubit[]) : Int {
                if not cache or BeginEstimateCachingWithArguments("Chain", Length(qs), [], qs) {
                    for i in 1..Length(qs) - 1 {
                        Uncompute(cache, qs[i - 1], qs[i]);
                    }
                    if cache {
                        EndEstimateCaching();
                    }
                    return 1;
                }
                return 0;
            }

            operation Chains(cache : Bool, placement : Bool, calls : Int) : Unit {
                if placement {
                    EnableMemoryComputeArchitecture(3, LeastRecentlyUsed());
                }
                use qs = Qubit[6];
                mutable executions = 0;
                for call in 0..calls - 1 {
                    executions += Chain(cache, qs[call % 3..call % 3 + 3]);
                }
                AccountForEstimates([TCount(executions)], PSSPCLayout(), []);
            }
        }
    "#});

    for placement in [false, true] {
        let mut reused = false;
        for calls in 1..=12 {
            let [explicit, cached] = [false, true].map(|cache| {
                let expr = format!("Test.Chains({cache}, {placement}, {calls})");
                let counts = logical_counts_expr(&mut interpreter, &expr)
                    .expect("logical counting should succeed");
                let executions = counts.t_count;
                let counts = LogicalResourceCounts {
                    t_count: 0,
                    ..counts
                };
                (executions, format!("{counts:?}"))
            });
            assert_eq!(explicit.0, calls);
            reused |= cached.0 < calls;
            assert_eq!(cached.1, explicit.1, "{calls} calls, placement {placement}");
        }
        assert!(reused, "cached operations should be reused");
    }
}

#[test]
fn lookup_caching_keeps_rotation_depth_with_automatic_memory() {
    // The rotations act on qubits that the lookup does not, so they share a layer.
    let counts = run_logical_counts(indoc! {r#"
        namespace Test {
            import Std.ResourceEstimation.*;
            @EntryPoint()
            operation Main() : Unit {
                EnableMemoryComputeArchitecture(8, LeastRecentlyUsed());
                use (x, y, address, target) = (Qubit(), Qubit(), Qubit[2], Qubit[2]);
                Rz(0.3, x);
                Std.TableLookup.Select([[true, false], [false, true], [true, true], [false, false]], address, target);
                Rz(0.3, y);
            }
        }
    "#});
    assert_eq!((counts.rotation_count, counts.rotation_depth), (2, 1));
}

#[test]
fn lookup_caching_keeps_rotation_depth_without_memory_placement() {
    // The one-row lookup is `CNOT(ctl, t)`, on qubits that the rotations do not act on.
    let mut interpreter = library_interpreter(indoc! {r#"
        namespace Test {
            operation Lookup(staggered : Bool, useLookup : Bool) : Unit {
                use (a, b, ctl, t) = (Qubit(), Qubit(), Qubit(), Qubit());
                if staggered { T(a); } else { Rz(0.3, a); }
                if useLookup {
                    Controlled Std.TableLookup.Select([ctl], ([[true]], [], [t]));
                } else {
                    CNOT(ctl, t);
                }
                if staggered { Rz(0.3, a); }
                Rz(0.3, b);
            }
        }
    "#});
    for (staggered, depth) in [(false, 1), (true, 2)] {
        let [gate, lookup] = [false, true].map(|use_lookup| {
            let expr = format!("Test.Lookup({staggered}, {use_lookup})");
            logical_counts_expr(&mut interpreter, &expr).expect("logical counting should succeed")
        });
        assert_eq!(gate.rotation_depth, depth);
        assert_eq!(format!("{lookup:?}"), format!("{gate:?}"));
    }
}

#[test]
fn lookup_caching_respects_table_contents_without_memory_placement() {
    // The second lookup is replayed. Only if its row is true does it act on `t`, which
    // then puts the rotation on `t` after the one on `ctl`.
    let mut interpreter = library_interpreter(indoc! {r#"
        namespace Test {
            operation Lookups(first : Bool, second : Bool) : Unit {
                use (ctl, t) = (Qubit(), Qubit());
                Controlled Std.TableLookup.Select([ctl], ([[first]], [], [t]));
                Rz(0.3, ctl);
                Controlled Std.TableLookup.Select([ctl], ([[second]], [], [t]));
                Rz(0.3, t);
            }
        }
    "#});
    for (first, second, depth) in [(false, true, 2), (true, false, 1)] {
        let expr = format!("Test.Lookups({first}, {second})");
        let counts =
            logical_counts_expr(&mut interpreter, &expr).expect("logical counting should succeed");
        assert_eq!(counts.rotation_depth, depth, "{expr}");
    }
}

#[test]
fn cached_fragment_names_and_signed_variants_are_distinct() {
    let mut counter = LogicalCounter::default();
    counter.enable_memory_compute(2, 0);
    for (name, variant) in [("A-", 1), ("A", -1)] {
        assert!(counter.begin_caching(name, variant));
        counter.end_caching().expect("matching cache scope");
    }
}

#[test]
fn lookups_are_replayed_for_other_tables_of_the_same_dimensions() {
    // `Lookup` passes its table on to a lookup (kind 0), looks up the same data on every
    // call without declaring a table (kind 1), or passes the rows on in reverse order, so
    // that only the nested lookups can be replayed (kind 2). The T count reports how often
    // its body was executed.
    let mut interpreter = library_interpreter(indoc! {r#"
        namespace Test {
            import Std.Arrays.Reversed;
            import Std.ResourceEstimation.*;

            // Four rows for even `salt` and two for odd.
            function Table(salt : Int) : Bool[][] {
                mutable rows = [];
                for i in 0..3 - 2 * (salt % 2) {
                    rows += [[(i + salt) % 3 == 0, (i * salt) % 2 == 1]];
                }
                rows
            }

            operation Lookup(cache : Bool, kind : Int, data : Bool[][], qs : Qubit[]) : Int {
                if not cache or BeginEstimateCachingWithArguments("Lookup", kind, kind == 1 ? [] | data, qs) {
                    Std.TableLookup.Select(kind == 2 ? Reversed(data) | data, qs[0..1], qs[2..3]);
                    if cache {
                        EndEstimateCaching();
                    }
                    return 1;
                }
                return 0;
            }

            operation Lookups(cache : Bool, kind : Int, placement : Bool, calls : Int) : Unit {
                if placement {
                    EnableMemoryComputeArchitecture(4, LeastRecentlyUsed());
                }
                use qs = Qubit[5];
                mutable executions = 0;
                for call in 1..calls {
                    let data = Table(kind == 1 ? 1 | call);
                    executions += Lookup(cache, kind, data, qs[call % 2..call % 2 + 3]);
                    Rz(0.3, qs[call % 5]);
                }
                AccountForEstimates([TCount(executions)], PSSPCLayout(), []);
            }
        }
    "#});

    for (kind, placement) in [
        (0, false),
        (0, true),
        (1, false),
        (1, true),
        (2, false),
        (2, true),
    ] {
        let mut reused = false;
        for calls in 1..=8 {
            let [explicit, cached] = [false, true].map(|cache| {
                let expr = format!("Test.Lookups({cache}, {kind}, {placement}, {calls})");
                let counts = logical_counts_expr(&mut interpreter, &expr)
                    .expect("logical counting should succeed");
                let executions = counts.t_count;
                let counts = LogicalResourceCounts {
                    t_count: 0,
                    ..counts
                };
                (executions, format!("{counts:?}"))
            });
            reused |= cached.0 < calls;
            assert_eq!(
                cached.1, explicit.1,
                "{calls} calls, kind {kind}, placement {placement}"
            );
        }
        assert_eq!(reused, kind != 2, "kind {kind}, placement {placement}");
    }
}

#[test]
fn fragment_with_several_measurements_is_only_replayed_approximately() {
    // The correction after each measurement is a Clifford gate. The T count reports how
    // often the body of `Corrections` was executed.
    let mut interpreter = library_interpreter(indoc! {r#"
        namespace Test {
            import Std.ResourceEstimation.*;

            operation Corrections(cache : Int, qs : Qubit[]) : Int {
                if cache == 0
                    or cache == 1 and BeginEstimateCachingWithArguments("Corrections", SingleVariant(), [], qs)
                    or cache == 2 and BeginApproximateEstimateCachingWithArguments("Corrections", SingleVariant(), [], qs) {
                    for i in 0..1 {
                        use helper = Qubit();
                        CCNOT(qs[i], qs[i + 1], helper);
                        H(helper);
                        if MResetZ(helper) == One {
                            CZ(qs[i], qs[i + 1]);
                        }
                    }
                    if cache != 0 {
                        EndEstimateCaching();
                    }
                    return 1;
                }
                return 0;
            }

            operation Calls(cache : Int) : Unit {
                use qs = Qubit[3];
                mutable executions = 0;
                for _ in 1..12 {
                    executions += Corrections(cache, qs);
                }
                AccountForEstimates([TCount(executions)], PSSPCLayout(), []);
            }
        }
    "#});
    let [explicit, exact, approximate] = [0, 1, 2].map(|cache| {
        logical_counts_expr(&mut interpreter, &format!("Test.Calls({cache})"))
            .expect("logical counting should succeed")
    });
    assert_eq!(format!("{exact:?}"), format!("{explicit:?}"));
    assert_eq!(approximate.t_count, 1);
    assert_eq!(approximate.approximate_replay_count, Some(11));
    assert_eq!(
        (
            approximate.num_qubits,
            approximate.ccz_count,
            approximate.measurement_count
        ),
        (
            explicit.num_qubits,
            explicit.ccz_count,
            explicit.measurement_count
        )
    );
}

#[test]
fn fragments_nested_in_an_approximate_fragment_are_replayed_with_it() {
    // `Inner` measures two qubits, so on its own it is executed on every call. The T count
    // reports how often the body of the outer fragment was executed.
    let mut interpreter = library_interpreter(indoc! {r#"
        namespace Test {
            import Std.ResourceEstimation.*;

            operation Inner(a : Qubit, b : Qubit) : Unit {
                if BeginEstimateCachingWithArguments("Inner", SingleVariant(), [], [a, b]) {
                    for _ in 1..2 {
                        use helper = Qubit();
                        CCNOT(a, b, helper);
                        H(helper);
                        if MResetZ(helper) == One {
                            CZ(a, b);
                        }
                    }
                    EndEstimateCaching();
                }
            }

            operation Calls() : Unit {
                use qs = Qubit[2];
                mutable executions = 0;
                for _ in 1..6 {
                    if BeginApproximateEstimateCachingWithArguments("Outer", SingleVariant(), [], qs) {
                        Inner(qs[0], qs[1]);
                        executions += 1;
                        EndEstimateCaching();
                    }
                }
                AccountForEstimates([TCount(executions)], PSSPCLayout(), []);
            }
        }
    "#});
    let counts = logical_counts_expr(&mut interpreter, "Test.Calls()")
        .expect("logical counting should succeed");
    assert_eq!(counts.t_count, 1);
    assert_eq!((counts.ccz_count, counts.measurement_count), (12, 12));
}

#[test]
fn gates_selected_by_measurements_are_counted_with_caching() {
    // Each call measures twice, and the first result selects a T gate or a CNOT between
    // two rotations. Reusing one run for other results would miss or repeat them.
    let mut interpreter = library_interpreter(indoc! {r#"
        namespace Test {
            import Std.ResourceEstimation.*;

            operation Calls(cache : Bool, placement : Int, selectT : Bool) : Unit {
                if placement >= 0 {
                    EnableMemoryComputeArchitecture(3, placement);
                }
                use (q, a, b) = (Qubit(), Qubit(), Qubit());
                for _ in 1..8 {
                    if not cache or BeginEstimateCachingWithArguments("Draw", selectT ? 1 | 0, [], [q, a, b]) {
                        Rz(0.3, a);
                        H(q);
                        if MResetZ(q) == One {
                            if selectT {
                                T(b);
                            } else {
                                CNOT(a, b);
                            }
                        }
                        H(q);
                        if MResetZ(q) == One {
                            Z(b);
                        }
                        Rz(0.3, b);
                        if cache {
                            EndEstimateCaching();
                        }
                    }
                }
            }
        }
    "#});
    for placement in [-1, 0, 1] {
        for select_t in [false, true] {
            let [explicit, cached] = [false, true].map(|cache| {
                let expr = format!("Test.Calls({cache}, {placement}, {select_t})");
                logical_counts_expr(&mut interpreter, &expr)
                    .expect("logical counting should succeed")
            });
            assert!(!select_t || (1..8).contains(&explicit.t_count));
            assert_eq!(
                format!("{cached:?}"),
                format!("{explicit:?}"),
                "placement {placement}, T gate {select_t}"
            );
        }
    }
}

#[test]
fn cached_estimates_in_a_fragment_are_part_of_it() {
    // Without the qubit that `inner` acts on, its gates are those of `outer`.
    let mut interpreter = library_interpreter(indoc! {r#"
        namespace Test {
            import Std.ResourceEstimation.*;

            operation Calls(cache : Bool) : Unit {
                use q = Qubit();
                mutable executions = 0;
                for _ in 1..3 {
                    if not cache or BeginEstimateCachingWithArguments("outer", SingleVariant(), [], [q]) {
                        if not cache or BeginEstimateCaching("inner", SingleVariant()) {
                            Rz(0.3, q);
                            if cache {
                                EndEstimateCaching();
                            }
                        }
                        executions += 1;
                        if cache {
                            EndEstimateCaching();
                        }
                    }
                }
                AccountForEstimates([TCount(executions)], PSSPCLayout(), []);
            }
        }
    "#});
    let [explicit, cached] = [false, true].map(|cache| {
        logical_counts_expr(&mut interpreter, &format!("Test.Calls({cache})"))
            .expect("logical counting should succeed")
    });
    assert_eq!((explicit.t_count, cached.t_count), (3, 1));
    assert_eq!(
        (cached.rotation_count, cached.rotation_depth),
        (explicit.rotation_count, explicit.rotation_depth)
    );
}

#[test]
fn pending_postselection_bypasses_a_warm_cache_until_consumed() {
    use qsc::Backend;

    let mut counter = LogicalCounter::default();
    let q = counter.qubit_allocate().expect("allocate qubit");
    assert!(counter.begin_caching("measure", 0));
    counter.m(q).expect("initial measurement");
    counter.end_caching().expect("cache measurement");

    counter.post_select_measurements.insert(q, true);
    assert!(counter.begin_caching("measure", 0));
    counter.m(q).expect("consume postselection");
    counter.end_caching().expect("end bypassed scope");
    assert!(counter.post_select_measurements.is_empty());
    assert!(!counter.begin_caching("measure", 0));
    assert_eq!(counter.logical_resources().measurement_count, 3);
}

#[test]
fn nested_postselection_affects_each_uncached_measurement() {
    let counts = run_logical_counts(indoc! {r#"
        import Std.Diagnostics.PostSelectZ;
        import Std.ResourceEstimation.*;

        operation Main() : Unit {
            use q = Qubit();
            for _ in 1..16 {
                if BeginEstimateCaching("outer", 0) {
                    if BeginEstimateCaching("inner", 0) {
                        PostSelectZ(One, q);
                        EndEstimateCaching();
                    }
                    EndEstimateCaching();
                }
                if MResetZ(q) == One { T(q); }
            }
        }
    "#});
    assert_eq!(counts.t_count, 16);
}

#[test]
fn post_selection_to_zero_skips_one_branch() {
    // This shows no T gates are counted because the branch is not taken due
    // to the post-selection.
    verify_logical_counts(
        indoc! {"
                import Std.Diagnostics.PostSelectZ;

                operation Main() : Unit {
                    use q = Qubit();
                    H(q);
                    PostSelectZ(Zero, q);
                    if M(q) == One {
                        T(q);
                    }
                }
            "},
        None,
        &expect![[r#"
            LogicalResourceCounts {
                num_qubits: 1,
                t_count: 0,
                rotation_count: 0,
                rotation_depth: 0,
                ccz_count: 0,
                ccix_count: 0,
                measurement_count: 1,
                num_compute_qubits: None,
                read_from_memory_count: None,
                write_to_memory_count: None,
                approximate_replay_count: None,
            }
        "#]],
    );
}

#[test]
fn post_selection_to_one_takes_one_branch() {
    // This shows one T gate is counted because the branch is taken due
    // to the post-selection.
    verify_logical_counts(
        indoc! {"
                import Std.Diagnostics.PostSelectZ;

                operation Main() : Unit {
                    use q = Qubit();
                    H(q);
                    PostSelectZ(One, q);
                    if M(q) == One {
                        T(q);
                    }
                }
            "},
        None,
        &expect![[r#"
            LogicalResourceCounts {
                num_qubits: 1,
                t_count: 1,
                rotation_count: 0,
                rotation_depth: 0,
                ccz_count: 0,
                ccix_count: 0,
                measurement_count: 1,
                num_compute_qubits: None,
                read_from_memory_count: None,
                write_to_memory_count: None,
                approximate_replay_count: None,
            }
        "#]],
    );
}

#[test]
fn post_selection_can_take_impossible_branch() {
    // This shows one T gate is counted because the branch is taken due
    // to the post-selection.
    verify_logical_counts(
        indoc! {"
                import Std.Diagnostics.PostSelectZ;

                operation Main() : Unit {
                    use q = Qubit();
                    PostSelectZ(One, q);
                    if M(q) == One {
                        T(q);
                    }
                }
            "},
        None,
        &expect![[r#"
            LogicalResourceCounts {
                num_qubits: 1,
                t_count: 1,
                rotation_count: 0,
                rotation_depth: 0,
                ccz_count: 0,
                ccix_count: 0,
                measurement_count: 1,
                num_compute_qubits: None,
                read_from_memory_count: None,
                write_to_memory_count: None,
                approximate_replay_count: None,
            }
        "#]],
    );
}

#[test]
fn manual_memory_load_store() {
    let counts = run_logical_counts(indoc! {"
        operation Main() : Unit {
            Std.ResourceEstimation.EnableManualMemoryComputeArchitecture();

            use qs = Qubit[2];
            Std.Memory.Store(qs[0]);
            Std.Memory.Load(qs[0]);
        }
    "});
    assert_eq!(counts.write_to_memory_count, Some(1));
    assert_eq!(counts.read_from_memory_count, Some(1));
    assert_eq!(counts.num_compute_qubits, Some(1));
    assert_eq!(counts.num_qubits, 2);
}

#[test]
fn manual_memory_complex_circuit_counts() {
    let counts = run_logical_counts(indoc! {"
        operation Main() : Unit {
            Std.ResourceEstimation.EnableManualMemoryComputeArchitecture();

            use qs = Qubit[4];

            // Move two qubits to memory.
            Std.Memory.Store(qs[2]);
            Std.Memory.Store(qs[3]);

            // Compute on hot qubits.
            H(qs[0]);
            CNOT(qs[0], qs[1]);

            // Bring one memory qubit back and use it in a 3-qubit gate.
            Std.Memory.Load(qs[2]);
            CCNOT(qs[0], qs[1], qs[2]);

            // Evict another qubit and load a different one.
            Std.Memory.Store(qs[1]);
            Std.Memory.Load(qs[3]);

            // Two-qubit operation on currently loaded qubits.
            Controlled Z([qs[2]], qs[3]);
        }
    "});

    assert_eq!(counts.write_to_memory_count, Some(3));
    assert_eq!(counts.read_from_memory_count, Some(2));
    assert_eq!(counts.num_compute_qubits, Some(3));
    assert_eq!(counts.num_qubits, 5);
    assert_eq!(counts.ccz_count, 1);
}

#[test]
fn manual_memory_rejects_gate_application() {
    let result = run_logical_counts_result(
        indoc! {"
                operation Main() : Unit {
                    Std.ResourceEstimation.EnableManualMemoryComputeArchitecture();

                    use q = Qubit();
                    Std.Memory.Store(q);
                    X(q);
                }
            "},
        None,
    );

    let err = result.expect_err("expected gate application on memory qubit to fail");
    assert!(
        err.contains("cannot perform computation on memory qubit"),
        "unexpected error: {err}"
    );
}

#[test]
fn manual_memory_ghz_sample() {
    let counts = run_logical_counts(indoc! {"
        operation PrepareGhzStateInMemory(qs: Qubit[]) : Unit {
            let n = Length(qs);
            H(qs[0]);
            for i in 1..n-1 {
                CNOT(qs[i-1], qs[i]);
                Std.Memory.Store(qs[i-1]);
            }
            Std.Memory.Store(qs[n-1]);
        }

        operation Main() : Unit {
            Std.ResourceEstimation.EnableManualMemoryComputeArchitecture();
            use qs = Qubit[10];
            PrepareGhzStateInMemory(qs);
            for i in 0..9 {
                Std.Memory.Load(qs[i]);
                MResetZ(qs[i]);
            }
        }
    "});
    assert_eq!(counts.num_qubits, 12);
    assert_eq!(counts.num_compute_qubits, Some(2));
    assert_eq!(counts.read_from_memory_count, Some(10));
    assert_eq!(counts.write_to_memory_count, Some(10));
}

#[test]
fn manual_memory_rejects_store_on_memory_qubit() {
    let result = run_logical_counts_result(
        indoc! {"
                operation Main() : Unit {
                    Std.ResourceEstimation.EnableManualMemoryComputeArchitecture();

                    use q = Qubit();
                    Std.Memory.Store(q);
                    Std.Memory.Store(q);
                }
            "},
        None,
    );

    let err = result.expect_err("expected storing a memory qubit to fail");
    assert!(
        err.contains("cannot perform Store on memory qubit"),
        "unexpected error: {err}"
    );
}

#[test]
fn manual_memory_rejects_load_on_compute_qubit() {
    let result = run_logical_counts_result(
        indoc! {"
                operation Main() : Unit {
                    Std.ResourceEstimation.EnableManualMemoryComputeArchitecture();

                    use q = Qubit();
                    Std.Memory.Load(q);
                }
            "},
        None,
    );

    let err = result.expect_err("expected loading a compute qubit to fail");
    assert!(
        err.contains("cannot perform Load on compute qubit"),
        "unexpected error: {err}"
    );
}

#[test]
fn is_resource_estimating_is_true() {
    let counts = run_logical_counts(indoc! {r#"
            namespace Test {
                import Std.ResourceEstimation.*;

                @EntryPoint()
                operation Main() : Unit {
                    use q = Qubit();
                    if IsResourceEstimating() {
                        T(q);
                    }
                }
            }
        "#});
    assert_eq!(counts.t_count, 1);
}

#[test]
fn quantum_seed_chooses_measurement_outcomes() {
    // Each measurement that returns One adds a T gate, so the T count depends on the outcomes.
    let source = indoc! {"
        namespace Test {
            @EntryPoint()
            operation Main() : Unit {
                use qs = Qubit[32];
                for q in qs {
                    H(q);
                    if M(q) == One {
                        T(q);
                    }
                }
            }
        }
    "};
    let t_count = |seed| {
        run_logical_counts_with_quantum_seed(source, None, Some(seed))
            .unwrap_or_else(|err| panic!("failed to compute logical counts: {err}"))
            .t_count
    };
    let t_counts: Vec<u64> = (1..=5).map(t_count).collect();
    assert_eq!(t_counts, (1..=5).map(t_count).collect::<Vec<_>>());
    assert!(
        t_counts.iter().any(|&count| count != t_counts[0]),
        "every quantum seed gave the same T count: {t_counts:?}"
    );
}
