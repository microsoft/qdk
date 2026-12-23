// Copyright (c) Microsoft Corporation.
// Licensed under the MIT License.

use indoc::indoc;
use miette::Report;
use qsc::{
    Backend, LanguageFeatures, PackageType, SourceMap, TargetCapabilityFlags,
    interpret::Interpreter, target::Profile,
};

use crate::{
    instruction_ids::*,
    trace_builder::{TraceBuilder, trace_expr},
};

fn build_interpreter(source: &str) -> Result<Interpreter, String> {
    let source_map = SourceMap::new([("test".into(), source.into())], None);
    let (std_id, store) = qsc::compile::package_store_with_stdlib(TargetCapabilityFlags::all());

    match Interpreter::new(
        source_map,
        PackageType::Exe,
        Profile::Unrestricted.into(),
        LanguageFeatures::default(),
        store,
        &[(std_id, None)],
        Default::default(),
    ) {
        Ok(interpreter) => Ok(interpreter),
        Err(err) => {
            let mut messages = Vec::new();
            for e in err {
                let report = Report::from(e);
                messages.push(format!("{report:?}"));
            }
            Err(format!("compilation failed:\n{}", messages.join("\n")))
        }
    }
}

fn run_trace_result(source: &str) -> Result<crate::Trace, String> {
    let mut interpreter = build_interpreter(source)?;

    trace_expr(&mut interpreter, "Test.Main()")
        .map_err(|err| format!("evaluation failed:\n{}", format_errors(err)))
}

fn run_trace(source: &str) -> crate::Trace {
    run_trace_result(source).unwrap_or_else(|err| panic!("failed to build trace: {err}"))
}

fn run_trace_expect_error(source: &str) -> String {
    match run_trace_result(source) {
        Err(err) => err,
        Ok(_) => panic!("expected an error but trace succeeded"),
    }
}

fn format_errors(errors: Vec<qsc::interpret::Error>) -> String {
    errors
        .into_iter()
        .map(|e| format!("{:?}", Report::from(e)))
        .collect::<Vec<_>>()
        .join("\n")
}

#[test]
fn relabel_across_scopes_preserves_live_qubit_and_reuses_trace_address() {
    let trace = run_trace(indoc! {
        "
        namespace Test {
            @EntryPoint()
            operation Main() : Unit {
                use outer = Qubit();
                if true {
                    use inner = Qubit();
                    Relabel([outer, inner], [inner, outer]);
                }
                use next = Qubit();
                CNOT(outer, next);
            }
        }
        "
    });
    assert_eq!(trace.compute_qubits(), 2);
    let gates: Vec<_> = trace.walk_iter().collect();
    assert_eq!(gates.len(), 1);
    assert_eq!(gates[0].id(), CX);
    assert_eq!(gates[0].qubits(), &[1, 0]);
}

#[test]
fn reuses_released_ids_after_three_way_relabel() -> Result<(), String> {
    let mut builder = TraceBuilder::default();
    let a = builder.qubit_allocate()?;
    let b = builder.qubit_allocate()?;
    let c = builder.qubit_allocate()?;
    builder.qubit_swap_id(a, b)?;
    builder.qubit_swap_id(b, c)?;

    // The trace addresses of (a, b, c) are now (1, 2, 0).
    builder.qubit_release(b)?;
    builder.qubit_release(c)?;
    let first = builder.qubit_allocate()?;
    let second = builder.qubit_allocate()?;
    assert_eq!((first, second), (c, b));
    builder.ccx(a, first, second)?;
    let trace = builder.into_trace();
    assert_eq!(trace.compute_qubits(), 3);
    assert_eq!(trace.walk_iter().next().expect("CCX").qubits(), &[1, 0, 2]);
    Ok(())
}

#[test]
fn supports_x_cx_ccx_and_measurements() {
    let trace = run_trace(indoc! {
        "
        namespace Test {
            @EntryPoint()
            operation Main() : Unit {
                use (a, b, c) = (Qubit(), Qubit(), Qubit());
                X(a);
                CNOT(a, b);
                CCNOT(a, b, c);
                let _ = M(a);
                let _ = MResetZ(b);
            }
        }
        "
    });

    assert_eq!(trace.compute_qubits(), 3);
    assert_eq!(trace.num_gates(), 5);

    let ids: Vec<u64> = trace.walk_iter().map(|gate| gate.id()).collect();
    assert_eq!(ids, vec![PAULI_X, CX, CCX, MEAS_Z, MEAS_RESET_Z]);
}

#[test]
fn supports_single_qubit_and_phase_family() {
    let mut builder = TraceBuilder::default();
    let q = builder.qubit_allocate().expect("allocate should succeed");

    builder.h(q).expect("H should be supported");
    builder.s(q).expect("S should be supported");
    builder.sadj(q).expect("SAdj should be supported");
    builder.sx(q).expect("SX should be supported");
    builder.t(q).expect("T should be supported");
    builder.tadj(q).expect("TAdj should be supported");
    builder.y(q).expect("Y should be supported");
    builder.z(q).expect("Z should be supported");

    let trace = builder.into_trace();
    let ids: Vec<u64> = trace.walk_iter().map(|gate| gate.id()).collect();
    assert_eq!(ids, vec![H, S, S_DAG, SQRT_X, T, T_DAG, PAULI_Y, PAULI_Z]);
}

#[test]
fn supports_controlled_and_rotation_families() {
    let mut builder = TraceBuilder::default();
    let q0 = builder
        .qubit_allocate()
        .expect("first allocate should succeed");
    let q1 = builder
        .qubit_allocate()
        .expect("second allocate should succeed");

    builder.cy(q0, q1).expect("CY should be supported");
    builder.cz(q0, q1).expect("CZ should be supported");
    builder.swap(q0, q1).expect("SWAP should be supported");

    builder.rx(0.1, q0).expect("Rx should be supported");
    builder.ry(0.2, q0).expect("Ry should be supported");
    builder.rz(0.3, q0).expect("Rz should be supported");
    builder.rxx(0.4, q0, q1).expect("Rxx should be supported");
    builder.ryy(0.5, q0, q1).expect("Ryy should be supported");
    builder.rzz(0.6, q0, q1).expect("Rzz should be supported");

    // Label permutation should remap subsequent operations and not emit a gate.
    builder
        .qubit_swap_id(q0, q1)
        .expect("qubit_swap_id should be supported");
    builder.x(q0).expect("X after relabel should be supported");
    builder.x(q1).expect("X after relabel should be supported");

    let trace = builder.into_trace();
    let ops: Vec<_> = trace.walk_iter().collect();

    let ids: Vec<u64> = ops.iter().map(|g| g.id()).collect();
    assert_eq!(
        ids,
        vec![CY, CZ, SWAP, RX, RY, RZ, RXX, RYY, RZZ, PAULI_X, PAULI_X]
    );

    let params: Vec<Vec<f64>> = ops.iter().map(|g| g.params().to_vec()).collect();
    assert_eq!(
        params,
        vec![
            vec![],
            vec![],
            vec![],
            vec![0.1],
            vec![0.2],
            vec![0.3],
            vec![0.4],
            vec![0.5],
            vec![0.6],
            vec![],
            vec![],
        ]
    );

    // After qubit_swap_id(q0, q1), operations on q0/q1 target swapped trace qubits.
    assert_eq!(ops[9].qubits(), &[q1 as u64]);
    assert_eq!(ops[10].qubits(), &[q0 as u64]);
}

#[test]
fn post_selection_one_controls_branch() {
    let trace = run_trace(indoc! {
        "
        namespace Test {
            import Std.Diagnostics.PostSelectZ;

            @EntryPoint()
            operation Main() : Unit {
                use q = Qubit();
                PostSelectZ(One, q);
                if M(q) == One {
                    X(q);
                }
            }
        }
        "
    });
    let ids: Vec<u64> = trace.walk_iter().map(|gate| gate.id()).collect();
    assert_eq!(ids, vec![MEAS_Z, PAULI_X]);
}

#[test]
fn post_selection_zero_controls_branch() {
    let trace = run_trace(indoc! {
        "
        namespace Test {
            import Std.Diagnostics.PostSelectZ;

            @EntryPoint()
            operation Main() : Unit {
                use q = Qubit();
                PostSelectZ(Zero, q);
                if M(q) == One {
                    X(q);
                }
            }
        }
        "
    });
    let ids: Vec<u64> = trace.walk_iter().map(|gate| gate.id()).collect();
    assert_eq!(ids, vec![MEAS_Z]);
}

#[test]
fn measurement_branch_is_observed_both_ways_over_multiple_runs() {
    let trace = run_trace(indoc! {
        "
        namespace Test {
            @EntryPoint()
            operation Main() : Unit {
                use q = Qubit();
                for _ in 1..100 {
                    H(q);
                    if M(q) == One {
                        X(q);
                    }
                }
            }
        }
        "
    });

    let gate_counts = trace.gate_counts();
    assert_eq!(gate_counts.get(&H), Some(&100));
    assert_eq!(gate_counts.get(&MEAS_Z), Some(&100));

    let x_count = gate_counts.get(&PAULI_X).copied().unwrap_or(0);
    assert!(
        (25..=75).contains(&x_count),
        "expected X count to be between 25 and 75, got {x_count}"
    );
}

/// Compare cold, warmed, and nested allocation cycles through placement and the loop exit.
#[test]
fn repeated_temporaries_match_explicit_execution() {
    use crate::{DynamicMemoryCompute, TraceTransform, Unmemory};
    for (prefix, body, count) in [
        ("Step();", "Step();", 4),
        ("", "Step();", 5),
        ("", "within { RepeatEstimates(3); } apply { Step(); }", 4),
    ] {
        let source = format!(
            r"
            namespace Test {{
                import Std.ResourceEstimation.*;
                operation Step() : Unit {{
                    use qs = Qubit[3];
                    for q in qs {{ H(q); H(q); }}
                }}
                @EntryPoint()
                operation Main() : Unit {{
                    {prefix}
                    within {{ RepeatEstimates({count}); }} apply {{ {body} }}
                    Step();
                }}
            }}"
        );
        let explicit = source
            .replace("within { RepeatEstimates(3); } apply", "for _ in 1..3")
            .replace(
                &format!("within {{ RepeatEstimates({count}); }} apply"),
                &format!("for _ in 1..{count}"),
            );
        let compact = run_trace(&source);
        let flat = run_trace(&explicit);
        let walk = |t: &crate::Trace| {
            t.walk_iter()
                .map(|g| (g.id(), g.qubits().to_vec()))
                .collect::<Vec<_>>()
        };
        assert_eq!(walk(&compact), walk(&flat));
        let place = DynamicMemoryCompute::new(2);
        let placed = place.transform(&compact).expect("place compact");
        assert_eq!(
            walk(&placed),
            walk(&place.transform(&flat).expect("place explicit"))
        );
        assert_eq!(
            walk(&Unmemory.transform(&placed).expect("recover logical IDs")),
            walk(&flat)
        );
        if !prefix.is_empty() {
            let counts = placed.gate_counts();
            assert_eq!(counts[&READ_FROM_MEMORY], 5);
            assert_eq!(counts[&WRITE_TO_MEMORY], 6);
        }
    }
}

/// Dormant allocation cycles must advance the suffix but not force placement to unroll.
#[test]
fn unused_temporary_cycle_does_not_drive_placement() {
    use crate::{DynamicMemoryCompute, TraceTransform};
    for body in ["", "H(q[1]); H(q[1]);"] {
        let trace = run_trace(&format!(
            r"
            namespace Test {{
                import Std.ResourceEstimation.*;
                @EntryPoint()
                operation Main() : Unit {{
                    if true {{ use w = Qubit[3]; H(w[0]); H(w[0]); }}
                    within {{ RepeatEstimates(100000); }} apply {{
                        use q = Qubit[3];
                        {body}
                    }}
                    use r = Qubit();
                    H(r); H(r);
                }}
            }}"
        ));
        assert_eq!(trace.deep_iter().last().expect("suffix").0.qubits(), &[2]);
        let placed = DynamicMemoryCompute::new(2)
            .transform(&trace)
            .expect("bounded placement");
        assert!(placed.deep_iter().count() < 16);
        assert_eq!(
            placed.gate_counts()[&H],
            if body.is_empty() { 4 } else { 200_004 }
        );
    }
}

/// An inner allocation cycle can cancel before the outer state check.
#[test]
fn nested_repeat_rejects_unsupported_state_changes() {
    for (operation, reason) in [
        ("Relabel([a, b], [b, a]);", "Relabel"),
        ("PostSelectZ(Zero, a); let _ = M(a);", "postselection"),
    ] {
        let error = run_trace_expect_error(&format!(
            r"
            namespace Test {{
                import Std.ResourceEstimation.*;
                import Std.Diagnostics.PostSelectZ;
                @EntryPoint()
                operation Main() : Unit {{
                    use a = Qubit();
                    use b = Qubit();
                    within {{ RepeatEstimates(4); }} apply {{
                        within {{ RepeatEstimates(2); }} apply {{
                            use q = Qubit[2];
                            H(q[0]); H(q[0]);
                        }}
                        {operation}
                        H(a); H(a);
                    }}
                }}
            }}"
        ));
        assert!(
            error.contains(&format!("cannot replay {reason}")),
            "{error}"
        );
    }
}

/// A later iteration can reference a label absent from the stored gate.
#[test]
fn placement_revalidates_temporary_ids_after_width_change() {
    use crate::{DynamicMemoryCompute, Error, TraceTransform};
    let mut trace = run_trace(indoc! {"
        namespace Test {
            import Std.ResourceEstimation.*;
            @EntryPoint()
            operation Main() : Unit {
                within { RepeatEstimates(4); } apply {
                    use q = Qubit[3];
                    H(q[0]); H(q[0]);
                }
            }
        }
    "});
    trace.set_compute_qubits(2);
    for capacity in [1, 2] {
        assert!(matches!(
            DynamicMemoryCompute::new(capacity).transform(&trace),
            Err(Error::InvalidTraceQubit { qubit: 2, width: 2 })
        ));
    }
}

/// Exercise a non-involutory allocation cycle without unrolling a large count.
#[test]
fn temporary_cycle_advances_exit_stack() {
    use qsc::interpret::Value;
    let mut builder = TraceBuilder::default();
    let store = qsc::fir::PackageStore::default();
    builder
        .custom_intrinsic(
            "BeginRepeatEstimatesInternal",
            Value::Int(1_000_000_000_000),
            &store,
        )
        .expect("repeat intrinsic")
        .expect("begin repeat");
    let [a, b, c] = std::array::from_fn(|_| builder.qubit_allocate().expect("allocate"));
    builder.h(a).expect("record first operand");
    for q in [a, c, b] {
        builder.qubit_release(q).expect("release");
    }
    builder.finish_repeat().expect("advance allocator");
    let exit: [usize; 3] = std::array::from_fn(|_| builder.qubit_allocate().expect("suffix"));
    assert_eq!(exit, [b, c, a]);
    let trace = builder.into_trace();
    assert_eq!(trace.deep_iter().count(), 1);
    assert_eq!(
        trace
            .walk_iter()
            .take(4)
            .map(|g| g.qubits()[0])
            .collect::<Vec<_>>(),
        [0, 1, 2, 0]
    );
}

/// A changed live set cannot be represented by a permutation of scratch IDs.
#[test]
fn repeat_rejects_escaping_allocation() {
    let source = indoc! {"
        namespace Test {
            import Std.ResourceEstimation.*;
            @EntryPoint()
            operation Main() : Unit {
                BeginRepeatEstimates(2);
                use q = Qubit();
                H(q);
                EndRepeatEstimates();
                H(q);
            }
        }
    "};
    let error = run_trace_expect_error(source);
    assert!(
        error.contains("balance temporary qubit allocations"),
        "{error}"
    );
}

#[test]
fn repeat_estimates_creates_repeated_block() {
    let trace = run_trace(indoc! {
        "
        namespace Test {
            import Std.ResourceEstimation.*;

            @EntryPoint()
            operation Main() : Unit {
                use q = Qubit();
                BeginRepeatEstimates(3);
                X(q);
                MResetZ(q);
                EndRepeatEstimates();
            }
        }
        "
    });

    // The repeated body has two gates and is repeated 3 times.
    assert_eq!(trace.num_gates(), 6);
    assert_eq!(trace.depth(), 6);

    let gate_counts = trace.gate_counts();
    assert_eq!(gate_counts.get(&PAULI_X), Some(&3));
    assert_eq!(gate_counts.get(&MEAS_RESET_Z), Some(&3));

    let rendered = trace.to_string();
    assert!(
        rendered.contains("repeat 3"),
        "expected rendered trace to include repeat block, got:\n{rendered}"
    );
}

#[test]
fn estimate_caching_is_a_no_op() {
    let trace = run_trace(indoc! {r#"
        namespace Test {
            import Std.ResourceEstimation.*;

            @EntryPoint()
            operation Main() : Unit {
                use q = Qubit();
                if BeginEstimateCaching("Rotate", SingleVariant()) {
                    X(q);
                    EndEstimateCaching();
                }
            }
        }
    "#});

    assert_eq!(trace.compute_qubits(), 1);
    assert_eq!(trace.num_gates(), 1);

    let ids: Vec<u64> = trace.walk_iter().map(|gate| gate.id()).collect();
    assert_eq!(ids, vec![PAULI_X]);
}

#[test]
fn is_resource_estimating_is_true() {
    let trace = run_trace(indoc! {r#"
        namespace Test {
            import Std.ResourceEstimation.*;

            @EntryPoint()
            operation Main() : Unit {
                use q = Qubit();
                if IsResourceEstimating() {
                    X(q);
                } else {
                    H(q);
                }
            }
        }
    "#});

    let ids: Vec<u64> = trace.walk_iter().map(|gate| gate.id()).collect();
    assert_eq!(ids, vec![PAULI_X]);
}

#[test]
fn load_and_store_emit_memory_gates() {
    let mut builder = TraceBuilder::default();
    let q = builder.qubit_allocate().expect("allocate should succeed");

    builder.load(q).expect("load should succeed");
    builder.store(q).expect("store should succeed");

    let trace = builder.into_trace();
    let ids: Vec<u64> = trace.walk_iter().map(|gate| gate.id()).collect();
    assert_eq!(ids, vec![READ_FROM_MEMORY, WRITE_TO_MEMORY]);
}

#[test]
fn enable_memory_compute_architecture_is_a_no_op() {
    let trace = run_trace(indoc! {r#"
        namespace Test {
            import Std.ResourceEstimation.*;

            @EntryPoint()
            operation Main() : Unit {
                EnableMemoryComputeArchitecture(10, LeastRecentlyUsed());
            }
        }
    "#});

    assert_eq!(trace.num_gates(), 0);
}

#[test]
fn account_for_estimates_is_rejected() {
    let err = run_trace_expect_error(indoc! {r#"
        namespace Test {
            import Std.ResourceEstimation.*;

            @EntryPoint()
            operation Main() : Unit {
                use qs = Qubit[1];
                AccountForEstimates([TCount(1)], PSSPCLayout(), qs);
            }
        }
    "#});

    assert!(
        err.contains("IntrinsicFail"),
        "unexpected error message: {err}"
    );
}

#[test]
fn end_repeat_without_begin_fails() {
    let err = run_trace_expect_error(indoc! {
        "
        namespace Test {
            import Std.ResourceEstimation.*;

            @EntryPoint()
            operation Main() : Unit {
                EndRepeatEstimates();
            }
        }
        "
    });

    assert!(
        err.contains("IntrinsicFail"),
        "unexpected error message: {err}"
    );
}

#[test]
fn streaming_is_independent_of_capacity_order_and_duplicates() {
    use crate::{PSSPC, StreamError, TraceEntry, stream_psspc};

    let mut interpreter = build_interpreter(indoc! {
        "
        namespace Test {
            @EntryPoint()
            operation Main() : Unit {
                use qs = Qubit[5];
                for i in 0..8191 {
                    T(qs[i % 5]);
                }
                Rz(0.3, qs[0]);
            }
        }
        "
    })
    .expect("valid program");
    let entry = || TraceEntry::Expression("Test.Main()");
    let policies = [PSSPC::new(12, false), PSSPC::new(20, true)];
    assert!(matches!(
        stream_psspc(&mut interpreter, entry(), &[], &policies),
        Err(StreamError::NoCapacities)
    ));
    let capacities = [3, 1, 5, 3];
    let (groups, width) =
        stream_psspc(&mut interpreter, entry(), &capacities, &policies).expect("valid placements");
    assert_eq!(width, 5);
    assert_eq!(groups.len(), capacities.len());
    for (group, capacity) in groups.iter().zip(capacities) {
        let (single, single_width) =
            stream_psspc(&mut interpreter, entry(), &[capacity], &policies)
                .expect("valid single placement");
        assert_eq!(width, single_width);
        let [single] = single.as_slice() else {
            panic!("expected one layout group");
        };
        assert_eq!(group.len(), policies.len());
        assert_eq!(single.len(), policies.len());
        for (actual, expected) in group.iter().zip(single) {
            assert_eq!(actual.compute_qubits(), expected.compute_qubits());
            assert_eq!(actual.memory_qubits(), expected.memory_qubits());
            assert_eq!(actual.depth(), expected.depth());
            assert_eq!(actual.get_resource_states(), expected.get_resource_states());
            assert_eq!(
                actual.base_error().to_bits(),
                expected.base_error().to_bits()
            );
        }
    }
}

#[test]
fn quantum_seed_makes_measurement_dependent_traces_reproducible() {
    let source = indoc! {
        "
        namespace Test {
            @EntryPoint()
            operation Main() : Unit {
                use target = Qubit();
                for _ in 1..64 {
                    use q = Qubit();
                    H(q);
                    if MResetZ(q) == One { X(target); } else { Z(target); }
                }
                Reset(target);
            }
        }
        "
    };
    let trace = || {
        let mut interpreter = build_interpreter(source).expect("interpreter should build");
        interpreter.set_quantum_seed(Some(1));
        trace_expr(&mut interpreter, "Test.Main()")
            .expect("trace should build")
            .to_string()
    };
    let first = trace();
    assert!(first.contains("X(") && first.contains("Z("), "{first}");
    assert_eq!(first, trace());
}
