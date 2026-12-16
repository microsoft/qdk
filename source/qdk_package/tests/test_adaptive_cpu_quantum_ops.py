# Copyright (c) Microsoft Corporation.
# Licensed under the MIT License.

"""End-to-end tests for the adaptive CPU bytecode interpreter pipeline.

Tests run Adaptive Profile QIR through the full pipeline:
Python AdaptiveProfilePass → Rust receiver → CPU interpreter → results.

This is a CPU counterpart to ``test_adaptive_gpu_quantum_ops.py``.

For smaller tests covering the full Adaptive Profile instruction set,
see ``test_adaptive_cpu_bytecode.py``.
"""

from collections import Counter
import math
import pytest
from qdk import TargetProfile, qsharp
from qdk.simulation import run_qir
from qdk.simulation._simulation import Result
from typing import Literal

SIM_TYPES = ["cpu", "stabilizer"]


# ---------------------------------------------------------------------------
# Helpers
# ---------------------------------------------------------------------------


def map_result_list_to_str(results):
    s = ""
    if isinstance(results, (list, tuple)):
        for r in results:
            s += map_result_list_to_str(r)
    else:
        match results:
            case Result.Zero:
                s += "0"
            case Result.One:
                s += "1"
            case Result.Loss:
                s += "L"
    return s


def _run(
    qir: str,
    shots: int,
    seed: int = 42,
    sim_type: Literal["stabilizer", "cpu"] = "cpu",
):
    """Run *qir* on the given simulator and return shot results as a list of strings."""
    results = run_qir(qir, shots, seed=seed, type=sim_type)
    return [map_result_list_to_str(r) for r in results]


# ---------------------------------------------------------------------------
# QIR source
# ---------------------------------------------------------------------------

# Example 1: Measure-and-correct (H → MResetZ → read_result → branch → X)
MEASURE_AND_CORRECT_QIR = """\
%Result = type opaque
%Qubit = type opaque

define void @ENTRYPOINT__main() #0 {
entry:
  call void @__quantum__qis__h__body(%Qubit* inttoptr (i64 0 to %Qubit*))
  call void @__quantum__qis__mresetz__body(%Qubit* inttoptr (i64 0 to %Qubit*), %Result* inttoptr (i64 0 to %Result*))
  %r = call i1 @__quantum__qis__read_result__body(%Result* inttoptr (i64 0 to %Result*))
  br i1 %r, label %then, label %end

then:
  call void @__quantum__qis__x__body(%Qubit* inttoptr (i64 0 to %Qubit*))
  br label %end

end:
  call void @__quantum__rt__tuple_record_output(i64 1, i8* null)
  call void @__quantum__rt__result_record_output(%Result* inttoptr (i64 0 to %Result*), i8* null)
  ret void
}

declare void @__quantum__qis__h__body(%Qubit*)
declare void @__quantum__qis__mresetz__body(%Qubit*, %Result*)
declare i1 @__quantum__qis__read_result__body(%Result*)
declare void @__quantum__qis__x__body(%Qubit*)
declare void @__quantum__rt__tuple_record_output(i64, i8*)
declare void @__quantum__rt__result_record_output(%Result*, i8*)

attributes #0 = { "entry_point" "qir_profiles"="adaptive_profile" "required_num_qubits"="1" "required_num_results"="1" }
"""

# Example 3: Conditionally terminating loop
CONDITIONAL_LOOP_QIR = """\
%Result = type opaque
%Qubit = type opaque

define void @ENTRYPOINT__main() #0 {
entry:
  br label %loop

loop:
  call void @__quantum__qis__h__body(%Qubit* inttoptr (i64 0 to %Qubit*))
  call void @__quantum__qis__mresetz__body(%Qubit* inttoptr (i64 0 to %Qubit*), %Result* inttoptr (i64 0 to %Result*))
  %r = call i1 @__quantum__qis__read_result__body(%Result* inttoptr (i64 0 to %Result*))
  br i1 %r, label %done, label %loop

done:
  call void @__quantum__rt__tuple_record_output(i64 1, i8* null)
  call void @__quantum__rt__result_record_output(%Result* inttoptr (i64 0 to %Result*), i8* null)
  ret void
}

declare void @__quantum__qis__h__body(%Qubit*)
declare void @__quantum__qis__mresetz__body(%Qubit*, %Result*)
declare i1 @__quantum__qis__read_result__body(%Result*)
declare void @__quantum__rt__tuple_record_output(i64, i8*)
declare void @__quantum__rt__result_record_output(%Result*, i8*)

attributes #0 = { "entry_point" "qir_profiles"="adaptive_profile" "required_num_qubits"="1" "required_num_results"="1" }
"""

# Example 2: Loop with phi node — GHZ state preparation
LOOP_WITH_PHI_QIR = """\
%Result = type opaque
%Qubit = type opaque

define void @ENTRYPOINT__main() #0 {
entry:
  call void @__quantum__qis__h__body(%Qubit* inttoptr (i64 0 to %Qubit*))
  br label %loop

loop:
  %i = phi i64 [ 1, %entry ], [ %next_i, %loop ]
  %qi = inttoptr i64 %i to %Qubit*
  call void @__quantum__qis__cnot__body(%Qubit* inttoptr (i64 0 to %Qubit*), %Qubit* %qi)
  %next_i = add i64 %i, 1
  %cond = icmp sle i64 %next_i, 4
  br i1 %cond, label %loop, label %measure

measure:
  call void @__quantum__qis__mresetz__body(%Qubit* inttoptr (i64 0 to %Qubit*), %Result* inttoptr (i64 0 to %Result*))
  call void @__quantum__qis__mresetz__body(%Qubit* inttoptr (i64 1 to %Qubit*), %Result* inttoptr (i64 1 to %Result*))
  call void @__quantum__qis__mresetz__body(%Qubit* inttoptr (i64 2 to %Qubit*), %Result* inttoptr (i64 2 to %Result*))
  call void @__quantum__qis__mresetz__body(%Qubit* inttoptr (i64 3 to %Qubit*), %Result* inttoptr (i64 3 to %Result*))
  call void @__quantum__qis__mresetz__body(%Qubit* inttoptr (i64 4 to %Qubit*), %Result* inttoptr (i64 4 to %Result*))
  call void @__quantum__rt__tuple_record_output(i64 5, i8* null)
  call void @__quantum__rt__result_record_output(%Result* inttoptr (i64 0 to %Result*), i8* null)
  call void @__quantum__rt__result_record_output(%Result* inttoptr (i64 1 to %Result*), i8* null)
  call void @__quantum__rt__result_record_output(%Result* inttoptr (i64 2 to %Result*), i8* null)
  call void @__quantum__rt__result_record_output(%Result* inttoptr (i64 3 to %Result*), i8* null)
  call void @__quantum__rt__result_record_output(%Result* inttoptr (i64 4 to %Result*), i8* null)
  ret void
}

declare void @__quantum__qis__h__body(%Qubit*)
declare void @__quantum__qis__cnot__body(%Qubit*, %Qubit*)
declare void @__quantum__qis__mresetz__body(%Qubit*, %Result*)
declare void @__quantum__rt__tuple_record_output(i64, i8*)
declare void @__quantum__rt__result_record_output(%Result*, i8*)

attributes #0 = { "entry_point" "qir_profiles"="adaptive_profile" "required_num_qubits"="5" "required_num_results"="5" }
"""

# Example 4: Classical boolean computation
BOOLEAN_COMPUTATION_QIR = """\
%Result = type opaque
%Qubit = type opaque

define void @ENTRYPOINT__main() #0 {
entry:
  call void @__quantum__qis__h__body(%Qubit* inttoptr (i64 0 to %Qubit*))
  call void @__quantum__qis__h__body(%Qubit* inttoptr (i64 1 to %Qubit*))
  call void @__quantum__qis__mresetz__body(%Qubit* inttoptr (i64 0 to %Qubit*), %Result* inttoptr (i64 0 to %Result*))
  call void @__quantum__qis__mresetz__body(%Qubit* inttoptr (i64 1 to %Qubit*), %Result* inttoptr (i64 1 to %Result*))
  %r0 = call i1 @__quantum__qis__read_result__body(%Result* inttoptr (i64 0 to %Result*))
  %r1 = call i1 @__quantum__qis__read_result__body(%Result* inttoptr (i64 1 to %Result*))
  %both = and i1 %r0, %r1
  br i1 %both, label %then, label %else

then:
  call void @__quantum__qis__x__body(%Qubit* inttoptr (i64 0 to %Qubit*))
  br label %end

else:
  br label %end

end:
  call void @__quantum__qis__mresetz__body(%Qubit* inttoptr (i64 0 to %Qubit*), %Result* inttoptr (i64 2 to %Result*))
  call void @__quantum__rt__tuple_record_output(i64 1, i8* null)
  call void @__quantum__rt__result_record_output(%Result* inttoptr (i64 2 to %Result*), i8* null)
  ret void
}

declare void @__quantum__qis__h__body(%Qubit*)
declare void @__quantum__qis__x__body(%Qubit*)
declare void @__quantum__qis__mresetz__body(%Qubit*, %Result*)
declare i1 @__quantum__qis__read_result__body(%Result*)
declare void @__quantum__rt__tuple_record_output(i64, i8*)
declare void @__quantum__rt__result_record_output(%Result*, i8*)

attributes #0 = { "entry_point" "qir_profiles"="adaptive_profile" "required_num_qubits"="2" "required_num_results"="3" }
"""

# Example 5: Teleport chain
TELEPORT_CHAIN_QIR = """\
%Result = type opaque
%Qubit = type opaque

@0 = internal constant [5 x i8] c"0_t0\\00"
@1 = internal constant [5 x i8] c"0_t1\\00"

define void @TeleportChain() #0 {
entry:
  call void @__quantum__rt__initialize(i8* null)
  br label %body
body:
  call void @__quantum__qis__h__body(%Qubit* inttoptr (i64 0 to %Qubit*))
  call void @__quantum__qis__cnot__body(%Qubit* inttoptr (i64 0 to %Qubit*), %Qubit* inttoptr (i64 1 to %Qubit*))
  call void @__quantum__qis__h__body(%Qubit* inttoptr (i64 2 to %Qubit*))
  call void @__quantum__qis__cnot__body(%Qubit* inttoptr (i64 2 to %Qubit*), %Qubit* inttoptr (i64 4 to %Qubit*))
  call void @__quantum__qis__cnot__body(%Qubit* inttoptr (i64 1 to %Qubit*), %Qubit* inttoptr (i64 2 to %Qubit*))
  call void @__quantum__qis__h__body(%Qubit* inttoptr (i64 1 to %Qubit*))
  call void @__quantum__qis__mz__body(%Qubit* inttoptr (i64 1 to %Qubit*), %Result* inttoptr (i64 0 to %Result*))
  call void @__quantum__qis__reset__body(%Qubit* inttoptr (i64 1 to %Qubit*))
  %0 = call i1 @__quantum__qis__read_result__body(%Result* inttoptr (i64 0 to %Result*))
  br i1 %0, label %then__1, label %continue__1
then__1:
  call void @__quantum__qis__z__body(%Qubit* inttoptr (i64 4 to %Qubit*))
  br label %continue__1
continue__1:
  call void @__quantum__qis__mz__body(%Qubit* inttoptr (i64 2 to %Qubit*), %Result* inttoptr (i64 1 to %Result*))
  call void @__quantum__qis__reset__body(%Qubit* inttoptr (i64 2 to %Qubit*))
  %1 = call i1 @__quantum__qis__read_result__body(%Result* inttoptr (i64 1 to %Result*))
  br i1 %1, label %then__2, label %continue__2
then__2:
  call void @__quantum__qis__x__body(%Qubit* inttoptr (i64 4 to %Qubit*))
  br label %continue__2
continue__2:
  call void @__quantum__qis__mz__body(%Qubit* inttoptr (i64 0 to %Qubit*), %Result* inttoptr (i64 2 to %Result*))
  call void @__quantum__qis__reset__body(%Qubit* inttoptr (i64 0 to %Qubit*))
  call void @__quantum__qis__mz__body(%Qubit* inttoptr (i64 4 to %Qubit*), %Result* inttoptr (i64 3 to %Result*))
  call void @__quantum__qis__reset__body(%Qubit* inttoptr (i64 4 to %Qubit*))
  br label %exit
exit:
  call void @__quantum__rt__tuple_record_output(i64 2, i8* null)
  call void @__quantum__rt__result_record_output(%Result* inttoptr (i64 2 to %Result*), i8* getelementptr inbounds ([5 x i8], [5 x i8]* @0, i32 0, i32 0))
  call void @__quantum__rt__result_record_output(%Result* inttoptr (i64 3 to %Result*), i8* getelementptr inbounds ([5 x i8], [5 x i8]* @1, i32 0, i32 0))
  ret void
}

declare void @__quantum__qis__cnot__body(%Qubit*, %Qubit*)
declare void @__quantum__qis__h__body(%Qubit*)
declare void @__quantum__qis__x__body(%Qubit*)
declare void @__quantum__qis__z__body(%Qubit*)
declare void @__quantum__qis__reset__body(%Qubit*)
declare void @__quantum__qis__mz__body(%Qubit*, %Result*) #1
declare void @__quantum__rt__initialize(i8*)
declare i1 @__quantum__qis__read_result__body(%Result*)
declare void @__quantum__rt__result_record_output(%Result*, i8*)
declare void @__quantum__rt__tuple_record_output(i64, i8*)

attributes #0 = { "entry_point" "qir_profiles"="adaptive_profile" "required_num_qubits"="5" "required_num_results"="4" }
attributes #1 = { "irreversible" }
"""


# ---------------------------------------------------------------------------
# Tests
# ---------------------------------------------------------------------------


@pytest.mark.parametrize("sim_type", SIM_TYPES)
def test_measure_and_correct_histogram(sim_type):
    """Example 1: H → MResetZ → read_result → conditional X.

    Run 10000 shots and verify ~50/50 split of "0" and "1" outcomes.
    """
    results = _run(MEASURE_AND_CORRECT_QIR, shots=10000, seed=42, sim_type=sim_type)
    assert len(results) == 10000

    counts = Counter(results)
    count_0 = counts.get("0", 0)
    count_1 = counts.get("1", 0)

    assert count_0 > 4000, f"Expected ~5000 '0' results, got {count_0}"
    assert count_1 > 4000, f"Expected ~5000 '1' results, got {count_1}"
    assert count_0 + count_1 == 10000, "All shots should produce a result"


@pytest.mark.parametrize("sim_type", SIM_TYPES)
def test_conditional_loop_all_results_are_one(sim_type):
    """Example 3: The loop exits only when measurement yields 1.

    Every shot's recorded result should be "1".
    """
    shots = 5000
    results = _run(CONDITIONAL_LOOP_QIR, shots=shots, seed=99, sim_type=sim_type)
    assert len(results) == shots

    counts = Counter(results)
    assert (
        counts.get("1", 0) == shots
    ), f"Expected all {shots} shots to produce '1', got counts: {counts}"


# ---------------------------------------------------------------------------
# Tests — Example 2: Loop with phi (GHZ state)
# ---------------------------------------------------------------------------


@pytest.mark.parametrize("sim_type", SIM_TYPES)
def test_loop_with_phi_ghz_histogram(sim_type):
    """Example 2: H → loop CNOT(q0, q_i) for i=1..4 → measure all.

    Creates (|00000⟩ + |11111⟩)/√2. All 5 measurements must agree.
    """
    results = _run(LOOP_WITH_PHI_QIR, shots=10000, seed=42, sim_type=sim_type)
    assert len(results) == 10000

    counts = Counter(results)
    assert set(counts.keys()) <= {
        "00000",
        "11111",
    }, f"Unexpected outcomes in GHZ state: {counts}"

    count_00000 = counts.get("00000", 0)
    count_11111 = counts.get("11111", 0)

    assert count_00000 > 4000, f"Expected ~5000 '00000' results, got {count_00000}"
    assert count_11111 > 4000, f"Expected ~5000 '11111' results, got {count_11111}"
    assert count_00000 + count_11111 == 10000, "All shots should produce a result"


# ---------------------------------------------------------------------------
# Tests — Example 4: Boolean computation (AND gate)
# ---------------------------------------------------------------------------


@pytest.mark.parametrize("sim_type", SIM_TYPES)
def test_boolean_computation_histogram(sim_type):
    """Example 4: H(q0), H(q1) → MResetZ both → AND results → conditional X.

    r2=1 only when both r0=1 AND r1=1 (~25% of shots).
    """
    results = _run(BOOLEAN_COMPUTATION_QIR, shots=10000, seed=42, sim_type=sim_type)
    assert len(results) == 10000

    counts = Counter(results)
    count_0 = counts.get("0", 0)
    count_1 = counts.get("1", 0)

    assert 1500 < count_1 < 3500, f"Expected ~2500 '1' results (~25%), got {count_1}"
    assert 6500 < count_0 < 8500, f"Expected ~7500 '0' results (~75%), got {count_0}"
    assert count_0 + count_1 == 10000, "All shots should produce a result"


# ---------------------------------------------------------------------------
# Tests — Example 5: Teleport chain
# ---------------------------------------------------------------------------


@pytest.mark.parametrize("sim_type", SIM_TYPES)
def test_teleport_chain_histogram(sim_type):
    """Example 5: Teleport chain with 2 Bell pairs and measure-and-correct.

    Final measurements of q0 and q4 should be correlated:
    both "0" or both "1", near 50/50.
    """
    results = _run(TELEPORT_CHAIN_QIR, shots=10000, seed=42, sim_type=sim_type)
    assert len(results) == 10000

    counts = Counter(results)
    assert set(counts.keys()) <= {
        "00",
        "11",
    }, f"Unexpected outcomes in teleport chain: {counts}"

    count_00 = counts.get("00", 0)
    count_11 = counts.get("11", 0)

    assert count_00 > 4000, f"Expected ~5000 '00' results, got {count_00}"
    assert count_11 > 4000, f"Expected ~5000 '11' results, got {count_11}"
    assert count_00 + count_11 == 10000, "All shots should produce a result"


DYNAMIC_ROTATION_ANGLE_QIR = r"""
%Result = type opaque
%Qubit = type opaque

@0 = internal constant [4 x i8] c"0_r\00"

define i64 @ENTRYPOINT__main() #0 {
block_0:
  call void @__quantum__rt__initialize(i8* null)
  call void @__quantum__qis__h__body(%Qubit* inttoptr (i64 0 to %Qubit*))
  call void @__quantum__qis__mresetz__body(%Qubit* inttoptr (i64 0 to %Qubit*), %Result* inttoptr (i64 0 to %Result*))
  %var_1 = call i1 @__quantum__rt__read_result(%Result* inttoptr (i64 0 to %Result*))
  %var_2 = icmp eq i1 %var_1, false
  br i1 %var_2, label %block_1, label %block_2
block_1:
  br label %block_3
block_2:
  br label %block_3
block_3:
  %var_3 = phi double [0.5, %block_1], [1.0, %block_2]
  call void @__quantum__qis__rx__body(double %var_3, %Qubit* inttoptr (i64 1 to %Qubit*))
  call void @__quantum__qis__mresetz__body(%Qubit* inttoptr (i64 1 to %Qubit*), %Result* inttoptr (i64 1 to %Result*))
  call void @__quantum__rt__result_record_output(%Result* inttoptr (i64 1 to %Result*), i8* getelementptr inbounds ([4 x i8], [4 x i8]* @0, i64 0, i64 0))
  ret i64 0
}

declare void @__quantum__rt__initialize(i8*)
declare void @__quantum__qis__h__body(%Qubit*)
declare void @__quantum__qis__mresetz__body(%Qubit*, %Result*) #1
declare i1 @__quantum__rt__read_result(%Result*)
declare void @__quantum__qis__rx__body(double, %Qubit*)
declare void @__quantum__rt__result_record_output(%Result*, i8*)

attributes #0 = { "entry_point" "output_labeling_schema" "qir_profiles"="adaptive_profile" "required_num_qubits"="2" "required_num_results"="2" }
attributes #1 = { "irreversible" }

!llvm.module.flags = !{!0, !1, !2, !3, !4, !5}

!0 = !{i32 1, !"qir_major_version", i32 1}
!1 = !{i32 7, !"qir_minor_version", i32 0}
!2 = !{i32 1, !"dynamic_qubit_management", i1 false}
!3 = !{i32 1, !"dynamic_result_management", i1 false}
!4 = !{i32 5, !"int_computations", !{!"i64"}}
!5 = !{i32 5, !"float_computations", !{!"double"}}
"""


@pytest.mark.parametrize("sim_type", SIM_TYPES)
def test_dynamic_rotation_angle(sim_type):
    results = _run(DYNAMIC_ROTATION_ANGLE_QIR, shots=10_000, seed=42, sim_type=sim_type)
    assert len(results) == 10_000

    counts = Counter(results)
    count_0 = counts.get("0", 0)
    count_1 = counts.get("1", 0)

    assert 1300 < count_1 < 1700, f"Expected ~15% '1' results, got {count_1}"
    assert 8300 < count_0 < 8700, f"Expected ~85% '0' results, got {count_0}"
    assert count_0 + count_1 == 10_000, "All shots should produce a result"


ADAPTIVE_T_QIR = r"""
%Result = type opaque
%Qubit = type opaque

define i64 @ENTRYPOINT__main() #0 {
entry:
  call void @__quantum__qis__h__body(%Qubit* inttoptr (i64 0 to %Qubit*))
  call void @__quantum__qis__mresetz__body(%Qubit* inttoptr (i64 0 to %Qubit*), %Result* inttoptr (i64 0 to %Result*))
  %condition = call i1 @__quantum__qis__read_result__body(%Result* inttoptr (i64 0 to %Result*))
  call void @__quantum__qis__h__body(%Qubit* inttoptr (i64 1 to %Qubit*))
  br i1 %condition, label %apply_t, label %measure

apply_t:
  call void @__quantum__qis__t__body(%Qubit* inttoptr (i64 1 to %Qubit*))
  br label %measure

measure:
  call void @__quantum__qis__h__body(%Qubit* inttoptr (i64 1 to %Qubit*))
  call void @__quantum__qis__mresetz__body(%Qubit* inttoptr (i64 1 to %Qubit*), %Result* inttoptr (i64 1 to %Result*))
  call void @__quantum__rt__tuple_record_output(i64 2, i8* null)
  call void @__quantum__rt__result_record_output(%Result* inttoptr (i64 0 to %Result*), i8* null)
  call void @__quantum__rt__result_record_output(%Result* inttoptr (i64 1 to %Result*), i8* null)
  ret i64 0
}

declare void @__quantum__qis__h__body(%Qubit*)
declare void @__quantum__qis__t__body(%Qubit*)
declare void @__quantum__qis__mresetz__body(%Qubit*, %Result*)
declare i1 @__quantum__qis__read_result__body(%Result*)
declare void @__quantum__rt__tuple_record_output(i64, i8*)
declare void @__quantum__rt__result_record_output(%Result*, i8*)

attributes #0 = { "entry_point" "qir_profiles"="adaptive_profile" "required_num_qubits"="2" "required_num_results"="2" }
"""


@pytest.mark.parametrize("sim_type", SIM_TYPES)
def test_t_gate_in_measurement_controlled_branch(sim_type):
    results = _run(ADAPTIVE_T_QIR, shots=10_000, seed=42, sim_type=sim_type)
    counts = Counter(results)

    assert set(counts) <= {"00", "10", "11"}
    assert 4500 < counts["00"] < 5500
    assert 3900 < counts["10"] < 4700
    assert 500 < counts["11"] < 1000


TELEPORTED_T_ECHO_QSHARP = """
operation TeleportAndRestore(input : Qubit, bell : Qubit, output : Qubit) : Unit {
    H(bell);
    CNOT(bell, output);

    CNOT(input, bell);
    H(input);

    let inputResult = MResetZ(input);
    let bellResult = MResetZ(bell);

    if bellResult == One {
        X(output);
    }
    if inputResult == One {
        Z(output);
    }

    SWAP(input, output);
}

operation TeleportedTEcho() : Result[] {
    use qs = Qubit[20];
    let data = [
        qs[0], qs[1], qs[2], qs[3], qs[4], qs[5], qs[6],
        qs[7], qs[8], qs[9], qs[16], qs[17], qs[18], qs[19]
    ];

    for q in data {
        H(q);
    }
    for i in 0 .. Length(data) - 2 {
        CZ(data[i], data[i + 1]);
    }
    CZ(data[Length(data) - 1], data[0]);

    T(qs[2]);
    T(qs[6]);
    T(qs[17]);

    TeleportAndRestore(qs[2], qs[10], qs[11]);
    TeleportAndRestore(qs[6], qs[12], qs[13]);
    TeleportAndRestore(qs[17], qs[14], qs[15]);

    Adjoint T(qs[2]);
    Adjoint T(qs[6]);
    Adjoint T(qs[17]);

    CZ(data[Length(data) - 1], data[0]);
    for i in 0 .. Length(data) - 2 {
        CZ(data[i], data[i + 1]);
    }
    for q in data {
        H(q);
    }

    return MResetEachZ(qs);
}

operation TeleportedTDistribution() : Result[] {
    use qs = Qubit[20];
    let data = [
        qs[0], qs[1], qs[2], qs[3], qs[4], qs[5], qs[6],
        qs[7], qs[8], qs[9], qs[16], qs[17], qs[18], qs[19]
    ];

    for q in data {
        H(q);
    }
    for i in 0 .. Length(data) - 2 {
        CZ(data[i], data[i + 1]);
    }
    CZ(data[Length(data) - 1], data[0]);

    T(qs[2]);
    T(qs[6]);
    T(qs[17]);

    TeleportAndRestore(qs[2], qs[10], qs[11]);
    TeleportAndRestore(qs[6], qs[12], qs[13]);
    TeleportAndRestore(qs[17], qs[14], qs[15]);

    CZ(data[Length(data) - 1], data[0]);
    for i in 0 .. Length(data) - 2 {
        CZ(data[i], data[i + 1]);
    }
    for q in data {
        H(q);
    }

    return MResetEachZ(qs);
}

operation TeleportedTDistribution12() : Result[] {
    use qs = Qubit[12];
    let data = [qs[0], qs[1], qs[2], qs[3], qs[10], qs[11]];

    for q in data {
        H(q);
    }
    for i in 0 .. Length(data) - 2 {
        CZ(data[i], data[i + 1]);
    }
    CZ(data[Length(data) - 1], data[0]);

    T(qs[1]);
    T(qs[3]);
    T(qs[11]);

    TeleportAndRestore(qs[1], qs[4], qs[5]);
    TeleportAndRestore(qs[3], qs[6], qs[7]);
    TeleportAndRestore(qs[11], qs[8], qs[9]);

    CZ(data[Length(data) - 1], data[0]);
    for i in 0 .. Length(data) - 2 {
        CZ(data[i], data[i + 1]);
    }
    for q in data {
        H(q);
    }

    return MResetEachZ(qs);
}
"""


def _assert_teleported_t_distribution(
    results: list[str], num_qubits: int, target_bits: tuple[int, ...]
) -> None:
    expected_one_probability = math.sin(math.pi / 8.0) ** 2
    shots = len(results)

    for result in results:
        assert len(result) == num_qubits
        assert all(bit == "0" for i, bit in enumerate(result) if i not in target_bits)

    for bit in target_bits:
        probability = sum(result[bit] == "1" for result in results) / shots
        assert abs(probability - expected_one_probability) < 0.07


def test_teleported_t_echo_matches_full_state():
    qsharp.init(target_profile=TargetProfile.Adaptive_RIF)
    qsharp.eval(TELEPORTED_T_ECHO_QSHARP)
    qir = str(qsharp.compile("TeleportedTEcho()"))

    expected = "0" * 20
    for sim_type in SIM_TYPES:
        results = _run(qir, shots=8, seed=42, sim_type=sim_type)
        assert results == [expected] * 8


def test_teleported_t_distribution_matches_full_state():
    # Use a 6-qubit data ring (+6 teleportation ancillas = 12 qubits) so the
    # 256-shot CPU full-statevector differential check stays fast across all
    # platforms while exercising the same 3 T gates and 3 teleportations.
    qsharp.init(target_profile=TargetProfile.Adaptive_RIF)
    qsharp.eval(TELEPORTED_T_ECHO_QSHARP)
    qir = str(qsharp.compile("TeleportedTDistribution12()"))

    shots = 256
    target_bits = (1, 3, 11)
    histograms = {}

    for sim_type in SIM_TYPES:
        results = _run(qir, shots=shots, seed=42, sim_type=sim_type)
        histograms[sim_type] = Counter(results)
        _assert_teleported_t_distribution(
            results, num_qubits=12, target_bits=target_bits
        )

    support = set(histograms["cpu"]) | set(histograms["stabilizer"])
    total_variation_distance = (
        sum(
            abs(histograms["cpu"][result] - histograms["stabilizer"][result])
            for result in support
        )
        / shots
        / 2.0
    )
    assert total_variation_distance < 0.15


def test_teleported_t_distribution_20q_stabilizer():
    qsharp.init(target_profile=TargetProfile.Adaptive_RIF)
    qsharp.eval(TELEPORTED_T_ECHO_QSHARP)
    qir = str(qsharp.compile("TeleportedTDistribution()"))

    shots = 256
    target_bits = (2, 6, 17)
    results = _run(qir, shots=shots, seed=42, sim_type="stabilizer")
    _assert_teleported_t_distribution(results, num_qubits=20, target_bits=target_bits)


# Z maps |+> to |->, so after correcting on the first MX result
# the second MX is always Zero.
MX_CORRECTION_QSHARP = """{
    use q = Qubit();
    if MX(q) == One { Z(q); }
    let r = MX(q);
    Reset(q);
    r
}"""


@pytest.mark.parametrize("sim_type", SIM_TYPES)
def test_branch_on_mx_result(sim_type):
    qsharp.init(target_profile=TargetProfile.Adaptive_RIF)
    qir = str(qsharp.compile(MX_CORRECTION_QSHARP))
    assert set(_run(qir, shots=100, sim_type=sim_type)) == {"0"}


# X maps |-i> to |i> (up to phase), so after correcting on the first MY result
# the second MY is always Zero.
MY_CORRECTION_QSHARP = """{
    use q = Qubit();
    if MY(q) == One { X(q); }
    let r = MY(q);
    Reset(q);
    r
}"""


@pytest.mark.parametrize("sim_type", SIM_TYPES)
def test_branch_on_my_result(sim_type):
    qsharp.init(target_profile=TargetProfile.Adaptive_RIF)
    qir = str(qsharp.compile(MY_CORRECTION_QSHARP))
    assert set(_run(qir, shots=100, sim_type=sim_type)) == {"0"}


# |Φ+> is a joint eigenstate of ZZ, XX and YY with parities 0, 0 and 1. ZY anticommutes
# with ZZ, so the first MZY is random; X on the first qubit flips its ZY parity, so after
# correcting on it the second MZY is always Zero.
JOINT_MEASUREMENTS_QSHARP = """{
    import Std.Measurement.*;
    use (a, b) = (Qubit(), Qubit());
    H(a);
    CNOT(a, b);
    let zz = MZZ(a, b);
    let xx = MXX(a, b);
    let yy = MYY(a, b);
    if MZY(a, b) == One { X(a); }
    let zy = MZY(a, b);
    ResetAll([a, b]);
    [zz, xx, yy, zy]
}"""


@pytest.mark.parametrize("sim_type", SIM_TYPES)
def test_joint_measurements_on_bell_pair(sim_type):
    qsharp.init(target_profile=TargetProfile.Adaptive_RIF)
    qir = str(qsharp.compile(JOINT_MEASUREMENTS_QSHARP))
    assert set(_run(qir, shots=100, sim_type=sim_type)) == {"0010"}
