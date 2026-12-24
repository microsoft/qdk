# Copyright (c) Microsoft Corporation.
# Licensed under the MIT License.

from math import pi
from textwrap import dedent
import pytest
from qdk import (
    init,
    TargetProfile,
    BitFlipNoise,
    Result,
)
from qdk.qsharp import (
    CircuitGenerationMethod,
    QSharpError,
    eval as qsharp_eval,
    run as qsharp_run,
    compile as qsharp_compile,
    circuit as qsharp_circuit,
    estimate as qsharp_estimate,
)
from qdk.estimator import EstimatorParams, QubitParams, QECScheme, LogicalCounts
from qdk.openqasm import (
    import_openqasm,
    run,
    compile,
    circuit,
    estimate,
    ProgramType,
    QasmError,
)
import qdk.code as code

_BROADCAST_SOURCE = """
    OPENQASM 3.0;
    include "stdgates.inc";
    qubit[3] q;
    x q;
    output bit[3] results;
    results = measure q;
"""

# Run


@pytest.mark.parametrize("gate", ["crx", "cry", "crz", "ctrl @ rx", "ctrl @ ry", "ctrl @ rz"])
@pytest.mark.parametrize(
    "first,second,expected",
    [
        ("-0.5", "0.5", Result.Zero),
        ("2 * pi", "0.0", Result.One),
        ("4 * pi", "0.0", Result.Zero),
        ("6.5", "4 * pi - 6.5", Result.Zero),
        ("angle(2 * pi)", "0.0", Result.Zero),
    ],
)
def test_controlled_rotation_preserves_relative_phase(gate, first, second, expected) -> None:
    # A full turn negates only the controlled branch. The final H makes that phase observable.
    results = run(
        f"""
        include "stdgates.inc";
        qubit[2] q;
        output bit result;
        h q[0];
        {gate}({first}) q[0], q[1];
        {gate}({second}) q[0], q[1];
        h q[0];
        result = measure q[0];
        """,
        shots=1,
    )
    assert results == [expected]


def test_custom_crx_keeps_its_gate_definition() -> None:
    results = run(
        """
        gate crx(theta) c, t { U(pi, 0.0, pi) t; }
        qubit[2] q;
        output bit result;
        crx(2 * pi) q[0], q[1];
        result = measure q[1];
        """,
        shots=1,
    )
    assert results == [Result.One]


def test_run_with_noise_produces_noisy_results() -> None:
    result = run(
        """
        include "stdgates.inc";
        qubit q1;
        qubit q2;
        output int errors;
        for int i in [0:100] {
          h q1;
          cx q1, q2;
          bit[2] c;
          c[0] = measure q1;
          c[1] = measure q2;
          reset q1;
          reset q2;
          if (c[0] != c[1]) { errors += 1; }
        }
        """,
        shots=1,
        noise=BitFlipNoise(0.5),
        seed=0,
    )
    assert result[0] > 5
    result = run(
        """
        include "stdgates.inc";
        output int errors;
        qubit q;
        for int i in [0:100] {
          bit c = measure q;
          reset q;
          if (c != 0) { errors+=1; }
        }
        """,
        shots=1,
        noise=BitFlipNoise(0.5),
        seed=0,
    )
    assert result[0] > 5


def test_run_with_qubit_loss_produces_lossy_results() -> None:
    result = run(
        """
        qubit q1;
        bit c1;
        c1 = measure q1;
        """,
        shots=1,
        qubit_loss=1.0,
        seed=0,
    )
    assert result[0] == Result.Loss


def test_run_with_qubit_loss_detects_loss_with_mresetzchecked() -> None:
    result = run(
        """
        include "qdk.inc";
        qubit q1;
        int r;
        r = mresetz_checked(q1);
        """,
        shots=1,
        qubit_loss=1.0,
        seed=0,
    )
    assert result[0] == 2


def test_run_without_qubit_loss_does_not_detect_loss_with_mresetzchecked() -> None:
    result = run(
        """
        include "qdk.inc";
        qubit q1;
        int r;
        r = mresetz_checked(q1);
        """,
        shots=1,
        seed=0,
    )
    assert result[0] == 0


def test_mresetzchecked_not_present_without_qdk_inc() -> None:
    with pytest.raises(QasmError) as excinfo:
        run(
            """
            include "stdgates.inc";
            qubit q1;
            bit[2] r;
            r = mresetz_checked(q1);
            """,
            shots=1,
            seed=0,
        )
    assert "undefined symbol: mresetz_checked" in str(excinfo.value)


def test_postselectz_one() -> None:
    result = run(
        """
        include "stdgates.inc";
        include "qdk.inc";
        qubit q1;
        bit r;
        h q1;
        postselectz(1, q1);
        r = measure q1;
        """,
        shots=100,
        seed=0,
    )
    assert all(r == Result.One for r in result)


def test_postselectz_zero() -> None:
    result = run(
        """
        include "stdgates.inc";
        include "qdk.inc";
        qubit q1;
        bit r;
        h q1;
        postselectz(0, q1);
        r = measure q1;
        """,
        shots=100,
        seed=0,
    )
    assert all(r == Result.Zero for r in result)


def test_postselectz_not_present_without_qdk_inc() -> None:
    with pytest.raises(QasmError) as excinfo:
        run(
            """
            include "stdgates.inc";
            qubit q1;
            bit r;
            postselectz(0, q1);
            r = measure q1;
            """,
            shots=100,
            seed=0,
        )
    assert "undefined symbol: postselectz" in str(excinfo.value)


def test_run_with_result(capsys) -> None:
    results = run("output bit c;", 3)
    assert results == [Result.Zero, Result.Zero, Result.Zero]


def test_broadcast_run_preserves_operation_multiplicity() -> None:
    results = run(_BROADCAST_SOURCE, shots=2)

    assert results == [[Result.One, Result.One, Result.One]] * 2


# Import


def test_import_creates_python_callable_by_default_named_program() -> None:
    init(target_profile=TargetProfile.Base)
    import_openqasm("")
    assert code.program is not None


def test_import_python_callable_name_can_be_set() -> None:
    init(target_profile=TargetProfile.Base)
    import_openqasm("", name="Foo")
    assert code.Foo is not None


def test_import_can_process_fragments_to_modify_intereter_state() -> None:
    init(target_profile=TargetProfile.Base)
    import_openqasm("int x = 42;", program_type=ProgramType.Fragments)

    assert qsharp_eval("x") == 42


def test_import_can_declare_callables_from_fragments() -> None:
    init(target_profile=TargetProfile.Base)
    import_openqasm(
        "def Foo() -> int { return 42; }", program_type=ProgramType.Fragments
    )

    assert qsharp_eval("Foo()") == 42


def test_import_can_declare_files_with_namespaces() -> None:
    init(target_profile=TargetProfile.Adaptive_RI)
    import_openqasm("output int x; x = 42;", program_type=ProgramType.File)

    assert qsharp_eval("qasm_import.program()") == 42


# Import + Run


def test_run_imported_with_noise_produces_noisy_results() -> None:
    init()
    import_openqasm(
        """
        include "stdgates.inc";
        qubit q1;
        qubit q2;
        output int errors;
        for int i in [0:100] {
          h q1;
          cx q1, q2;
          bit[2] c;
          c[0] = measure q1;
          c[1] = measure q2;
          reset q1;
          reset q2;
          if (c[0] != c[1]) { errors += 1; }
        }
        """,
        name="Program0",
    )
    result = qsharp_run(
        "{ use (q1, q2) = (Qubit(), Qubit()); Program0(q1, q2) }",
        shots=1,
        noise=BitFlipNoise(0.5),
        seed=0,
    )
    assert result[0] > 5

    result = import_openqasm(
        """
        include "stdgates.inc";
        output int errors;
        qubit q;
        for int i in [0:100] {
          bit c = measure q;
          reset q;
          if (c != 0) { errors+=1; }
        }
        """,
        name="Program1",
    )
    result = qsharp_run(
        "{ use q = Qubit(); Program1(q) }",
        shots=1,
        noise=BitFlipNoise(0.5),
        seed=0,
    )
    assert result[0] > 5


def test_run_with_result_from_callable(capsys) -> None:
    init()
    import_openqasm("output bit c;", name="Foo")
    results = qsharp_run(code.Foo, shots=3)
    assert results == [Result.Zero, Result.Zero, Result.Zero]


def test_run_with_result_callback(capsys) -> None:
    def on_result(result):
        nonlocal called
        called = True
        assert result["result"] == Result.Zero

    called = False
    init()
    import_openqasm("output bit c;", name="Foo")
    results = qsharp_run(code.Foo, shots=3, on_result=on_result, save_events=True)
    assert (
        str(results)
        == "[{'result': Zero, 'events': [], 'messages': [], 'matrices': [], 'dumps': []}, {'result': Zero, 'events': [], 'messages': [], 'matrices': [], 'dumps': []}, {'result': Zero, 'events': [], 'messages': [], 'matrices': [], 'dumps': []}]"
    )
    stdout = capsys.readouterr().out
    assert stdout == ""
    assert called


def test_run_with_result_callback_from_callable_with_args(capsys) -> None:
    def on_result(result):
        nonlocal called
        called = True
        assert result["result"] == [Result.Zero, Result.Zero]

    called = False
    init()
    import_openqasm("input int a; output bit[2] c;", name="Foo")
    results = qsharp_run(code.Foo, 3, 2, on_result=on_result, save_events=True)
    assert (
        str(results)
        == "[{'result': [Zero, Zero], 'events': [], 'messages': [], 'matrices': [], 'dumps': []}, {'result': [Zero, Zero], 'events': [], 'messages': [], 'matrices': [], 'dumps': []}, {'result': [Zero, Zero], 'events': [], 'messages': [], 'matrices': [], 'dumps': []}]"
    )

    assert called


def test_run_with_callable_and_seed_produces_deterministic_shot_results() -> None:
    init()
    import_openqasm(
        'include "stdgates.inc";qubit[32] qs;h qs;bit[32] c = measure qs;',
        program_type=ProgramType.File,
    )
    result1 = run(
        code.qasm_import.program,
        shots=10,
        seed=42,
    )
    result2 = run(
        code.qasm_import.program,
        shots=10,
        seed=42,
    )
    assert (
        result1[0] != result1[2]
    )  # Check that we actually got some randomness in the results
    assert result1 == result2
    result3 = run(
        code.qasm_import.program,
        shots=10,
        seed=None,
    )
    assert result1 != result3


@pytest.mark.parametrize("entry", ["source", "callable"])
def test_run_with_nearby_seeds_shares_no_shots(entry: str) -> None:
    # Each shot measures 32 qubits in superposition, so shots that aren't reproductions of each
    # other agree with negligible probability, whatever the seed.
    source = 'include "stdgates.inc";qubit[32] qs;h qs;bit[32] c = measure qs;'
    if entry == "callable":
        init()
        import_openqasm(source, program_type=ProgramType.File)
        source = code.qasm_import.program

    def shots(seed: int) -> list:
        return [str(result) for result in run(source, shots=8, seed=seed)]

    result1 = shots(1)
    assert len(set(result1)) == len(result1)
    assert result1 == shots(1)
    assert not set(result1) & set(shots(2))


def test_run_with_invalid_shots_produces_error() -> None:
    init()
    import_openqasm("output bit[2] c;", name="Foo")
    try:
        run(code.Foo, -1)
    except ValueError as e:
        assert str(e) == "The number of shots must be greater than 0."
    else:
        assert False

    try:
        run(code.Foo, 0)
    except ValueError as e:
        assert str(e) == "The number of shots must be greater than 0."
    else:
        assert False


# Compile


def test_compile_qir_input_data() -> None:
    operation = compile("qubit q; output bit c; c = measure q;")
    qir = operation._repr_qir_()
    assert isinstance(qir, bytes)


def test_compile_qir_str() -> None:
    qir = str(compile("qubit q; output bit c; c = measure q;"))
    assert "define i64 @ENTRYPOINT__main()" in qir
    assert '"required_num_qubits"="1" "required_num_results"="1"' in qir


def test_broadcast_compile_qir_preserves_operation_multiplicity() -> None:
    qir = str(compile(_BROADCAST_SOURCE, target_profile=TargetProfile.Base))

    assert qir.count("call void @__quantum__qis__x__body") == 3
    assert qir.count("call void @__quantum__qis__m__body") == 3
    assert '"required_num_qubits"="3" "required_num_results"="3"' in qir


def test_compile_qir_str_with_single_arg_raises_error() -> None:
    init(target_profile=TargetProfile.Base)
    with pytest.raises(QSharpError) as excinfo:
        compile("""
            include "stdgates.inc";
            input float f;
            qubit q;
            rx(f) q;
            output bit c;
            c = measure q;
            """)
    assert str(excinfo.value) == """Circuit has unbound input parameters
  help: Parameters: f: Double"""


# Import + Compile


def test_compile_qir_str_from_python_callable() -> None:
    init(target_profile=TargetProfile.Base)
    import_openqasm("qubit q; output bit c; c = measure q;", name="Program")
    operation = qsharp_compile("{ use q = Qubit(); Program(q) }")
    qir = str(operation)
    assert "define i64 @ENTRYPOINT__main()" in qir
    assert '"required_num_qubits"="1" "required_num_results"="1"' in qir


def test_compile_qir_str_from_python_callable_with_single_arg() -> None:
    init(target_profile=TargetProfile.Base)
    import_openqasm(
        """
        include "stdgates.inc";
        input float f;
        qubit q;
        rx(f) q;
        output bit c;
        c = measure q;
        """,
        program_type=ProgramType.File,
    )

    operation = compile(code.qasm_import.program, pi)
    qir = str(operation)
    assert "define i64 @ENTRYPOINT__main()" in qir
    assert (
        "call void @__quantum__qis__rx__body(double 3.141592653589793, %Qubit* inttoptr (i64 0 to %Qubit*))"
        in qir
    )
    assert (
        "call void @__quantum__rt__result_record_output(%Result* inttoptr (i64 0 to %Result*), i8* getelementptr inbounds ([4 x i8], [4 x i8]* @0, i64 0, i64 0))"
        in qir
    )
    assert '"required_num_qubits"="1" "required_num_results"="1"' in qir


def test_compile_qir_str_from_python_callable_with_multiple_args() -> None:
    init(target_profile=TargetProfile.Base)
    import_openqasm(
        """
        include "stdgates.inc";
        input float f;
        input float d;
        qubit q;
        rx(f/d) q;
        output bit c;
        c = measure q;
        """,
        name="Program",
        program_type=ProgramType.File,
    )
    operation = compile(code.qasm_import.Program, 2 * pi, 2.0)
    qir = str(operation)
    assert "define i64 @ENTRYPOINT__main()" in qir
    assert (
        "call void @__quantum__qis__rx__body(double 3.141592653589793, %Qubit* inttoptr (i64 0 to %Qubit*))"
        in qir
    )
    assert (
        "call void @__quantum__rt__result_record_output(%Result* inttoptr (i64 0 to %Result*), i8* getelementptr inbounds ([4 x i8], [4 x i8]* @0, i64 0, i64 0))"
        in qir
    )
    assert '"required_num_qubits"="1" "required_num_results"="1"' in qir


def test_compile_qir_str_from_python_callable_with_multiple_args_passed_as_tuple() -> (
    None
):
    init(target_profile=TargetProfile.Base)
    import_openqasm(
        """
        include "stdgates.inc";
        input float f;
        input float d;
        qubit q;
        rx(f/d) q;
        output bit c;
        c = measure q;
        """,
        name="Program",
        program_type=ProgramType.File,
    )
    args = (2 * pi, 2.0)
    operation = compile(code.qasm_import.Program, args)
    qir = str(operation)
    assert "define i64 @ENTRYPOINT__main()" in qir
    assert (
        "call void @__quantum__qis__rx__body(double 3.141592653589793, %Qubit* inttoptr (i64 0 to %Qubit*))"
        in qir
    )
    assert (
        "call void @__quantum__rt__result_record_output(%Result* inttoptr (i64 0 to %Result*), i8* getelementptr inbounds ([4 x i8], [4 x i8]* @0, i64 0, i64 0))"
        in qir
    )
    assert '"required_num_qubits"="1" "required_num_results"="1"' in qir


def test_compile_qir_str_from_callable_with_mresetzchecked() -> None:
    init(target_profile=TargetProfile.Adaptive_RI)
    import_openqasm(
        """
        include "qdk.inc";
        qubit q1;
        int r;
        r = mresetz_checked(q1);
        """,
        name="Program",
        program_type=ProgramType.File,
    )
    operation = compile(code.qasm_import.Program)
    qir = str(operation)
    assert "define i64 @ENTRYPOINT__main()" in qir
    assert (
        "call zeroext i1 @__quantum__rt__read_loss(%Result* inttoptr (i64 0 to %Result*))"
        in qir
    )
    assert '"required_num_qubits"="1" "required_num_results"="1"' in qir
    assert "call void @__quantum__rt__int_record_output" in qir


def test_callables_exposed_into_env() -> None:
    init()
    import_openqasm(
        "def Four() -> int { return 4; }", program_type=ProgramType.Fragments
    )
    assert code.Four() == 4, "callable should be available"
    import_openqasm(
        "def Add(int a, int b) -> int { return a + b; }",
        program_type=ProgramType.Fragments,
    )
    assert code.Four() == 4, "first callable should still be available"
    assert code.Add(2, 3) == 5, "second callable should be available"
    # After init, the callables should be cleared and no longer available
    init()
    with pytest.raises(AttributeError):
        code.Four()


def test_callable_with_int_exposed_into_env_fails_incorrect_types() -> None:
    init()
    import_openqasm(
        "def Identity(int a) -> int { return a; }", program_type=ProgramType.Fragments
    )
    assert code.Identity(4) == 4
    with pytest.raises(TypeError):
        code.Identity("4")
    with pytest.raises(TypeError):
        code.Identity(4.0)
    with pytest.raises(OverflowError):
        code.Identity(4000000000000000000000)
    with pytest.raises(TypeError):
        code.Identity([4])


def test_callable_with_double_exposed_into_env_fails_incorrect_types() -> None:
    init()
    import_openqasm(
        "def Identity(float a) -> float { return a; }",
        program_type=ProgramType.Fragments,
    )
    assert code.Identity(4.0) == 4.0
    assert code.Identity(4) == 4.0
    with pytest.raises(TypeError):
        code.Identity("4")
    with pytest.raises(TypeError):
        code.Identity([4])


def test_callable_with_bigint_exposed_into_env_fails_incorrect_types() -> None:
    init()
    import_openqasm(
        "def Identity(int[128] a) -> int[128] { return a; }",
        program_type=ProgramType.Fragments,
    )
    assert code.Identity(4000000000000000000000) == 4000000000000000000000
    with pytest.raises(TypeError):
        code.Identity("4")
    with pytest.raises(TypeError):
        code.Identity(4.0)


def test_callable_with_bool_exposed_into_env_fails_incorrect_types() -> None:
    init()
    import_openqasm(
        "def Identity(bool a) -> bool { return a; }", program_type=ProgramType.Fragments
    )
    assert code.Identity(True) == True
    with pytest.raises(TypeError):
        code.Identity("4")
    with pytest.raises(TypeError):
        code.Identity(4)
    with pytest.raises(TypeError):
        code.Identity(4.0)
    with pytest.raises(TypeError):
        code.Identity([4])


def test_callable_with_array_exposed_into_env_fails_incorrect_types() -> None:
    init()
    import_openqasm(
        "def fst(readonly array[int, #dim = 1] arr_arg) -> int { return arr_arg[0]; }",
        program_type=ProgramType.Fragments,
    )
    assert code.fst([4, 5, 6]) == 4
    assert code.fst((5, 6, 7)) == 5
    with pytest.raises(QSharpError):  # out of range
        code.fst([])
    with pytest.raises(TypeError):
        code.fst((4, 5.0, 6))
    with pytest.raises(TypeError):
        code.fst(4)
    with pytest.raises(TypeError):
        code.fst("4")
    with pytest.raises(TypeError):
        code.fst(4.0)
    with pytest.raises(TypeError):
        code.fst([1, 2, 3.0])


@pytest.mark.xfail(
    reason="When compiling fragments, input/output angles should be converted to floats"
)
def test_callables_with_unsupported_types_raise_errors_on_call() -> None:
    init()
    import_openqasm("def Unsupported(angle a) { }", program_type=ProgramType.Fragments)
    with pytest.raises(QSharpError, match='unsupported input type: `UDT<"Angle":'):
        code.Unsupported()


def test_callable_with_complex_input() -> None:
    init()
    import_openqasm(
        "def ComplexInput(complex a) { }", program_type=ProgramType.Fragments
    )
    code.ComplexInput(2 + 3j)


def test_callable_with_complex_output() -> None:
    init()
    import_openqasm(
        "def ComplexOutput() -> complex { return 2 + 3im; }",
        program_type=ProgramType.Fragments,
    )
    assert code.ComplexOutput() == 2 + 3j


def test_callable_with_complex_input_output() -> None:
    init()
    import_openqasm(
        "def ComplexOutput(complex a) -> complex { return 2 * a; }",
        program_type=ProgramType.Fragments,
    )
    assert code.ComplexOutput(2 + 3j) == 4 + 6j


def test_identity_returning_complex_udt() -> None:
    init()
    import_openqasm(
        "def ComplexOutput(complex a) -> complex { return a; }",
        program_type=ProgramType.Fragments,
    )
    assert code.ComplexOutput(2 + 3j) == 2 + 3j


def test_callable_with_angle_input() -> None:
    init()
    import_openqasm("def AngleInput(angle a) { }", program_type=ProgramType.Fragments)
    code.AngleInput(3.14)


def test_callable_with_angle_output() -> None:
    init()
    import_openqasm(
        "def AngleOutput() -> angle { return pi; }",
        program_type=ProgramType.Fragments,
    )
    assert code.AngleOutput() == pi


def test_callable_with_angle_input_output() -> None:
    init()
    import_openqasm(
        "def AngleOutput(angle a) -> angle { return a; }",
        program_type=ProgramType.Fragments,
    )
    assert code.AngleOutput(pi) == pi


def test_circuit_from_program() -> None:
    init()

    c = circuit(
        """
        include "stdgates.inc";
        qubit q1;
        qubit q2;
        x q1;
        """,
    )
    assert str(c) == dedent("""\
        q_0    ── X ──
        q_1    ───────
        """)


def test_circuit_from_program_static() -> None:
    init()

    c = circuit(
        """
        OPENQASM 3.0;
        include "stdgates.inc";
        qubit q;
        bit c;
        h q;
        c = measure q;
        if (c) { x q; }
        """,
        generation_method=CircuitGenerationMethod.Static,
    )
    assert str(c) == dedent("""\
        q_0    ── H ──── M ──── if: c_0 = |1〉 ──
                         ╘═══════════ ● ════════
        """)


@pytest.mark.parametrize(
    "generation_method",
    [
        CircuitGenerationMethod.ClassicalEval,
        CircuitGenerationMethod.Simulate,
        CircuitGenerationMethod.Static,
    ],
)
def test_broadcast_circuit_preserves_operation_multiplicity(
    generation_method: CircuitGenerationMethod,
) -> None:
    init(target_profile=TargetProfile.Base)
    generated = circuit(
        'OPENQASM 3.0; include "stdgates.inc"; qubit[3] q; h q;',
        generation_method=generation_method,
    )

    assert str(generated).count("H") == 3


def test_circuit_from_callable() -> None:
    init()
    import_openqasm(
        """
        include "stdgates.inc";
        qubit q1;
        qubit q2;
        x q1;
        """,
        program_type=ProgramType.Operation,
        name="Foo",
    )
    c = qsharp_circuit("{ use (q1, q2) = (Qubit(), Qubit()); Foo(q1, q2); }")
    assert str(c) == dedent("""\
        q_0    ── X ──
        q_1    ───────
        """)


def test_circuit_from_callable_with_multiple_qubit_registers() -> None:
    init()
    import_openqasm(
        """
        include "stdgates.inc";
        qubit[2] qs1;
        qubit[2] qs2;
        x qs1[0];
        x qs2[1];
        """,
        program_type=ProgramType.Operation,
        name="Foo",
    )
    c = qsharp_circuit("{ use (qs1, qs2) = (Qubit[2], Qubit[2]); Foo(qs1, qs2); }")
    assert str(c) == dedent("""\
        q_0    ── X ──
        q_1    ───────
        q_2    ───────
        q_3    ── X ──
        """)


def test_circuit_from_callable_with_single_qubit_and_qubit_registers() -> None:
    init()
    import_openqasm(
        """
        include "stdgates.inc";
        qubit[2] qs1;
        qubit a;
        qubit[2] qs2;
        x qs1[0];
        x a;
        x qs2[1];
        """,
        program_type=ProgramType.Operation,
        name="Foo",
    )
    c = qsharp_circuit(
        "{ use (qs1, a, qs2) = (Qubit[2], Qubit(), Qubit[2]); Foo(qs1, a, qs2); }"
    )
    assert str(c) == dedent("""\
        q_0    ── X ──
        q_1    ───────
        q_2    ── X ──
        q_3    ───────
        q_4    ── X ──
        """)


def test_circuit_from_callable_with_args() -> None:
    init()
    import_openqasm(
        """
        include "stdgates.inc";
        qubit[2] qs;
        input int nQubits;
        for int i in [0:nQubits-1] {
            x qs[i];
        }
        """,
        name="Foo",
    )
    c = qsharp_circuit("{ use qs = Qubit[2]; Foo(2, qs); }")
    assert str(c) == dedent("""\
        q_0    ── X ──
        q_1    ── X ──
        """)


def test_circuit_with_measure_from_callable() -> None:
    init()
    import_openqasm(
        """include "stdgates.inc"; qubit q; h q; bit c; c = measure q;""",
        name="Foo",
    )
    c = qsharp_circuit("{ use q = Qubit(); Foo(q); }")
    assert str(c) == dedent("""\
        q_0    ── H ──── M ──
                         ╘═══
        """)


def test_circuit_from_callable_static() -> None:
    init(target_profile=TargetProfile.Adaptive_RIF)
    import_openqasm(
        """
        OPENQASM 3.0;
        include "stdgates.inc";
        qubit q;
        bit c;
        h q;
        c = measure q;
        if (c) { x q; }
        """,
        program_type=ProgramType.File,
        name="Foo",
    )
    c = qsharp_circuit(
        code.qasm_import.Foo,
        generation_method=CircuitGenerationMethod.Static,
    )
    assert str(c) == dedent("""\
        q_0    ── H ──── M ──── if: c_0 = |1〉 ──
                         ╘═══════════ ● ════════
        """)


# Estimate


def test_qasm_estimation() -> None:
    res = estimate("""
        include "stdgates.inc";
        const int SIZE = 10;
        qubit[SIZE] q;
        for int i in [0:SIZE-1] {
            t q[i];
            measure q[i];
        }
        """)
    assert res["status"] == "success"
    assert res["physicalCounts"] is not None
    assert res.logical_counts == LogicalCounts(
        {
            "numQubits": 10,
            "tCount": 10,
            "rotationCount": 0,
            "rotationDepth": 0,
            "cczCount": 0,
            "measurementCount": 10,
        }
    )


def test_broadcast_estimation_preserves_operation_multiplicity() -> None:
    result = estimate(
        'OPENQASM 3.0; include "stdgates.inc"; qubit[3] q; t q; measure q;'
    )

    assert result["status"] == "success"
    assert result.logical_counts == LogicalCounts(
        {
            "numQubits": 3,
            "tCount": 3,
            "rotationCount": 0,
            "rotationDepth": 0,
            "cczCount": 0,
            "measurementCount": 3,
        }
    )


def test_qasm_estimate_succeeds_for_dynamic_bool_program_rejected_by_compile() -> None:
    source = """
        OPENQASM 3.0;
        include "stdgates.inc";
        qubit q;
        bit c;
        c = measure q;
        if (c) { x q; }
        """

    with pytest.raises(QSharpError, match="Qdk.Qsc.CapabilitiesCk.UseOfDynamicBool"):
        compile(source, target_profile=TargetProfile.Base)

    res = estimate(source)

    assert res["status"] == "success"
    assert res["physicalCounts"] is not None
    assert res.logical_counts == LogicalCounts(
        {
            "numQubits": 1,
            "tCount": 0,
            "rotationCount": 0,
            "rotationDepth": 0,
            "cczCount": 0,
            "measurementCount": 1,
        }
    )


def test_qasm_estimation_with_single_params() -> None:
    params = EstimatorParams()
    params.error_budget = 0.333
    params.qubit_params.name = QubitParams.MAJ_NS_E4
    assert params.as_dict() == {
        "qubitParams": {"name": "qubit_maj_ns_e4"},
        "errorBudget": 0.333,
    }

    res = estimate(
        """
        include "stdgates.inc";
        const int SIZE = 10;
        qubit[SIZE] q;
        for int i in [0:SIZE-1] {
            t q[i];
            measure q[i];
        }
        """,
        params=params,
    )

    assert res["status"] == "success"
    assert res["physicalCounts"] is not None
    assert res["jobParams"]["qubitParams"]["name"] == "qubit_maj_ns_e4"
    assert res.logical_counts == LogicalCounts(
        {
            "numQubits": 10,
            "tCount": 10,
            "rotationCount": 0,
            "rotationDepth": 0,
            "cczCount": 0,
            "measurementCount": 10,
        }
    )


def test_qasm_estimation_with_multiple_params() -> None:
    params = EstimatorParams(3)
    params.items[0].qubit_params.name = QubitParams.GATE_US_E3
    params.items[0].error_budget = 0.333
    params.items[1].qubit_params.name = QubitParams.GATE_US_E4
    params.items[1].error_budget = 0.333
    params.items[2].qubit_params.name = QubitParams.MAJ_NS_E6
    params.items[2].qec_scheme.name = QECScheme.FLOQUET_CODE
    params.items[2].error_budget = 0.333
    assert params.as_dict() == {
        "items": [
            {
                "qubitParams": {"name": "qubit_gate_us_e3"},
                "errorBudget": 0.333,
            },
            {
                "qubitParams": {"name": "qubit_gate_us_e4"},
                "errorBudget": 0.333,
            },
            {
                "qubitParams": {"name": "qubit_maj_ns_e6"},
                "qecScheme": {"name": "floquet_code"},
                "errorBudget": 0.333,
            },
        ],
        "resumeAfterFailedItem": True,
    }

    res = estimate(
        """
        include "stdgates.inc";
        const int SIZE = 10;
        qubit[SIZE] q;
        for int i in [0:SIZE-1] {
            t q[i];
            measure q[i];
        }
        """,
        params=params,
    )

    for idx in res:
        assert res[idx]["status"] == "success"
        assert res[idx]["physicalCounts"] is not None
        assert (
            res[idx]["jobParams"]["qubitParams"]["name"]
            == params.items[idx].qubit_params.name
        )
        assert res[idx]["logicalCounts"] == LogicalCounts(
            {
                "numQubits": 10,
                "tCount": 10,
                "rotationCount": 0,
                "rotationDepth": 0,
                "cczCount": 0,
                "measurementCount": 10,
            }
        )
    assert res[2]["jobParams"]["qecScheme"]["name"] == QECScheme.FLOQUET_CODE


def test_qasm_estimation_with_multiple_params_from_python_callable() -> None:
    init(target_profile=TargetProfile.Unrestricted)

    params = EstimatorParams(3)
    params.items[0].qubit_params.name = QubitParams.GATE_US_E3
    params.items[0].error_budget = 0.333
    params.items[1].qubit_params.name = QubitParams.GATE_US_E4
    params.items[1].error_budget = 0.333
    params.items[2].qubit_params.name = QubitParams.MAJ_NS_E6
    params.items[2].qec_scheme.name = QECScheme.FLOQUET_CODE
    params.items[2].error_budget = 0.333
    assert params.as_dict() == {
        "items": [
            {
                "qubitParams": {"name": "qubit_gate_us_e3"},
                "errorBudget": 0.333,
            },
            {
                "qubitParams": {"name": "qubit_gate_us_e4"},
                "errorBudget": 0.333,
            },
            {
                "qubitParams": {"name": "qubit_maj_ns_e6"},
                "qecScheme": {"name": "floquet_code"},
                "errorBudget": 0.333,
            },
        ],
        "resumeAfterFailedItem": True,
    }

    import_openqasm(
        """
        include "stdgates.inc";
        const int SIZE = 10;
        qubit[SIZE] q;
        for int i in [0:SIZE-1] {
            t q[i];
            measure q[i];
        }
        """,
        name="Test",
    )

    res = qsharp_estimate("{ use qs = Qubit[10]; Test(qs) }", params=params)

    for idx in res:
        assert res[idx]["status"] == "success"
        assert res[idx]["physicalCounts"] is not None
        assert (
            res[idx]["jobParams"]["qubitParams"]["name"]
            == params.items[idx].qubit_params.name
        )
        assert res[idx]["logicalCounts"] == LogicalCounts(
            {
                "numQubits": 10,
                "tCount": 10,
                "rotationCount": 0,
                "rotationDepth": 0,
                "cczCount": 0,
                "measurementCount": 10,
            }
        )
    assert res[2]["jobParams"]["qecScheme"]["name"] == QECScheme.FLOQUET_CODE


def test_qasm_estimation_with_multiple_params_from_python_callable_with_arg() -> None:
    init(target_profile=TargetProfile.Unrestricted)

    params = EstimatorParams(3)
    params.items[0].qubit_params.name = QubitParams.GATE_US_E3
    params.items[0].error_budget = 0.333
    params.items[1].qubit_params.name = QubitParams.GATE_US_E4
    params.items[1].error_budget = 0.333
    params.items[2].qubit_params.name = QubitParams.MAJ_NS_E6
    params.items[2].qec_scheme.name = QECScheme.FLOQUET_CODE
    params.items[2].error_budget = 0.333
    assert params.as_dict() == {
        "items": [
            {
                "qubitParams": {"name": "qubit_gate_us_e3"},
                "errorBudget": 0.333,
            },
            {
                "qubitParams": {"name": "qubit_gate_us_e4"},
                "errorBudget": 0.333,
            },
            {
                "qubitParams": {"name": "qubit_maj_ns_e6"},
                "qecScheme": {"name": "floquet_code"},
                "errorBudget": 0.333,
            },
        ],
        "resumeAfterFailedItem": True,
    }

    import_openqasm(
        """
        include "stdgates.inc";
        input int discard;
        const int SIZE = 7;
        qubit[SIZE] q;
        for int i in [0:SIZE-1] {
            t q[i];
            measure q[i];
        }
        """,
        name="Test",
    )

    res = qsharp_estimate("{ use qs = Qubit[7]; Test(8, qs) }", params)

    for idx in res:
        assert res[idx]["status"] == "success"
        assert res[idx]["physicalCounts"] is not None
        assert (
            res[idx]["jobParams"]["qubitParams"]["name"]
            == params.items[idx].qubit_params.name
        )
        assert res[idx]["logicalCounts"] == LogicalCounts(
            {
                "numQubits": 7,
                "tCount": 7,
                "rotationCount": 0,
                "rotationDepth": 0,
                "cczCount": 0,
                "measurementCount": 7,
            }
        )
    assert res[2]["jobParams"]["qecScheme"]["name"] == QECScheme.FLOQUET_CODE
