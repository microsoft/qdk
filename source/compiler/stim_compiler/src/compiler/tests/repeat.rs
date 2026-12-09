// Copyright (c) Microsoft Corporation.
// Licensed under the MIT License.

use crate::compiler::tests::check;
use expect_test::expect;
use indoc::indoc;
use qdk_simulators::noise_config::NoiseConfig;
use qsc::{SourceMap, compile::package_store_with_stdlib, hir::PackageId, target::Profile};

fn printed_qsharp(stim: &str) -> String {
    let mut noise = NoiseConfig::NOISELESS;
    crate::compile_to_qsharp(stim, &mut noise).expect("STIM should compile to Q#")
}

fn printed_source(stim: &str) -> SourceMap {
    SourceMap::new([("Stim.qs".into(), printed_qsharp(stim).into())], None)
}

fn noise_config(stim: &str) -> String {
    let mut noise = NoiseConfig::NOISELESS;
    crate::compile_to_qsharp_ast(stim, &mut noise).expect("valid noise chains");
    noise.to_string()
}

fn qir_from_printed_source(stim: &str, profile: Profile) -> String {
    let caps = profile.into();
    let (std_id, store) = package_store_with_stdlib(caps);
    qsc::codegen::qir::get_qir(
        printed_source(stim),
        Default::default(),
        caps,
        store,
        &[(PackageId::CORE, None), (std_id, None)],
    )
    .expect("printed Q# should compile for the requested profile")
    .qir
}

fn check_direct_qir_matches_unrolled(repeated: &str, unrolled: &str) {
    for profile in [
        Profile::Base,
        Profile::AdaptiveRI,
        Profile::AdaptiveRIF,
        Profile::Adaptive,
    ] {
        let compile = |stim: &str| {
            let mut noise = NoiseConfig::NOISELESS;
            let ast = crate::compile_to_qsharp_ast(stim, &mut noise)
                .expect("STIM should compile to an AST");
            let caps = profile.into();
            let (std_id, mut store) = package_store_with_stdlib(caps);
            qsc::codegen::qir::get_qir_from_ast(
                &mut store,
                &[(PackageId::CORE, None), (std_id, None)],
                ast,
                SourceMap::new([("circuit.stim".into(), stim.into())], None),
                caps,
            )
            .expect("the generated AST should compile to QIR")
            .qir
        };
        assert!(
            compile(repeated) == compile(unrolled),
            "repeated and unrolled circuits should emit the same {profile:?} QIR"
        );
    }
}

#[test]
fn nested_measured_repeat_collected_at_101_sites_matches_unrolled_qir() {
    let repeated = "REPEAT 101 {\nX 0\nREPEAT 9 {\nM 0\n}\n}\n";
    let outer_round = "X 0\n".to_owned() + &"M 0\n".repeat(9);
    check_direct_qir_matches_unrolled(repeated, &outer_round.repeat(101));
}

#[test]
fn sibling_measured_repeats_on_101_distinct_wires_match_unrolled_qir() {
    let sites = (0..101).map(|wire| (format!("X {wire}\n"), format!("MR {wire}\n")));
    let repeated = sites
        .clone()
        .map(|(prep, body)| format!("{prep}REPEAT 9 {{\n{body}}}\n"))
        .collect::<String>();
    let unrolled = sites
        .map(|(prep, body)| prep + &body.repeat(9))
        .collect::<String>();
    check_direct_qir_matches_unrolled(&repeated, &unrolled);
}

#[test]
fn adaptive_gate_only_repeat_has_one_gate_site() {
    let qir = qir_from_printed_source("REPEAT 100 {\nH 0\n}\nM 0", Profile::Adaptive);
    assert_eq!(qir.matches("call void @H(").count(), 1);
    assert!(qir.contains("br i1"));
}

#[test]
fn adaptive_mpp_shares_compute_and_uncompute_without_sharing_measurements() {
    let stim = "REPEAT 128 {\nMPP(0.125) X0*Y1*X2*Z3*Y4\n}\nM 0 1 2 3 4";
    let ir = qir_from_printed_source(stim, Profile::Adaptive);
    assert_eq!(
        ir.matches("define internal void @Stim_MppBasis_XYXZY(")
            .count(),
        1
    );
    assert_eq!(
        ir.matches("define internal void @Stim_MppBasis_XYXZY__Adj(")
            .count(),
        1
    );
    let calls: Vec<_> = ir
        .lines()
        .filter(|line| line.contains("call void @"))
        .collect();
    let rounds: Vec<_> = calls
        .windows(4)
        .filter(|calls| calls[0].contains("@Stim_MppBasis_XYXZY("))
        .collect();
    assert_eq!(rounds.len(), 128);
    for (id, round) in rounds.into_iter().enumerate() {
        let result_arg = format!("ptr inttoptr (i64 {id} to ptr))");
        assert!(round[1].contains("@__quantum__qis__m__body(") && round[1].ends_with(&result_arg));
        assert!(round[2].contains("@Stim_MppBasis_XYXZY__Adj("));
        assert!(
            round[3].contains("@__quantum__rt__readout_noise(") && round[3].ends_with(&result_arg)
        );
    }
    assert_eq!(
        ir.matches("call void @__quantum__rt__result_record_output(")
            .count(),
        133
    );
}

#[test]
fn canonical_mpp_basis_is_reused_across_wires_signs_and_readout_probabilities() {
    let stim = "X 2\n".to_owned() + &"MPP Z0*Y1*X2\nMPP(0.25) !X9*Z4*Y6\n".repeat(16);
    let qs = printed_qsharp(&stim);
    assert_eq!(qs.matches("operation Stim_MppBasis_").count(), 1);
    assert_eq!(
        qs.matches("Stim_MppBasis_ZYX(qs[2], qs[1], qs[0]);")
            .count(),
        16
    );
    assert_eq!(
        qs.matches("Stim_MppBasis_ZYX(qs[5], qs[3], qs[4]);")
            .count(),
        16
    );
}

#[test]
fn negative_all_z_basis_keeps_first_use_mapping_and_original_uncompute() {
    let repeated = "REPEAT 64 {\nMPP !Z9*Z3*Z4*Z7\n}\nM 3 4 7 9";
    // Wire 4 is touched before the focus wire 3, but the helper takes the focus first.
    assert!(printed_qsharp(repeated).contains("Stim_MppBasis_ZZZZ(qs[1], qs[0], qs[2], qs[3]);"));
    let explicit = "CX 4 3 7 3 9 3\nX 3\nM 3\nX 3\nCX 9 3 7 3 4 3\n".repeat(64) + "M 3 4 7 9";
    assert_eq!(
        qir_from_printed_source(repeated, Profile::Base),
        qir_from_printed_source(&explicit, Profile::Base)
    );
}

#[test]
fn repeated_mpp_with_permuted_axes_uses_distinct_basis_helpers() {
    let qs = printed_qsharp("REPEAT 31 {\nMPP X0*Y1*Z2 Z0*X1*Y2\n}");
    assert_eq!(qs.matches("operation Stim_MppBasis_XYZ(").count(), 1);
    assert_eq!(qs.matches("operation Stim_MppBasis_ZXY(").count(), 1);
}

#[test]
fn short_all_z_repeat_keeps_its_basis_inline() {
    let qs = printed_qsharp("REPEAT 9 {\nMPP Z0*Z1*Z2*Z3\n}");
    assert!(!qs.contains("Stim_MppBasis_"));
    assert!(qs.contains("CNOT("));
}

#[test]
fn adjoint_basis_restores_eigenstate_and_negation_stays_per_measurement() {
    let stim = "H 0 1\nS 1\nX 2\nREPEAT 18 {\nMPP X0*Y1*Z2 !X0*Y1*Z2\n}\nH 0\nS_DAG 1\nH 1\nM 0 1 2\nR 0 1 2";
    let expected = ["One", "Zero"]
        .into_iter()
        .cycle()
        .take(36)
        .chain(["Zero", "Zero", "One"])
        .collect::<Vec<_>>()
        .join(", ");
    assert_eq!(simulate_printed_source(stim), format!("[{expected}]"));
}

#[test]
fn adaptive_measured_rounds_share_a_single_expensive_gate_decomposition() {
    let stim = "R 0 1 2\nREPEAT 128 {\nSQRT_YY 0 1\nM 2\n}\nM 0 1";
    let ir = qir_from_printed_source(stim, Profile::Adaptive);
    assert_eq!(ir.matches("define internal void @Stim_SQRT_YY(").count(), 1);
    assert_eq!(ir.matches("call void @Stim_SQRT_YY(").count(), 128);
    assert_eq!(
        ir.matches("call void @__quantum__rt__result_record_output(")
            .count(),
        130
    );
}

#[test]
fn aliases_on_different_wire_pairs_use_the_same_gate_definition() {
    let stim = "CZSWAP 3 2\nSWAPCZ 7 11\n".repeat(4) + "M 3 2 7 11";
    let qs = printed_qsharp(&stim);
    assert_eq!(qs.matches("operation Stim_CZSWAP(").count(), 1);
    assert_eq!(qs.matches("Stim_CZSWAP(qs[0], qs[1]);").count(), 4);
    assert_eq!(qs.matches("Stim_CZSWAP(qs[2], qs[3]);").count(), 4);
    let explicit =
        "H 3\nCX 3 2\nCX 2 3\nH 2\nH 7\nCX 7 11\nCX 11 7\nH 11\n".repeat(4) + "M 3 2 7 11";
    assert_eq!(
        qir_from_printed_source(&stim, Profile::Base),
        qir_from_printed_source(&explicit, Profile::Base)
    );
}

#[test]
fn shared_ccz_keeps_target_first_qubit_allocation_but_control_first_call_order() {
    let stim = "CCZ 10 5 7\n".repeat(9) + "M 10 5 7";
    let explicit = "H 7\nCCX 10 5 7\nH 7\n".repeat(9) + "M 10 5 7";
    assert_eq!(
        printed_qsharp(&stim)
            .matches("Stim_CCZ(qs[1], qs[2], qs[0]);")
            .count(),
        9
    );
    assert_eq!(
        qir_from_printed_source(&stim, Profile::AdaptiveRI),
        qir_from_printed_source(&explicit, Profile::AdaptiveRI)
    );
}

#[test]
fn short_single_qubit_recipe_needs_more_reuse_than_a_long_recipe() {
    let short = printed_qsharp("REPEAT 5 {\nH_XY 0\nM 1\n}");
    let long = printed_qsharp("REPEAT 5 {\nSQRT_YY 0 2\nM 1\n}");
    assert!(!short.contains("Stim_H_XY"));
    assert!(long.contains("operation Stim_SQRT_YY("));

    let often = "REPEAT 25 {\nH_XY 0\nM 1\n}\nM 0";
    assert!(printed_qsharp(often).contains("operation Stim_H_XY(arg0 : Qubit)"));
    let explicit = "X 0\nS 0\nM 1\n".repeat(25) + "M 0";
    assert_eq!(
        qir_from_printed_source(often, Profile::AdaptiveRIF),
        qir_from_printed_source(&explicit, Profile::AdaptiveRIF)
    );
}

#[test]
fn counted_gate_loop_does_not_need_a_helper_for_its_single_recipe() {
    let qs = printed_qsharp("REPEAT 128 {\nSQRT_YY 0 1\n}\nM 0 1");
    assert!(qs.contains("for _ in 1..128"));
    assert!(!qs.contains("Stim_SQRT_YY"));
}

#[test]
fn measured_round_does_not_wrap_a_decomposition_already_shared_by_a_gate_run() {
    let qs = printed_qsharp("REPEAT 128 {\nSQRT_YY 0 1\nX 1\nH 0\nM 2\n}");
    assert!(qs.contains("let gates_0 = () =>"));
    assert!(!qs.contains("Stim_SQRT_YY"));
}

#[test]
fn base_measured_repeat_matches_explicit_sequence() {
    let gates = "X 3\nH 2\nCX 2 3\nM 1\n";
    let repeated = format!("REPEAT 4 {{\n{gates}}}\n");
    assert_eq!(
        qir_from_printed_source(&repeated, Profile::Base),
        qir_from_printed_source(&gates.repeat(4), Profile::Base)
    );
}

#[test]
fn adaptive_measured_repeat_shares_noise_and_keeps_all_results() {
    let qir = qir_from_printed_source(
        "M 4\nREPEAT 10 {\nCX rec[-1] 8\nX_ERROR(0.1) 3 2 0\nM 1\n}\nCX rec[-2] 8",
        Profile::Adaptive,
    );
    assert_eq!(qir.matches("call void @noise_intrinsic_0(").count(), 3);
    assert_eq!(
        qir.matches("call void @__quantum__rt__result_record_output(")
            .count(),
        11
    );
}

fn simulate_printed_source(stim: &str) -> String {
    let caps = Profile::Unrestricted.into();
    let (std_id, store) = package_store_with_stdlib(caps);
    let mut interpreter = qsc::interpret::Interpreter::new(
        printed_source(stim),
        qsc::PackageType::Exe,
        caps,
        Default::default(),
        store,
        &[(PackageId::CORE, None), (std_id, None)],
        Default::default(),
    )
    .expect("printed Q# should compile");
    interpreter
        .eval_entry(&mut qsc::interpret::output::StoringReceiver::default())
        .expect("repeated circuit should run")
        .to_string()
}

// Neither end commutes with the other. The prefix uses {0, 1, 2}; the suffix uses {0, 1, 3}.
const OVERLAPPING_ROUND: &str = "X 0\nCX 0 1\nX 2\nM 0 1\nX 1\nCX 1 0\nX 3\n";

#[test]
fn adaptive_boundaries_pass_the_union_of_qubits_once() {
    let stim = format!("REPEAT 128 {{\n{OVERLAPPING_ROUND}}}");
    let qir = qir_from_printed_source(&stim, Profile::Adaptive);
    let entry = qir
        .split_once("define i64 @ENTRYPOINT__main()")
        .unwrap()
        .1
        .split_once("\n}")
        .unwrap()
        .0;
    let shared: Vec<_> = entry
        .lines()
        .filter(|l| l.contains("call void @.lambda"))
        .collect();
    assert_eq!(shared.len(), 127);
    assert!(shared.iter().all(|l| *l == shared[0]));
    assert_eq!(shared[0].matches("ptr inttoptr").count(), 4);
    for id in 0..4 {
        assert!(shared[0].contains(&format!("ptr inttoptr (i64 {id} to ptr)")));
    }
    assert_eq!(entry.matches("call void @gates_0(").count(), 1);
    assert_eq!(entry.matches("call void @gates_1(").count(), 1);
}

#[test]
fn noncommuting_boundaries_preserve_first_middle_last_and_post_repeat_lookback() {
    let round = OVERLAPPING_ROUND.replace("M 0 1\n", "M 0\nX 1\nCX 0 1\nX 1\nM 1\n");
    let stim = format!("REPEAT 97 {{\n{round}}}\nCX rec[-2] 4\nM 0 1 2 3 4\nR 0 1 2 3 4");
    // The middle gate run acts between the two measurements. The recorded pairs cycle through
    // 10, 11, 00, 01; after round 97's suffix the state of wires 0 and 1 is 01.
    let expected = ["One", "Zero", "One", "One", "Zero", "Zero", "Zero", "One"]
        .into_iter()
        .cycle()
        .take(2 * 97)
        .chain(["Zero", "One", "One", "One", "One"])
        .collect::<Vec<_>>()
        .join(", ");
    assert_eq!(simulate_printed_source(&stim), format!("[{expected}]"));
}

#[test]
fn short_rounds_keep_separate_gate_runs_despite_overlapping_qubits() {
    let text = printed_qsharp(&format!("REPEAT 7 {{\n{OVERLAPPING_ROUND}}}"));
    assert!(text.contains("collected += round_0();"));
    assert_eq!(text.matches("let gates_").count(), 2);
    assert!(!text.contains("let between_"));
}

#[test]
fn disjoint_gate_runs_are_not_fused_even_for_long_repeats() {
    let text = printed_qsharp("REPEAT 999 {\nH 0 1 2\nM 6\nX 3 4 5\n}");
    assert_eq!(text.matches("let gates_").count(), 2);
    assert!(!text.contains("let between_"));
}

#[test]
fn base_boundary_operations_inline_to_the_explicit_sequence() {
    let round = "X 0\nCX 0 1\nX 2\nM 4\nX 1\nCX 1 0\nX 3\n";
    let repeated = format!("REPEAT 97 {{\n{round}}}");
    assert_eq!(
        qir_from_printed_source(&repeated, Profile::Base),
        qir_from_printed_source(&round.repeat(97), Profile::Base)
    );
}

#[test]
fn fused_boundary_preserves_correlated_noise_chains_and_readout_noise() {
    let round = "E(0.125) X2\nELSE_CORRELATED_ERROR(0.25) Z0\nX 1\nM(0.125) 0\nX 1\nE(0.25) X2\nELSE_CORRELATED_ERROR(0.5) Z0\n";
    let repeated = format!("REPEAT 97 {{\n{round}}}");
    let explicit = round.repeat(97);
    assert!(printed_qsharp(&repeated).contains("let between_"));
    assert_eq!(noise_config(&repeated), noise_config(&explicit));
    assert_eq!(
        qir_from_printed_source(&repeated, Profile::AdaptiveRIF),
        qir_from_printed_source(&explicit, Profile::AdaptiveRIF)
    );
}

#[test]
fn captured_qubits_preserve_measurement_order_in_simulation() {
    let results = simulate_printed_source("REPEAT 3 {\nX 5\nX 6\nX 5\nM 6\n}\nM 5\nR 6");
    assert_eq!(results, "[One, Zero, One, Zero]");
}

#[test]
fn require_inside_repeat_still_restarts_the_enclosing_select() {
    let body = "REQUIRE rec[-1]\nX 1\n";
    let repeated = format!("SELECT {{\nM 0\nREPEAT 2 {{\n{body}}}\n}}\nM 1");
    let explicit = format!("SELECT {{\nM 0\n{body}{body}}}\nM 1");
    assert_eq!(
        qir_from_printed_source(&repeated, Profile::Adaptive),
        qir_from_printed_source(&explicit, Profile::Adaptive)
    );
}

#[test]
fn outlined_controlled_gate_captures_both_operands_but_not_the_measured_qubit() {
    check(
        indoc! {"
            REPEAT 2 {
                CH 9 2
                H 9
                S 2
                M 11
            }
        "},
        &expect![[r#"
            namespace Stim {
                @EntryPoint()
                operation Main() : Result[] {
                    use qs = Qubit[3];
                    let q_0 = qs[0];
                    let q_1 = qs[1];
                    let gates_0 = () => {
                        Controlled H([q_0], q_1);
                        H(q_0);
                        S(q_1);
                    };
                    gates_0();
                    let r_0 = M(qs[2]);
                    gates_0();
                    let r_1 = M(qs[2]);
                    [r_0, r_1]
                }
            }"#]],
    );
}

#[test]
fn annotations_do_not_turn_two_inline_gates_into_a_lambda() {
    let round = "H 0\nTICK\nX 1\nM 0\n";
    assert_eq!(
        printed_qsharp(&format!("REPEAT 3 {{\n{round}}}")),
        printed_qsharp(&round.repeat(3))
    );
}

#[test]
fn identity_run_emits_neither_a_lambda_nor_unused_qubits() {
    assert_eq!(
        printed_qsharp("REPEAT 2 {\nI 3 2 1\nM 0\n}"),
        printed_qsharp("M 0\nM 0")
    );
}

#[test]
fn counted_feedback_loop_reads_the_same_preceding_measurement() {
    check(
        "M 9\nREPEAT 3 {\nCX rec[-1] 3\n}",
        &expect![[r#"
            namespace Stim {
                @EntryPoint()
                operation Main() : Result[] {
                    use qs = Qubit[2];
                    let r_0 = M(qs[0]);
                    for _ in 1..3 {
                        if r_0 == One {
                            X(qs[1]);
                        };
                    };
                    [r_0]
                }
            }"#]],
    );
}

#[test]
fn adaptive_feedback_reuses_one_branch_per_correction_with_distinct_result_inputs() {
    let stim = "R 0 1 2 3\nH 3\nM 0\nREPEAT 63 {\nX 0\nM 0\nCX rec[-1] 1\nCY rec[-2] 2\nCZ rec[-1] 3\n}\nH 3\nM 1 2 3";
    let text = printed_qsharp(stim);
    assert!(text.contains("let feedback_0 = (lookback_1, lookback_2) =>"));
    assert!(text.contains("feedback_0(r_1, r_0);"));
    assert!(text.contains("feedback_0(r_63, r_62);"));
    let qir = qir_from_printed_source(stim, Profile::Adaptive);
    assert_eq!(qir.matches("br i1").count(), 3);
    assert_eq!(
        qir.matches("call void @__quantum__rt__result_record_output(")
            .count(),
        67
    );
}

#[test]
fn feedback_at_the_chunk_boundary_switches_from_a_chunk_element_to_a_scalar() {
    let prefix = "REPEAT 9 {\nX 0\nM 0\n}\n";
    let round = "X 0\nM 0\nCX rec[-1] 1\nCY rec[-2] 2\nCZ rec[-1] 3\n";
    let repeated = format!("{prefix}REPEAT 17 {{\n{round}}}\nM 1 2");
    let explicit = format!("{prefix}{}\nM 1 2", round.repeat(17));
    let text = printed_qsharp(&repeated);
    assert!(text.contains("feedback_0(r_9, records_0[8]);"));
    assert!(text.contains("feedback_0(r_10, r_9);"));
    assert_eq!(
        qir_from_printed_source(&repeated, Profile::AdaptiveRI),
        qir_from_printed_source(&explicit, Profile::AdaptiveRI)
    );
}

#[test]
fn round_local_feedback_deduplicates_a_single_input_inside_an_immutable_round() {
    let stim = "REPEAT 98 {\nX 0\nS 1 2\nM 0\nCX rec[-1] 1\nCY rec[-1] 2\n}\nM 1 2\nR 0 1 2";
    let text = printed_qsharp(stim);
    assert!(text.contains("let feedback_0 = lookback_1 =>"));
    assert!(text.contains("collected += round_0();"));
    assert!(
        !text.contains("let between_"),
        "a result-dependent suffix is not a gate-only boundary"
    );
    let qir = qir_from_printed_source(stim, Profile::Adaptive);
    assert_eq!(qir.matches("br i1").count(), 2);
    let expected = ["One", "Zero"]
        .into_iter()
        .cycle()
        .take(98)
        .chain(["One", "One"])
        .collect::<Vec<_>>()
        .join(", ");
    assert_eq!(simulate_printed_source(stim), format!("[{expected}]"));
}

#[test]
fn feedback_inside_a_select_retry_uses_the_successful_attempts_records() {
    let stim = indoc! {"
        X 0
        SELECT {
            X 0
            REPEAT 17 {
                M 0
                CX rec[-1] 1
            }
            REQUIRE !rec[-1]
        }
        M 1
        R 0 1
    "};
    // The failed attempt measures Zero; the successful one measures One and flips wire 1
    // an odd number of times. No measurement or restart belongs inside the helper.
    assert!(printed_qsharp(stim).contains("feedback_0(r_16);"));
    assert_eq!(
        simulate_printed_source(stim),
        format!("[{}]", ["One"; 18].join(", "))
    );
}

#[test]
fn invalid_first_round_feedback_keeps_the_record_bounds_diagnostic() {
    let mut noise = NoiseConfig::NOISELESS;
    let errors = crate::compile_to_qsharp("REPEAT 63 {\nM 0\nCX rec[-2] 1\n}", &mut noise)
        .expect_err("the first iteration has only one record");
    assert!(
        crate::format_stim_errors(errors)
            .contains("Qdk.Stim.Semantic.MeasurementRecordOutOfBounds")
    );
}

#[test]
fn cross_round_feedback_rebinds_to_the_previous_round_in_adaptive_ri() {
    let round = "M 5\nCX rec[-2] 7\n";
    assert_eq!(
        qir_from_printed_source(
            &format!("M 4\nREPEAT 12 {{\n{round}}}"),
            Profile::AdaptiveRI
        ),
        qir_from_printed_source(&format!("M 4\n{}", round.repeat(12)), Profile::AdaptiveRI)
    );
}

#[test]
fn outlined_correlated_noise_chain_finishes_before_the_measurement() {
    let round = "H 5\nE(0.25) X3\nELSE_CORRELATED_ERROR(0.5) Z3\nM(0.125) 9\n";
    let repeated = format!("REPEAT 9 {{\n{round}}}");
    let explicit = round.repeat(9);
    assert_eq!(noise_config(&repeated), noise_config(&explicit));
    assert_eq!(
        qir_from_printed_source(&repeated, Profile::AdaptiveRIF),
        qir_from_printed_source(&explicit, Profile::AdaptiveRIF)
    );
    let adaptive = qir_from_printed_source(&repeated, Profile::Adaptive);
    // The gate helper is shared, but readout noise must still see nine distinct results.
    assert_eq!(adaptive.matches("call void @noise_intrinsic_0(").count(), 1);
    assert_eq!(
        adaptive
            .matches("call void @__quantum__rt__readout_noise(")
            .count(),
        9
    );
}

#[test]
fn independent_measured_rounds_are_collected_once_in_record_order() {
    check(
        "REPEAT 5 {\nM 7 3\n}",
        &expect![[r#"
            namespace Stim {
                @EntryPoint()
                operation Main() : Result[] {
                    use qs = Qubit[2];
                    let round_0 = () => {
                        let r_0 = M(qs[0]);
                        let r_1 = M(qs[1]);
                        [r_0, r_1]
                    };
                    let records_0 = {
                        mutable collected = [];
                        for _ in 1..5 {
                            set collected += round_0();
                        };
                        collected
                    };
                    records_0
                }
            }"#]],
    );
}

#[test]
fn round_local_feedback_reads_the_current_iterations_measurement() {
    assert_eq!(
        simulate_printed_source("REPEAT 5 {\nX 0\nM 0\nCX rec[-1] 1\nM 1\n}\nR 0 1"),
        "[One, One, Zero, One, One, Zero, Zero, Zero, One, One]"
    );
}

#[test]
fn post_repeat_lookbacks_resolve_across_chunks_and_scalar_gaps() {
    let prefix = "M 4\n";
    let first = "MR 0\nM 1\n";
    let gap = "M 5\n";
    let second = "M 2\n";
    // At this point records 1..11 and 12..21 are chunks; 0 and 11 are scalars.
    let after = "CX rec[-1] 3\nCX rec[-9] 3\nCX rec[-10] 3\nCX rec[-11] 3\nCX rec[-20] 3\nCX rec[-21] 3\nM 3";
    let repeated = format!("{prefix}REPEAT 5 {{\n{first}}}\n{gap}REPEAT 9 {{\n{second}}}\n{after}");
    let explicit = format!(
        "{prefix}{}{gap}{}{after}",
        first.repeat(5),
        second.repeat(9)
    );
    // The collection calls can renumber SSA temporaries, but each read must use exactly the
    // same physical result operand as in the expanded circuit.
    let reads = |stim: &str| {
        qir_from_printed_source(stim, Profile::AdaptiveRI)
            .lines()
            .filter(|line| line.contains(" = call "))
            .filter_map(|line| line.split_once("@__quantum__rt__read_result("))
            .map(|(_, operand)| operand.to_owned())
            .collect::<Vec<_>>()
    };
    let expected = reads(&explicit);
    assert_eq!(expected.len(), 6);
    assert_eq!(reads(&repeated), expected);
}

#[test]
fn base_keeps_distinct_outputs_for_each_independent_round() {
    let round = "X 0\nM 1 2\n";
    assert_eq!(
        qir_from_printed_source(&format!("REPEAT 8 {{\n{round}}}"), Profile::Base),
        qir_from_printed_source(&round.repeat(8), Profile::Base)
    );
}

#[test]
fn select_retry_reads_a_prior_chunk_but_hoists_its_own_repeat() {
    let stim = indoc! {"
        X 0 1
        REPEAT 9 {
            M 0
        }
        SELECT {
            X 1
            REPEAT 9 {
                M 1
            }
            NOTLEAKED rec[-1] rec[-18]
            REQUIRE rec[-1] rec[-10]
        }
        R 0 1
    "};
    // First attempt measures Zero; retry until it matches the One from the earlier chunk.
    let results = simulate_printed_source(stim);
    assert_eq!(results, format!("[{}]", ["One"; 18].join(", ")));
}

#[test]
fn peek_loss_in_an_earlier_round_preserves_notleaked_diagnostic() {
    let mut noise = NoiseConfig::NOISELESS;
    let errors = crate::compile_to_qsharp(
        "REPEAT 10 {\nPEEK_LOSS 1\nM 0\n}\nSELECT {\nM 3\nNOTLEAKED rec[-1] rec[-3]\n}",
        &mut noise,
    )
    .expect_err("the out-of-block record was produced by PEEK_LOSS");
    assert!(crate::format_stim_errors(errors).contains("Qdk.Stim.Compiler.NotLeakedOnPeekLoss"));
}

#[test]
fn chunk_record_count_overflow_is_reported_without_expansion() {
    let mut noise = NoiseConfig::NOISELESS;
    let errors = crate::compile_to_qsharp("REPEAT 4294967295 {\nM 0 1\n}", &mut noise)
        .expect_err("the chunk cannot be represented");
    assert!(crate::format_stim_errors(errors).contains("Qdk.Stim.Compiler.TooManyRecords"));
}

#[test]
fn scalar_after_a_maximum_sized_chunk_reports_record_count_overflow() {
    let mut noise = NoiseConfig::NOISELESS;
    let errors = crate::compile_to_qsharp("REPEAT 4294967295 {\nM 0\n}\nM 1", &mut noise)
        .expect_err("the scalar record cannot be represented");
    assert!(crate::format_stim_errors(errors).contains("Qdk.Stim.Compiler.TooManyRecords"));
}

#[test]
fn zero_trip_semantic_repeat_skips_measurements_and_noise_registration() {
    use crate::semantic::{Block, Circuit, Item};

    // Textual REPEAT 0 is invalid; the public semantic-to-AST entry point also accepts
    // circuits constructed by callers.
    let (parsed, errors) = crate::parser::parse("X_ERROR(0.25) 7\nM 7");
    assert!(errors.is_empty());
    let (body, errors) = crate::semantic::lower(parsed);
    assert!(errors.is_empty());
    let circuit = Circuit {
        span: body.span,
        items: vec![Item::Block(Block::RepeatBlock {
            span: body.span,
            count: 0,
            body: body.items,
        })],
    };
    let mut noise = NoiseConfig::NOISELESS;
    let ast = crate::compiler::compile(&circuit, &mut noise).expect("zero-trip semantic repeat");
    assert!(noise.is_noiseless());
    assert_eq!(
        qsc::codegen::qsharp::write_package_string(&ast),
        printed_qsharp("")
    );
}

#[test]
fn repeat_single_iteration() {
    let source = indoc! {"
        REPEAT 1 {
          H 0
        }
    "};
    check(
        source,
        &expect![[r#"
            namespace Stim {
                @EntryPoint()
                operation Main() : Result[] {
                    use qs = Qubit[1];
                    H(qs[0]);
                    []
                }
            }"#]],
    );
}

#[test]
fn repeat_three_iterations() {
    let source = indoc! {"
        REPEAT 3 {
          H 0
        }
    "};
    check(
        source,
        &expect![[r#"
            namespace Stim {
                @EntryPoint()
                operation Main() : Result[] {
                    use qs = Qubit[1];
                    for _ in 1..3 {
                        H(qs[0]);
                    };
                    []
                }
            }"#]],
    );
}

#[test]
fn repeat_empty_body_yields_no_operations() {
    let source = indoc! {"
        REPEAT 4 {
        }
    "};
    check(
        source,
        &expect![[r#"
            namespace Stim {
                @EntryPoint()
                operation Main() : Result[] {
                    []
                }
            }"#]],
    );
}

#[test]
fn repeat_multiple_gates() {
    let source = indoc! {"
        REPEAT 2 {
          H 0
          S 0
          X 0
        }
    "};
    check(
        source,
        &expect![[r#"
            namespace Stim {
                @EntryPoint()
                operation Main() : Result[] {
                    use qs = Qubit[1];
                    for _ in 1..2 {
                        H(qs[0]);
                        S(qs[0]);
                        X(qs[0]);
                    };
                    []
                }
            }"#]],
    );
}

#[test]
fn repeat_with_measurement() {
    let source = indoc! {"
        REPEAT 3 {
          M 0
        }
    "};
    check(
        source,
        &expect![[r#"
            namespace Stim {
                @EntryPoint()
                operation Main() : Result[] {
                    use qs = Qubit[1];
                    let r_0 = M(qs[0]);
                    let r_1 = M(qs[0]);
                    let r_2 = M(qs[0]);
                    [r_0, r_1, r_2]
                }
            }"#]],
    );
}

#[test]
fn repeat_with_classically_controlled_gate() {
    let source = indoc! {"
        REPEAT 3 {
          M 0
          CX rec[-1] 1
        }
    "};
    check(
        source,
        &expect![[r#"
            namespace Stim {
                @EntryPoint()
                operation Main() : Result[] {
                    use qs = Qubit[2];
                    let r_0 = M(qs[0]);
                    if r_0 == One {
                        X(qs[1]);
                    };
                    let r_1 = M(qs[0]);
                    if r_1 == One {
                        X(qs[1]);
                    };
                    let r_2 = M(qs[0]);
                    if r_2 == One {
                        X(qs[1]);
                    };
                    [r_0, r_1, r_2]
                }
            }"#]],
    );
}

#[test]
fn repeat_with_classically_controlled_gate_after_loop() {
    // this shouldn't yield an error because each measurement iteration is recorded as a separate result,
    // so rec[-2] is valid after the loop
    let source = indoc! {"
        REPEAT 2 {
          H 0
          M 0
        }
        CX rec[-2] 0
    "};
    check(
        source,
        &expect![[r#"
            namespace Stim {
                @EntryPoint()
                operation Main() : Result[] {
                    use qs = Qubit[1];
                    H(qs[0]);
                    let r_0 = M(qs[0]);
                    H(qs[0]);
                    let r_1 = M(qs[0]);
                    if r_0 == One {
                        X(qs[0]);
                    };
                    [r_0, r_1]
                }
            }"#]],
    );
}

#[test]
fn nested_repeat() {
    let source = indoc! {"
        REPEAT 2 {
          REPEAT 3 {
            X 0
          }
        }
    "};
    check(
        source,
        &expect![[r#"
            namespace Stim {
                @EntryPoint()
                operation Main() : Result[] {
                    use qs = Qubit[1];
                    for _ in 1..2 {
                        for _ in 1..3 {
                            X(qs[0]);
                        };
                    };
                    []
                }
            }"#]],
    );
}

#[test]
fn nested_repeat_with_measurement() {
    let source = indoc! {"
        REPEAT 2 {
          REPEAT 2 {
            M 0
          }
        }
    "};
    check(
        source,
        &expect![[r#"
            namespace Stim {
                @EntryPoint()
                operation Main() : Result[] {
                    use qs = Qubit[1];
                    let r_0 = M(qs[0]);
                    let r_1 = M(qs[0]);
                    let r_2 = M(qs[0]);
                    let r_3 = M(qs[0]);
                    [r_0, r_1, r_2, r_3]
                }
            }"#]],
    );
}

#[test]
fn select_inside_repeat() {
    let source = indoc! {"
        REPEAT 2 {
          SELECT {
            M 0
            REQUIRE rec[-1]
          }
        }
    "};
    check(
        source,
        &expect![[r#"
            namespace Stim {
                @EntryPoint()
                operation Main() : Result[] {
                    use qs = Qubit[1];
                    mutable r_0 = Zero;
                    mutable r_1 = Zero;
                    while true {
                        set r_0 = M(qs[0]);
                        let loss_0 = IsLossResult(r_0);
                        let parity_0 = r_0 == One;
                        let restart_0 = loss_0 or parity_0;
                        if restart_0 {
                            continue;
                        };
                        break;
                    }
                    while true {
                        set r_1 = M(qs[0]);
                        let loss_1 = IsLossResult(r_1);
                        let parity_1 = r_1 == One;
                        let restart_1 = loss_1 or parity_1;
                        if restart_1 {
                            continue;
                        };
                        break;
                    }
                    [r_0, r_1]
                }
            }"#]],
    );
}

#[test]
fn repeat_inside_select() {
    let source = indoc! {"
        SELECT {
          REPEAT 3 {
            M 0
          }
          REQUIRE rec[-1]
        }
    "};
    check(
        source,
        &expect![[r#"
            namespace Stim {
                @EntryPoint()
                operation Main() : Result[] {
                    use qs = Qubit[1];
                    mutable r_0 = Zero;
                    mutable r_1 = Zero;
                    mutable r_2 = Zero;
                    while true {
                        set r_0 = M(qs[0]);
                        set r_1 = M(qs[0]);
                        set r_2 = M(qs[0]);
                        let loss_0 = IsLossResult(r_2);
                        let parity_0 = r_2 == One;
                        let restart_0 = loss_0 or parity_0;
                        if restart_0 {
                            continue;
                        };
                        break;
                    }
                    [r_0, r_1, r_2]
                }
            }"#]],
    );
}
