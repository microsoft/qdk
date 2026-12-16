# Copyright (c) Microsoft Corporation.
# Licensed under the MIT License.

from collections import Counter
from pathlib import Path
from typing import Dict, Sequence, cast
import math
import os
import random

import pytest
import sys

from qdk._native import Result

# Skip all tests in this module if QDK_GPU_TESTS is not set
if not os.environ.get("QDK_GPU_TESTS"):
    pytest.skip("Skipping GPU tests (QDK_GPU_TESTS not set)", allow_module_level=True)

SKIP_REASON = "GPU is not available"

gpu_info = "Unknown"

try:
    from qdk._native import try_create_gpu_adapter

    gpu_info = try_create_gpu_adapter()
    # Printing to stderr so that it is visible if CI run fails
    print(f"*** USING GPU: {gpu_info}", file=sys.stderr)

    GPU_AVAILABLE = True
except OSError as e:
    GPU_AVAILABLE = False
    SKIP_REASON = str(e)


from qdk import qsharp
from qdk import TargetProfile
from qdk import openqasm

from qdk.simulation import NoiseConfig
from qdk.simulation._simulation import run_qir_gpu

current_file_path = Path(__file__)
# Get the directory of the current file
current_dir = current_file_path.parent


def read_file(file_name: str) -> str:
    return Path(file_name).read_text(encoding="utf-8")


def read_file_relative(file_name: str) -> str:
    return Path(current_dir / file_name).read_text(encoding="utf-8")


def result_array_to_string(results: Sequence[Result]) -> str:
    chars = []
    for value in results:
        if value == Result.Zero:
            chars.append("0")
        elif value == Result.One:
            chars.append("1")
        else:
            chars.append("-")
    return "".join(chars)


def format_expectation(actual: Dict[str, float], expect: Dict[str, float]):
    return f"Expected distribution:\n  {expect}\n\nActual distribution:\n  {actual}"


def assert_err(msg: str, actual: Dict[str, float], expect: Dict[str, float]):
    return msg + "\n\n" + format_expectation(actual, expect)


def assert_distributions_eq(
    actual: Dict[str, float], expect: Dict[str, float], tolerance: float
):
    # Prune values that are smaller than the tolerance.
    actual = {key: val for key, val in actual.items() if val > tolerance}
    expect = {key: val for key, val in expect.items() if val > tolerance}

    for key in actual:
        assert key in expect, assert_err(
            f"Unexpected measurement string: '{key}'.", actual, expect
        )

    for key in expect:
        assert key in actual, assert_err(
            f"Missing measurement string: '{key}'", actual, expect
        )

    tolerance_percent = int(tolerance * 100)
    for key in actual:
        assert abs(actual[key] - expect[key]) < tolerance, assert_err(
            f"Probability for {key} outside {tolerance_percent}% tolerance.",
            actual,
            expect,
        )


def expect_distribution(
    results,
    expected: Dict[str, float],
    *,
    tolerance: float = 0.01,
):
    histogram = Counter(results)
    total = sum(histogram.values())
    actual = {key: val / total for key, val in histogram.items()}
    assert_distributions_eq(actual, expected, tolerance)


@pytest.mark.skipif(not GPU_AVAILABLE, reason=SKIP_REASON)
def test_gpu_seeding_no_noise():
    qsharp.init(target_profile=TargetProfile.Base)
    qsharp.eval("""
        operation BellTest() : Result[] {
            use qs = Qubit[2];
            H(qs[0]);
            CNOT(qs[0], qs[1]);
            MResetEachZ(qs)
        }
        """)

    qir = str(qsharp.compile("BellTest()"))

    results = [run_qir_gpu(qir, 1, None, seed)[0] for seed in range(12)]
    print(results)

    # Results will be an array of 12 lists [Result, Result]
    # Each result should be [Zero, Zero] or [One, One]
    # As evident from a manual experiment running with the seeds of 0..11
    # gives 6 results of each. Experiment should be repeatable for fixed seeds.

    # Verify we have 6 of each result
    count_00 = sum(1 for r in results if r == [Result.Zero, Result.Zero])
    count_11 = sum(1 for r in results if r == [Result.One, Result.One])
    assert count_00 == 6
    assert count_11 == 6


@pytest.mark.skipif(not GPU_AVAILABLE, reason=SKIP_REASON)
def test_gpu_no_noise():
    """Simple test that GPU simulator works without noise."""
    qsharp.init(target_profile=TargetProfile.Base)
    qsharp.eval(read_file_relative("CliffordIsing.qs"))

    input = qsharp.compile(
        "IsingModel2DEvolution(5, 5, PI() / 2.0, PI() / 2.0, 10.0, 10)"
    )

    output = run_qir_gpu(str(input))
    print(output)
    # Expecting deterministic output, no randomization seed needed.
    assert output == [[Result.Zero] * 25], "Expected result of 0s with pi/2 angles."


@pytest.mark.skipif(not GPU_AVAILABLE, reason=SKIP_REASON)
def test_gpu_bitflip_noise():
    """Bitflip noise for GPU simulator."""
    qsharp.init(target_profile=TargetProfile.Base)

    input = qsharp.compile(
        "{ use qs = Qubit[25]; X(qs[0]); CZ(qs[23], qs[24]); MResetEachZ(qs) }"
    )

    p_noise = 0.2
    noise = NoiseConfig()
    noise.x.set_bitflip(p_noise)
    noise.cz.set_pauli_noise("XX", p_noise)

    output = run_qir_gpu(str(input), shots=100, noise=noise, seed=17)
    result = [result_array_to_string(cast(Sequence[Result], x)) for x in output]
    expect_distribution(
        result,
        {
            "1000000000000000000000000": (1 - p_noise) ** 2,  # No noise
            "0000000000000000000000000": p_noise * (1 - p_noise),  # X bitflip
            "1000000000000000000000011": (1 - p_noise) * p_noise,  # CZ bitflip
            "0000000000000000000000011": p_noise**2,  # X & CZ bitflip
        },
        tolerance=0.05,
    )


@pytest.mark.skipif(not GPU_AVAILABLE, reason=SKIP_REASON)
def test_gpu_mixed_noise():
    qsharp.init(target_profile=TargetProfile.Base)

    input = qsharp.compile(
        "{ use qs = Qubit[25]; X(qs[0]); CZ(qs[23], qs[24]); MResetEachZ(qs) }"
    )

    p_noise = 0.2
    noise = NoiseConfig()
    noise.x.set_bitflip(p_noise)
    noise.cz.XI = p_noise
    noise.cz.IL = p_noise

    output = run_qir_gpu(str(input), shots=100, noise=noise, seed=53)
    result = [result_array_to_string(cast(Sequence[Result], x)) for x in output]
    expect_distribution(
        result,
        # Reasonable results obtained from manual run
        {
            "1000000000000000000000000": (1 - p_noise) * (1 - 2 * p_noise),  # No noise
            "0000000000000000000000000": p_noise * (1 - 2 * p_noise),  # X bitflip
            "1000000000000000000000010": (1 - p_noise) * p_noise,  # CZ bitflip
            "100000000000000000000000-": (1 - p_noise) * p_noise,  # CZ loss
            "0000000000000000000000010": p_noise**2,  # X bitflip + CZ bitflip
            "000000000000000000000000-": p_noise**2,  # X bitflip + CZ loss
        },
        tolerance=0.05,
    )


@pytest.mark.skipif(not GPU_AVAILABLE, reason=SKIP_REASON)
def test_gpu_isolated_loss():
    qsharp.init(target_profile=TargetProfile.Base)
    program = """
import Std.Math.PI;
operation Main() : Result[] {
    use qs = Qubit[3];
    X(qs[0]);
    X(qs[1]);
    CNOT(qs[0], qs[1]);
    // When loss is configured for X gate, qubit 2 should be unaffected.
    Rx(PI() / 2.0, qs[2]);
    Rx(PI() / 2.0, qs[2]);
    MeasureEachZ(qs)
}
    """
    qsharp.eval(program)

    input = qsharp.compile("Main()")

    noise = NoiseConfig()
    noise.x.loss = 0.1

    output = run_qir_gpu(str(input), shots=1000, noise=noise)
    result = [result_array_to_string(cast(Sequence[Result], x)) for x in output]
    histogram = Counter(result)
    total = sum(histogram.values())
    allowed_percent = {
        "101": 0.81,
        "1-1": 0.09,
        "-11": 0.09,
        "--1": 0.01,
    }
    tolerance = 0.2 * total
    for bitstring, actual_count in histogram.items():
        assert (
            bitstring in allowed_percent
        ), f"Unexpected measurement string: '{bitstring}'."
        expected_count = allowed_percent[bitstring] * total
        assert abs(actual_count - expected_count) <= tolerance, (
            f"Count for {bitstring} outside 20% tolerance. "
            f"Actual={actual_count}, Expected≈{expected_count:.0f}, Shots={total}."
        )
    # We don't check for missing strings, as low-probability strings may not appear in finite shots.


@pytest.mark.skipif(not GPU_AVAILABLE, reason=SKIP_REASON)
def test_gpu_isolated_loss_and_noise():
    qsharp.init(target_profile=TargetProfile.Base)
    program = """
import Std.Math.PI;
operation Main() : Result[] {
    use qs = Qubit[5];
    for _ in 1..100 {
        X(qs[0]);
        X(qs[1]);
        CNOT(qs[0], qs[1]);
    }
    Rx(PI() / 2.0, qs[4]);
    Rx(PI() / 2.0, qs[4]);
    MeasureEachZ(qs)
}
    """
    qsharp.eval(program)

    input = qsharp.compile("Main()")

    noise = NoiseConfig()
    noise.x.set_bitflip(0.001)
    noise.x.loss = 0.001

    output = run_qir_gpu(str(input), shots=1000, noise=noise)
    result = [result_array_to_string(cast(Sequence[Result], x)) for x in output]
    histogram = Counter(result)
    total = sum(histogram.values())
    assert total > 0, "No measurement results recorded."
    for bitstring in histogram:
        assert bitstring.endswith("001"), f"Unexpected suffix in '{bitstring}'."
    probability_00001 = histogram.get("00001", 0) / total
    assert 0.5 < probability_00001 < 0.8, (
        f"Probability of 00001 outside expected range. "
        f"Actual={probability_00001:.2%}, Shots={total}."
    )


def build_x_chain_qir(n_instances: int, n_x: int) -> str:
    # Construct multiple instances of x gate chains
    prefix = f"""
        OPENQASM 3.0;
        include "stdgates.inc";
        bit[{n_instances}] c;
        qubit[{n_instances}] q;
    """

    infix = """
        x q;
    """

    suffix = """
        c = measure q;
    """

    src_parallel = prefix + infix * n_x + suffix

    # Compile resulting program
    qir_parallel = openqasm.compile(src_parallel, target_profile=TargetProfile.Base)
    return str(qir_parallel)


@pytest.mark.skipif(not GPU_AVAILABLE, reason=SKIP_REASON)
@pytest.mark.parametrize(
    "p_noise, n_x, n_instances, n_shots, max_percent",
    [
        (0.0005, 500, 10, 8192, 1.0),
        (0.005, 500, 10, 4096, 2.0),
        (0.0005, 20, 20, 100, 4.0),  # 100 shots is low, so higher error tolerated
    ],
)
def test_gpu_x_chain(
    p_noise: float, n_x: int, n_instances: int, n_shots: int, max_percent: float
):
    """
    Simulate multi-instance X-chain with bitflip noise many times
    Compare result frequencies with analytically computed probabilities
    """
    # Use the GPU simulator with noise
    noise = NoiseConfig()
    noise.x.set_bitflip(p_noise)

    qir = build_x_chain_qir(n_instances, n_x)
    output = run_qir_gpu(qir, shots=n_shots, noise=noise, seed=18)
    histogram = [0 for _ in range(n_instances + 1)]
    for shot in output:
        shot_results = cast(Sequence[Result], shot)
        count_1 = shot_results.count(Result.One)
        histogram[count_1] += 1

    # Probability of obtaining 0 and 1 at the end of the X chain.
    p_0 = ((2.0 * p_noise - 1.0) ** n_x + 1.0) / 2.0
    p_1 = 1.0 - p_0

    # Number of results with k ones that should be there.
    p_N = [
        p_0 ** ((n_instances - k)) * (p_1**k) * math.comb(n_instances, k) * n_shots
        for k in range(n_instances + 1)
    ]

    # Error % for deviation from analytical value
    error_percent = [abs(a - b) * 100.0 / n_shots for (a, b) in zip(histogram, p_N)]
    print(", ".join(f"{a} (Δ≈{b:.1f}%)" for (a, b) in zip(histogram, error_percent)))

    # We tolerate configured percentage error.
    assert all(
        err < max_percent for err in error_percent
    ), f"Error percent too high: {error_percent}"


def build_cy_noise_qir(n_cy: int) -> str:
    src = """
        OPENQASM 3.0;
        include "stdgates.inc";
        bit[2] c;
        qubit[2] q;
        x q[0];
        h q[1];
        """
    src += "cy q[0], q[1];\n" * n_cy
    src += """
        h q[1];
        c = measure q;
        """

    # OpenQasm output semantics preserves order of bits in the output register.
    qir_program = openqasm.compile(
        src,
        output_semantics=openqasm.OutputSemantics.OpenQasm,
        target_profile=TargetProfile.Base,
    )
    return str(qir_program)


@pytest.mark.skipif(not GPU_AVAILABLE, reason=SKIP_REASON)
def test_gpu_cy_noise_distribution():
    """
    Apply CY with per-gate Z noise and validate the expected odd-parity flip rate.
    """
    n_cy = 10
    p_z = 0.01
    n_shots = 1000
    expected_p1 = (1.0 - (1.0 - 2.0 * p_z) ** n_cy) / 2.0

    noise = NoiseConfig()
    noise.cy.set_pauli_noise("IZ", p_z)

    qir = build_cy_noise_qir(n_cy)
    output = run_qir_gpu(qir, shots=n_shots, noise=noise, seed=77)

    count_target_one = 0
    for shot in output:
        shot_results = cast(Sequence[Result], shot)
        if shot_results[1] == Result.One:
            count_target_one += 1

    actual_p1 = count_target_one / n_shots
    tolerance = 0.05
    print(
        f"CY noise rate outside tolerance. Expected≈{expected_p1:.3f}, actual={actual_p1:.3f}, tol={tolerance:.3f}"
    )
    assert abs(actual_p1 - expected_p1) <= tolerance, "CY noise rate outside tolerance."


def generate_op_sequence(
    n_qubits: int, n_ops: int, n_rand: int
) -> list[tuple[int, int]]:
    """Return operation tuples and randomly swap neighboring pairs n_rand times."""
    if n_qubits < 0 or n_ops < 0 or n_rand < 0:
        raise ValueError("Tuple bounds must be non-negative")

    ops = [(q, op) for op in range(n_ops) for q in range(n_qubits)]

    if len(ops) < 2 or n_rand == 0:
        return ops

    max_index = len(ops) - 1
    for _ in range(n_rand):
        idx = random.randrange(max_index)
        left, right = ops[idx], ops[idx + 1]
        if left[0] != right[0]:
            ops[idx], ops[idx + 1] = right, left

    return ops


@pytest.mark.skipif(not GPU_AVAILABLE, reason=SKIP_REASON)
@pytest.mark.parametrize("noisy_gate, noise_number", [(0, 2), (1, 1), (2, 2), (3, 2)])
def test_gpu_permuted_rotations(noisy_gate: int, noise_number: int):
    qsharp.init(target_profile=TargetProfile.Base)

    n_shots = 2000
    n_qubits = 15
    seed = 2026
    p_loss = 0.1
    tolerance_percent = 2.0
    assert n_qubits >= 2, "Need at least two qubits"

    random.seed(seed)
    i1, i2 = random.sample(range(n_qubits), 2)
    prefix = f"""
operation tiny_coeffs() : Result[] {{
    use q = Qubit[{n_qubits}];
    let i1 = {i1};
    let i2 = {i2};
"""

    # The following sequence of rotations is equivalent to identity:
    # 0. H <- could be any rotation
    # 1. Rx(1.123456789)
    # 2. Ry(1.212121212)
    # 3. Rz(1.14856940153986)
    # 4. Ry(-1.41836046203971)
    # 5. Rz(-0.325946593598928)
    # 6. H <- adjoint to step 0
    # We will perform these rotations on every qubit, but randomly intermix sequences for different qubits.
    # This should still result in identity on all qubits as gates on different qubits commute.
    # noise_number = how many times noisy gate appears in sequence.

    n_ops = 7
    ops = generate_op_sequence(n_qubits, n_ops, n_qubits * n_ops * 100)
    infix = ""
    for qubit, op in ops:
        match op:
            case 0 | 6:
                infix += f"    H(q[{qubit}]);\n"
            case 1:
                infix += f"    Rx(1.123456789, q[{qubit}]);\n"
            case 2:
                infix += f"    Ry(1.212121212, q[{qubit}]);\n"
            case 3:
                infix += f"    Rz(1.14856940153986, q[{qubit}]);\n"
            case 4:
                infix += f"    Ry(-1.41836046203971, q[{qubit}]);\n"
            case 5:
                infix += f"    Rz(-0.325946593598928, q[{qubit}]);\n"

    suffix = """
    let m1 = M(q[i1]);
    let m2 = M(q[i2]);
    ResetAll(q);
    return [m1, m2];
}
"""

    program = prefix + infix + suffix
    qsharp.eval(program)
    input = qsharp.compile("tiny_coeffs()")

    noise = NoiseConfig()
    p_combined_loss = 1.0 - ((1.0 - p_loss) ** noise_number)
    match noisy_gate:
        case 0:
            noise.h.loss = p_loss
        case 1:
            noise.rx.loss = p_loss
        case 2:
            noise.ry.loss = p_loss
        case 3:
            noise.rz.loss = p_loss
        case _:
            raise ValueError("Invalid noisy_gate value")

    output = run_qir_gpu(str(input), shots=n_shots, noise=noise, seed=seed)
    result_strings = [
        result_array_to_string(cast(Sequence[Result], shot)) for shot in output
    ]
    assert (
        len(result_strings) == n_shots
    ), f"Shot count mismatch. Actual={len(result_strings)}, Expected={n_shots}"

    p_minus = p_combined_loss
    p_0 = 1.0 - p_minus
    allowed = [
        ("00", n_shots * p_0 * p_0),
        ("0-", n_shots * p_0 * p_minus),
        ("-0", n_shots * p_minus * p_0),
        ("--", n_shots * p_minus * p_minus),
    ]

    counts = {pattern: 0 for pattern, _ in allowed}
    for entry in result_strings:
        assert (
            entry in counts
        ), f"Unexpected measurement string: '{entry}'. Program={program}."
        counts[entry] += 1

    tolerance = tolerance_percent / 100.0 * n_shots
    print(
        f"Permuted rotations test: n_qubits={n_qubits}, n_shots={n_shots}, seed={seed}, noise#{noise_number}, Δ<={tolerance:.0f} i1={i1}, i2={i2}"
    )
    summary_msg = ", ".join(
        f"'{pattern}': {counts[pattern]} (Δ={abs(counts[pattern] - expected_count):.0f})"
        for pattern, expected_count in allowed
    )
    print(summary_msg)
    for pattern, expected_count in allowed:
        actual_count = counts[pattern]
        assert (
            abs(actual_count - expected_count) <= tolerance
        ), f"Count for {pattern} off by more than {tolerance_percent:.1f}% of shots. Actual={actual_count}, Expected={expected_count:.0f}, noise#{noise_number}, Program={program}."


@pytest.mark.skipif(not GPU_AVAILABLE, reason=SKIP_REASON)
def test_gpu_mz_idempotent_noiseless():
    """MZ (measure without reset) should be idempotent: two consecutive
    measurements on the same qubit must always agree."""
    qsharp.init(target_profile=TargetProfile.Base)
    qsharp.eval("""
        operation MzIdempotent() : Result[] {
            use q = Qubit();
            H(q);
            let r0 = M(q);
            let r1 = M(q);
            [r0, r1]
        }
        """)

    qir = str(qsharp.compile("MzIdempotent()"))
    shots = 1000
    output = run_qir_gpu(qir, shots=shots, seed=45)

    # Both measurements in each shot must match
    mismatches = [r for r in output if r[0] != r[1]]
    assert (
        len(mismatches) == 0
    ), f"MZ should be idempotent: both measurements must match. Found {len(mismatches)} mismatches out of {shots} shots."

    # Verify roughly 50/50 distribution from the Hadamard
    count_00 = sum(1 for r in output if r == [Result.Zero, Result.Zero])
    count_11 = sum(1 for r in output if r == [Result.One, Result.One])
    print(f"MZ idempotent: {shots} shots, n00={count_00}, n11={count_11}")
    assert (
        abs(count_00 - shots / 2) < shots * 0.1
    ), f"Expected ~50% |00⟩, got {count_00}/{shots}"
    assert (
        abs(count_11 - shots / 2) < shots * 0.1
    ), f"Expected ~50% |11⟩, got {count_11}/{shots}"


@pytest.mark.skipif(not GPU_AVAILABLE, reason=SKIP_REASON)
def test_gpu_reset_preserves_distribution():
    """Reset should collapse a qubit to |0⟩ while preserving the probability
    distribution on entangled qubits.
    Circuit: Rx(π/6, q0) -> CNOT(q0, q1) -> Reset(q0) -> Measure both
    Rx(π/6) gives cos²(π/12) ≈ 0.933 for |0⟩ and sin²(π/12) ≈ 0.067 for |1⟩.
    After CNOT the state is cos(π/12)|00⟩ + sin(π/12)|11⟩.
    Reset on q0 collapses it, leaving q1 with the same skewed distribution."""
    qsharp.init(target_profile=TargetProfile.Base)
    qsharp.eval("""
        operation ResetPreservesDistribution() : Result[] {
            use qs = Qubit[2];
            Rx(Std.Math.PI() / 6.0, qs[0]);
            CNOT(qs[0], qs[1]);
            Reset(qs[0]);
            MResetEachZ(qs)
        }
        """)

    qir = str(qsharp.compile("ResetPreservesDistribution()"))
    shots = 1000
    output = run_qir_gpu(qir, shots=shots, seed=239)

    # q0 should always be 0 after reset
    q0_nonzero = [r for r in output if r[0] != Result.Zero]
    assert (
        len(q0_nonzero) == 0
    ), f"Reset should always produce |0⟩. Found {len(q0_nonzero)} non-zero results out of {shots} shots."

    # q1 should reflect the skewed distribution: ~93.3% |0⟩, ~6.7% |1⟩
    q1_zero = sum(1 for r in output if r[1] == Result.Zero)
    q1_one = sum(1 for r in output if r[1] == Result.One)
    print(
        f"Reset distribution: {shots} shots, q0 always 0, q1: n0={q1_zero}, n1={q1_one}"
    )
    assert (
        abs(q1_zero / shots - 0.933) < 0.05
    ), f"Expected ~93.3% |0⟩ for q1, got {q1_zero}/{shots}"
    assert (
        abs(q1_one / shots - 0.067) < 0.05
    ), f"Expected ~6.7% |1⟩ for q1, got {q1_one}/{shots}"


@pytest.mark.skipif(not GPU_AVAILABLE, reason=SKIP_REASON)
def test_gpu_zero_shots_returns_empty_results():
    """Requesting zero shots must return no results instead of panicking
    with a division by zero during batch computation."""
    qsharp.init(target_profile=TargetProfile.Base)
    qsharp.eval("operation Main() : Result { use q = Qubit(); H(q); MResetZ(q) }")
    qir = str(qsharp.compile("Main()"))

    assert run_qir_gpu(qir, shots=0) == []


@pytest.mark.skipif(not GPU_AVAILABLE, reason=SKIP_REASON)
@pytest.mark.parametrize("profile", [TargetProfile.Base, TargetProfile.Adaptive_RI])
def test_gpu_mx_my_on_eigenstates(profile: TargetProfile):
    """MX/MY are native until the shader lowers them to basis change + MZ on the GPU.
    On X/Y eigenstates they must be deterministic and leave the qubit in the measured
    eigenstate, so a repeated measurement agrees."""
    qsharp.init(target_profile=profile)
    qsharp.eval("""
        operation MxMyEigenstates() : Result[] {
            use (a, b) = (Qubit(), Qubit());
            X(a);
            H(a); // |−⟩
            H(b);
            S(b); // |+i⟩
            [MX(a), MY(b), MX(a), MY(b)]
        }
        """)

    qir = str(qsharp.compile("MxMyEigenstates()"))
    output = run_qir_gpu(qir, shots=100, seed=10)

    assert all(result_array_to_string(r) == "1010" for r in output), Counter(
        result_array_to_string(r) for r in output
    )


@pytest.mark.skipif(not GPU_AVAILABLE, reason=SKIP_REASON)
def test_gpu_joint_measurements_on_bell_pair():
    """Joint measurements are native until they are lowered by the shader to basis change + MZ on the GPU.
    They only reach the GPU on Adaptive: Base reindexes them into ancilla parity checks first.

    |Φ+⟩ is a joint eigenstate of ZZ, XX and YY with parities 0, 0 and 1. ZY anticommutes with ZZ, so the
    first MZY is random; we correct it with bit-flip on first qubit so the second MZY is always Zero.
    """
    qsharp.init(target_profile=TargetProfile.Adaptive_RI)
    qsharp.eval("""
        operation JointMeasurementsOnBellPair() : Result[] {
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
        }
        """)

    qir = str(qsharp.compile("JointMeasurementsOnBellPair()"))
    output = run_qir_gpu(qir, shots=100, seed=10)

    assert all(result_array_to_string(r) == "0010" for r in output), Counter(
        result_array_to_string(r) for r in output
    )


@pytest.mark.skipif(not GPU_AVAILABLE, reason=SKIP_REASON)
def test_gpu_native_joint_measurements_in_base_qir():
    """Native joint measurements in hand-written Base QIR run on the GPU's base (op list) path."""
    qir = read_file_relative("JointMeasurementsBase.ll")
    output = run_qir_gpu(qir, shots=10)

    assert all(result_array_to_string(r) == "0101" for r in output), Counter(
        result_array_to_string(r) for r in output
    )


@pytest.mark.skipif(not GPU_AVAILABLE, reason=SKIP_REASON)
def test_gpu_joint_measurement_on_dynamic_qubits_reports_error():
    """Dynamically selected operands can name the same qubit; the GPU reports an error."""
    qsharp.init(target_profile=TargetProfile.Adaptive)
    qsharp.eval("""
        operation RepeatedDynamicQubits() : Result {
            use selector = Qubit();
            use qs = Qubit[2];
            let i = MResetZ(selector) == Zero ? 0 | 1;
            let r = Std.Measurement.MXX(qs[0], qs[i]);
            ResetAll(qs);
            r
        }
        """)

    qir = str(qsharp.compile("RepeatedDynamicQubits()"))
    with pytest.raises(
        RuntimeError, match="qubits in joint measurement are not unique"
    ):
        run_qir_gpu(qir, shots=1, seed=10)
