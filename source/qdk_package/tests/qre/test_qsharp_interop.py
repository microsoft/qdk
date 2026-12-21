# Copyright (c) Microsoft Corporation.
# Licensed under the MIT License.

import pytest

from qdk import TargetProfile
from qdk._context import Context
from qdk._native import QSharpError
from qdk.qre import (
    ISA,
    LOGICAL,
    PSSPC,
    DynamicMemoryCompute,
    LatticeSurgery,
    linear_function,
    property_keys,
)
from qdk.qre._qre import _ProvenanceGraph
from qdk.qre.application import QSharpApplication
from qdk.qre.instruction_ids import (
    CCX,
    CX,
    LATTICE_SURGERY,
    MEAS_RESET_Z,
    MEAS_Z,
    PAULI_X,
    T,
)
from qdk.qre.interop import trace_from_qir

SMALL_PROGRAM = """
{
    use (a, b, c) = (Qubit(), Qubit(), Qubit());
    X(a);
    CNOT(a, b);
    CCNOT(a, b, c);
    let _ = M(a);
    MResetZ(b);
}
"""


def _make_basic_isa() -> ISA:
    graph = _ProvenanceGraph()
    return graph.make_isa(
        [
            graph.add_instruction(
                LATTICE_SURGERY,
                encoding=LOGICAL,
                arity=None,
                time=1000,
                space=linear_function(50),
                error_rate=linear_function(1e-6),
            ),
            graph.add_instruction(
                T, encoding=LOGICAL, time=1000, space=400, error_rate=1e-8
            ),
        ]
    )


def test_qsharp_trace_backend_from_entry_expr():
    app = QSharpApplication(SMALL_PROGRAM, use_trace_backend=True)
    trace = app.get_trace()

    assert trace.compute_qubits == 3
    assert trace.total_qubits == 3
    assert trace.num_gates == 5
    assert trace.depth == 4
    assert {c.id for c in trace.required_isa} == {
        PAULI_X,
        CX,
        CCX,
        MEAS_Z,
        MEAS_RESET_Z,
    }

    transformed = PSSPC(num_ts_per_rotation=16, ccx_magic_states=False).transform(trace)
    assert transformed is not None
    transformed = LatticeSurgery().transform(transformed)
    assert transformed is not None

    result = transformed.estimate(_make_basic_isa(), max_error=float("inf"))
    assert result is not None
    assert result.qubits > 0
    assert result.runtime > 0


def test_qsharp_trace_backend_from_callable(context: Context):
    context.eval(
        """
        namespace TestTraceInterop {
            operation Entry() : Unit {
                use (a, b, c) = (Qubit(), Qubit(), Qubit());
                X(a);
                CNOT(a, b);
                CCNOT(a, b, c);
                let _ = M(a);
                MResetZ(b);
            }
        }
        """
    )

    app = QSharpApplication(context.code.TestTraceInterop.Entry, use_trace_backend=True)
    trace = app.get_trace()

    assert trace.compute_qubits == 3
    assert trace.num_gates == 5
    assert {c.id for c in trace.required_isa} == {
        PAULI_X,
        CX,
        CCX,
        MEAS_Z,
        MEAS_RESET_Z,
    }


def test_stream_psspc_across_chunks(context: Context):
    context.eval(
        """
        operation StreamExample(steps : Int) : Unit {
            use qs = Qubit[2];
            for i in 1..steps {
                Rz(0.17, qs[0]);
                CNOT(qs[0], qs[1]);
                if MResetZ(qs[1]) == One { T(qs[0]); }
            }
            use work = Qubit[4];
            for q in work { H(q); }
            Rz(0.31, qs[1]);
        }
        """
    )
    app = QSharpApplication(
        context.code.StreamExample, args=(4200,), use_trace_backend=True
    )
    policies = [PSSPC(num_ts_per_rotation=n) for n in (23, 9, 23)]
    context.set_quantum_seed(37)
    trace = app.get_trace()
    capacities = [4, 2, 6, 10**12, 4]
    context.set_quantum_seed(37)
    groups = app.stream_psspc_many(compute_capacities=capacities, policies=policies)
    assert len(groups) == len(capacities)
    for capacity, layouts in zip(capacities, groups):
        placed = DynamicMemoryCompute(
            compute_capacity_percentage=min(1.0, capacity / trace.compute_qubits)
        ).transform(trace)
        assert len(layouts) == len(policies)
        for actual, policy in zip(layouts, policies):
            expected = policy.transform(placed)
            assert actual.compute_qubits == expected.compute_qubits
            assert actual.memory_qubits == expected.memory_qubits
            assert actual.resource_states == expected.resource_states
            assert actual.depth == expected.depth
            assert actual.base_error == expected.base_error
            assert actual.get_property(property_keys.ALGORITHM_COMPUTE_QUBITS) == 6
            assert (
                actual.get_property(property_keys.NUM_TS_PER_ROTATION)
                == policy.num_ts_per_rotation
            )


def test_stream_psspc_expression_and_unit_callable(context: Context):
    context.eval("operation StreamUnit() : Unit " + SMALL_PROGRAM)
    policies = [PSSPC(ccx_magic_states=flag) for flag in (True, False)]
    for entry in (SMALL_PROGRAM, context.code.StreamUnit):
        app = QSharpApplication(entry)
        layouts = app.stream_psspc(compute_capacity=3, policies=policies)
        assert layouts[0].resource_states[CCX] == 1
        assert layouts[1].resource_states[T] > 0


def test_stream_psspc_invalid_inputs():
    app = QSharpApplication(SMALL_PROGRAM)
    with pytest.raises(ValueError, match="positive"):
        app.stream_psspc(compute_capacity=0, policies=[PSSPC()])
    with pytest.raises(QSharpError, match="requires 3 distinct qubits"):
        app.stream_psspc(compute_capacity=2, policies=[PSSPC()])
    with pytest.raises(ValueError, match="policy"):
        app.stream_psspc(compute_capacity=3, policies=[])
    with pytest.raises(ValueError, match="capacity"):
        app.stream_psspc_many(compute_capacities=[], policies=[PSSPC()])
    with pytest.raises(ValueError, match="positive"):
        app.stream_psspc_many(compute_capacities=[3, 0], policies=[PSSPC()])
    with pytest.raises(TypeError, match="integer"):
        app.stream_psspc_many(compute_capacities=[3, True], policies=[PSSPC()])


@pytest.mark.parametrize("padding", [0, 8191])
def test_stream_psspc_recovers_after_placement_error(context: Context, padding: int):
    context.eval(
        """
        operation StreamRecovery(padding : Int) : Unit {
            use qs = Qubit[2];
            CNOT(qs[0], qs[1]);
            for _ in 1..padding { H(qs[0]); }
            if padding == 8191 { fail "should have stopped at the chunk boundary"; }
            T(qs[1]);
        }
        """
    )
    app = QSharpApplication(context.code.StreamRecovery, args=(padding,))
    with pytest.raises(QSharpError, match="requires 2 distinct qubits"):
        app.stream_psspc_many(compute_capacities=[2, 1], policies=[PSSPC()])
    retry = QSharpApplication(context.code.StreamRecovery, args=(0,))
    groups = retry.stream_psspc_many(compute_capacities=[2, 3], policies=[PSSPC()])
    assert [group[0].resource_states[T] for group in groups] == [1, 1]


@pytest.mark.parametrize(
    "directive, message",
    [
        ("Std.Memory.Store(q);", "explicit memory"),
        ("Std.Memory.Load(q);", "explicit memory"),
        (
            "within { Std.ResourceEstimation.RepeatEstimates(2); } apply { H(q); }",
            "RepeatEstimates",
        ),
    ],
)
def test_stream_psspc_rejects_unsupported_directives(directive, message):
    app = QSharpApplication("{ use q = Qubit(); " + directive + " }")
    with pytest.raises(QSharpError, match=message):
        app.stream_psspc(compute_capacity=1, policies=[PSSPC()])


@pytest.mark.parametrize("use_qir", [False, True], ids=["trace_backend", "qir"])
def test_psspc_on_trace_matches_logical_counts(use_qir: bool):
    """PSSPC charges rotations by multiples of pi/4 as the Q# logical counter does."""
    context = Context(target_profile=TargetProfile.Base)
    context.eval(
        """
        namespace TestPi4Rotations {
            import Std.Math.PI;

            operation Entry() : Unit {
                use (a, b, c) = (Qubit(), Qubit(), Qubit());
                Rz(PI() / 2.0, c);
                Rz(PI(), a);
                Rz(0.3, a);
                Rz(PI() / 4.0, a);
                Rxx(3.0 * PI() / 4.0, a, b);
                Rz(-PI() / 4.0, b);
                Rx(0.7, b);
                Ryy(PI() / 4.0, b, c);
                T(c);
                CCNOT(a, b, c);
            }
        }
        """
    )
    entry = context.code.TestPi4Rotations.Entry

    counts = context.logical_counts(entry)
    assert counts["tCount"] == 5
    assert counts["rotationCount"] == 2
    assert counts["rotationDepth"] == 2
    assert counts["cczCount"] == 1

    if use_qir:
        trace = trace_from_qir(str(context.compile(entry)))
    else:
        trace = QSharpApplication(entry, use_trace_backend=True).get_trace()

    num_ts_per_rotation = 16
    psspc = PSSPC(num_ts_per_rotation=num_ts_per_rotation, ccx_magic_states=False)
    actual = psspc.transform(trace)
    expected = psspc.transform(QSharpApplication(counts).get_trace())

    assert actual.resource_states == {
        T: counts["tCount"]
        + num_ts_per_rotation * counts["rotationCount"]
        + 4 * counts["cczCount"]
    }
    assert actual.resource_states == expected.resource_states
    assert actual.depth == expected.depth
    assert actual.base_error == pytest.approx(expected.base_error)
