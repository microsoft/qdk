# Copyright (c) Microsoft Corporation.
# Licensed under the MIT License.


import json
from dataclasses import dataclass, field

import pytest
from qdk import _native, qsharp

from qdk.qre import (
    Application,
    DynamicMemoryCompute,
    ISA,
    LOGICAL,
    PSSPC,
    ErrorComposition,
    EstimationResult,
    LatticeSurgery,
    Trace,
    Unmemory,
    linear_function,
)
from qdk.qre._qre import _ProvenanceGraph
from qdk.qre._enumeration import _enumerate_instances
from qdk.qre.application import QSharpApplication, TraceApplication
from qdk.qre.instruction_ids import CCX, CNOT, LATTICE_SURGERY, T, RZ
from qdk.qre.property_keys import (
    ALGORITHM_COMPUTE_QUBITS,
    ALGORITHM_MEMORY_QUBITS,
    LOGICAL_COMPUTE_QUBITS,
    LOGICAL_MEMORY_QUBITS,
)


def _assert_estimation_result(trace: Trace, result: EstimationResult, isa: ISA):
    """Assert that an estimation result matches expected qubit, runtime, and error values."""
    actual_qubits = (
        isa[LATTICE_SURGERY].expect_space(trace.compute_qubits)
        + isa[T].expect_space() * result.factories[T].copies
    )
    if CCX in trace.resource_states:
        actual_qubits += isa[CCX].expect_space() * result.factories[CCX].copies
    assert result.qubits == actual_qubits

    assert (
        result.runtime
        == isa[LATTICE_SURGERY].expect_time(trace.compute_qubits) * trace.depth
    )

    actual_error = (
        trace.base_error
        + isa[LATTICE_SURGERY].expect_error_rate(trace.compute_qubits) * trace.depth
        + isa[T].expect_error_rate() * result.factories[T].states
    )
    if CCX in trace.resource_states:
        actual_error += isa[CCX].expect_error_rate() * result.factories[CCX].states
    assert abs(result.error - actual_error) <= 1e-8


def test_trace_application():
    """Reuse the original trace through direct access and application enumeration."""
    trace = Trace(2)
    trace.add_operation(T, [0])
    app = TraceApplication(trace)

    assert app.get_trace() is trace
    assert list(app.enumerate_traces()) == [trace]
    assert list(app.enumerate_traces_with_parameters()) == [(None, trace)]


def test_repeated_lru_placement_round_trip():
    trace = Trace(3)
    body = trace.add_block(13)
    for q in range(3):
        body.add_operation(RZ, [q], [0.25])
    trace.add_operation(T, [0])
    flat = Trace(3)
    for g in trace.flatten():
        flat.add_operation(g.id, list(g.qubits), list(g.params))

    placement = DynamicMemoryCompute(compute_capacity_percentage=2 / 3)
    placed = placement.transform(trace)
    reference = placement.transform(flat)
    assert placed is not None and reference is not None
    restored = Trace.from_json(placed.to_json())
    expected = [(g.id, g.qubits, g.params) for g in reference.flatten()]
    layout = PSSPC(num_ts_per_rotation=16)
    direct = layout.transform(reference)
    assert direct is not None
    for candidate in (placed, restored):
        assert [(g.id, g.qubits, g.params) for g in candidate.flatten()] == expected
        assert candidate.depth == reference.depth
        result = layout.transform(candidate)
        assert result is not None
        assert result.depth == direct.depth
        assert result.resource_states == direct.resource_states

    placed.add_operation(T, [0])
    updated = layout.transform(placed)
    assert updated is not None
    assert updated.depth == direct.depth + 1

    fresh = placement.transform(trace)
    assert fresh is not None
    assert layout.transform(fresh) is not None
    body = fresh.add_block(3)
    before = layout.transform(fresh)
    assert before is not None
    body.add_operation(T, [1])
    after = layout.transform(fresh)
    assert after is not None
    assert after.depth == before.depth + 3
    assert after.resource_states[T] == before.resource_states[T] + 3


def test_lru_recovery_across_warmup_boundary():
    placement = DynamicMemoryCompute(compute_capacity_percentage=2 / 3)
    for n in (1, 2, 3, 4, 7):
        trace = Trace(3)
        body = trace.add_block(n)
        for q in range(3):
            body.add_operation(T, [q])
        trace.add_operation(T, [0])
        placed = placement.transform(trace)
        assert placed is not None
        placed.add_block(0).add_operation(T, [1])
        placed.add_block(2).add_operation(T, [0])
        recovered = Unmemory().transform(Trace.from_json(placed.to_json()))
        assert recovered is not None
        assert recovered.compute_qubits == 3
        assert [g.qubits[0] for g in recovered.flatten()] == (
            [0, 1, 2] * n + [0] + [2 * (n % 2)] * 2
        )


def test_logical_permutation_with_memory_metadata_round_trip():
    """Adding memory capacity must not reinterpret logical IDs as physical slots."""
    trace = Trace(3)
    trace.add_block(4).add_operation(T, [0])
    doc = json.loads(trace.to_json())
    body = doc["block"]["operations"][0].pop("BlockOperation")
    doc["block"]["operations"][0]["MappedBlockOperation"] = [body, [[0, 2], [2, 0]]]
    logical = Trace.from_json(json.dumps(doc))
    logical.memory_qubits = 1
    for candidate in (logical, Trace.from_json(logical.to_json())):
        recovered = Unmemory().transform(candidate)
        assert recovered is not None
        assert recovered.compute_qubits == 4
        assert recovered.memory_qubits is None
        assert [g.qubits[0] for g in recovered.flatten()] == [0, 2, 0, 2]


def test_mapped_trace_rejects_invalid_address_permutations():
    trace = Trace(3)
    body = trace.add_block(9)
    for q in range(3):
        body.add_operation(T, [q])
    placed = DynamicMemoryCompute(compute_capacity_percentage=2 / 3).transform(trace)
    assert placed is not None
    doc = json.loads(placed.to_json())
    mapped = next(
        op["MappedBlockOperation"]
        for op in doc["block"]["operations"]
        if "MappedBlockOperation" in op
    )
    for dest in [placed.compute_qubits, placed.total_qubits]:
        mapped[1] = [[0, dest], [dest, 0]]
        with pytest.raises(_native.EstimationError, match="permutation"):
            Trace.from_json(json.dumps(doc))


def test_empty_nested_repetitions_do_not_change_mapped_depth():
    trace = Trace(3)
    body = trace.add_block(9)
    for q in range(3):
        body.add_operation(T, [q])
    placed = DynamicMemoryCompute(compute_capacity_percentage=2 / 3).transform(trace)
    assert placed is not None
    depth = placed.depth
    layout = PSSPC().transform(placed)
    assert layout is not None
    placed.add_block(1 << 32).add_block(1 << 32)
    assert placed.depth == depth
    assert sum(1 for _ in placed.flatten()) == placed.num_gates
    updated = PSSPC().transform(placed)
    assert updated is not None
    assert updated.depth == layout.depth


def test_trace_properties():
    """Test setting and getting typed properties on a Trace."""
    trace = Trace(42)

    INT = 0
    FLOAT = 1
    BOOL = 2
    STR = 3

    trace.set_property(INT, 42)
    assert trace.get_property(INT) == 42
    assert isinstance(trace.get_property(INT), int)

    trace.set_property(FLOAT, 3.14)
    assert trace.get_property(FLOAT) == 3.14
    assert isinstance(trace.get_property(FLOAT), float)

    trace.set_property(BOOL, True)
    assert trace.get_property(BOOL) is True
    assert isinstance(trace.get_property(BOOL), bool)

    trace.set_property(STR, "hello")
    assert trace.get_property(STR) == "hello"
    assert isinstance(trace.get_property(STR), str)


def test_qsharp_application():
    """Test QSharpApplication trace generation and estimation from a Q# program."""
    code = """
    {{
        use (a, b, c) = (Qubit(), Qubit(), Qubit());
        T(a);
        CCNOT(a, b, c);
        Rz(1.2345, a);
    }}
    """

    app = QSharpApplication(code)
    trace = app.get_trace()

    assert trace.compute_qubits == 3
    assert trace.depth == 3
    assert trace.resource_states == {}

    assert {c.id for c in trace.required_isa} == {CCX, T, RZ}

    graph = _ProvenanceGraph()
    isa = graph.make_isa(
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
            graph.add_instruction(
                CCX, encoding=LOGICAL, time=2000, space=800, error_rate=1e-10
            ),
        ]
    )

    # Properties from the program
    counts = qsharp.logical_counts(code)
    num_ts = counts["tCount"]
    num_ccx = counts["cczCount"]
    num_rotations = counts["rotationCount"]
    rotation_depth = counts["rotationDepth"]

    lattice_surgery = LatticeSurgery()

    counter = 0
    for psspc in _enumerate_instances(PSSPC):
        counter += 1
        trace2 = psspc.transform(trace)
        assert trace2 is not None
        trace2 = lattice_surgery.transform(trace2)
        assert trace2 is not None
        assert trace2.compute_qubits == 12
        assert (
            trace2.depth
            == num_ts
            + num_ccx * 3
            + num_rotations
            + rotation_depth * psspc.num_ts_per_rotation
        )
        if psspc.ccx_magic_states:
            assert trace2.resource_states == {
                T: num_ts + psspc.num_ts_per_rotation * num_rotations,
                CCX: num_ccx,
            }
            assert {c.id for c in trace2.required_isa} == {CCX, T, LATTICE_SURGERY}
        else:
            assert trace2.resource_states == {
                T: num_ts + psspc.num_ts_per_rotation * num_rotations + 4 * num_ccx
            }
            assert {c.id for c in trace2.required_isa} == {T, LATTICE_SURGERY}
        assert trace2.get_property(ALGORITHM_COMPUTE_QUBITS) == 3
        assert trace2.get_property(ALGORITHM_MEMORY_QUBITS) == 0
        result = trace2.estimate(isa, max_error=float("inf"))
        assert result is not None
        assert result.properties[ALGORITHM_COMPUTE_QUBITS] == 3
        assert result.properties[ALGORITHM_MEMORY_QUBITS] == 0
        assert result.properties[LOGICAL_COMPUTE_QUBITS] == 12
        assert result.properties[LOGICAL_MEMORY_QUBITS] == 0
        _assert_estimation_result(trace2, result, isa)
    assert counter == 32


def test_application_enumeration():
    """Test that Application.q() enumerates the correct number of traces."""

    @dataclass(kw_only=True)
    class _Params:
        size: int = field(default=1, metadata={"domain": range(1, 4)})

    class TestApp(Application[_Params]):
        def get_trace(self, parameters: _Params) -> Trace:
            return Trace(parameters.size)

    app = TestApp()
    assert sum(1 for _ in TestApp.q().enumerate(app.context())) == 3
    assert sum(1 for _ in TestApp.q(size=1).enumerate(app.context())) == 1
    assert sum(1 for _ in TestApp.q(size=[4, 5]).enumerate(app.context())) == 2


def test_trace_enumeration():
    """Test trace query enumeration with PSSPC and LatticeSurgery transforms."""
    code = """
    {{
        use (a, b, c) = (Qubit(), Qubit(), Qubit());
        T(a);
        CCNOT(a, b, c);
        Rz(1.2345, a);
    }}
    """

    app = QSharpApplication(code)

    ctx = app.context()
    assert sum(1 for _ in QSharpApplication.q().enumerate(ctx)) == 1

    assert sum(1 for _ in PSSPC.q().enumerate(ctx)) == 32

    assert sum(1 for _ in LatticeSurgery.q().enumerate(ctx)) == 1

    q = PSSPC.q() * LatticeSurgery.q()
    assert sum(1 for _ in q.enumerate(ctx)) == 32


def test_error_composition_modes():
    """Test that union-bound and product error composition differ as expected."""
    # Ten T gates, each with error rate 0.1.  Under the union bound the total
    # error is the sum (1.0), while under product composition it is
    # 1 - (1 - 0.1)^10.
    trace = Trace(1)
    for _ in range(10):
        trace.add_operation(T, [0])

    graph = _ProvenanceGraph()
    isa = graph.make_isa(
        [
            graph.add_instruction(
                T, encoding=LOGICAL, time=1000, space=400, error_rate=0.1
            ),
        ]
    )

    union = trace.estimate(
        isa, max_error=float("inf"), composition=ErrorComposition.UnionBound
    )
    assert union is not None
    assert abs(union.error - 1.0) <= 1e-9
    assert union.error_composition == ErrorComposition.UnionBound

    product = trace.estimate(
        isa, max_error=float("inf"), composition=ErrorComposition.Product
    )
    assert product is not None
    assert abs(product.error - (1.0 - 0.9**10)) <= 1e-9
    assert product.error_composition == ErrorComposition.Product

    # The default composition is the union bound.
    default = trace.estimate(isa, max_error=float("inf"))
    assert default is not None
    assert abs(default.error - union.error) <= 1e-9


def test_psspc_repeated_rotations_match_unrolled_depth():
    model = PSSPC(num_ts_per_rotation=16, ccx_magic_states=False)
    for compact in (True, False):
        trace = Trace(2)
        body = trace.add_block(100) if compact else trace
        for _ in range(1 if compact else 100):
            body.add_operation(RZ, [0], [0.3])
            body.add_operation(CNOT, [0, 1])
            body.add_operation(RZ, [1], [0.3])
        layout = model.transform(trace)
        assert layout is not None
        assert layout.depth == 1816
        assert layout.resource_states[T] == 3200


def test_rotation_error_psspc():
    """Test that PSSPC base error stays below 1.0 for a single rotation gate."""
    # This test helps to bound the variables for the number of rotations in PSSPC

    # Create a trace with a single rotation gate and ensure that the base error
    # after PSSPC transformation is less than 1.
    trace = Trace(1)
    trace.add_operation(RZ, [0])

    for psspc in _enumerate_instances(PSSPC, ccx_magic_states=False):
        transformed = psspc.transform(trace)
        assert transformed is not None
        assert (
            transformed.base_error < 1.0
        ), f"Base error too high: {transformed.base_error} for {psspc.num_ts_per_rotation} T states per rotation"


def test_trace_iter_simple():
    """Test that iterating over a trace yields gates in execution order."""
    trace = Trace(2)
    trace.add_operation(1, [0])
    trace.add_operation(2, [1])

    gate_ids = [g.id for g in trace.flatten()]
    assert gate_ids == [1, 2]


def test_trace_iter_with_repeated_block():
    """Test that iterating over a trace repeats gates for repeated blocks."""
    trace = Trace(2)
    trace.add_operation(1, [0])
    block = trace.add_block(3)
    block.add_operation(2, [1])
    trace.add_operation(3, [0])

    gate_ids = [g.id for g in trace.flatten()]
    assert gate_ids == [1, 2, 2, 2, 3]


def test_trace_iter_nested_blocks():
    """Test that iterating over nested repeated blocks works correctly."""
    trace = Trace(3)
    trace.add_operation(1, [0])
    block = trace.add_block(2)
    block.add_operation(2, [1])
    inner = block.add_block(3)
    inner.add_operation(3, [2])
    trace.add_operation(4, [0])

    gate_ids = [g.id for g in trace.flatten()]
    assert gate_ids == [1, 2, 3, 3, 3, 2, 3, 3, 3, 4]


def test_trace_iter_gate_attributes():
    """Test that gate attributes are correctly exposed."""
    trace = Trace(1)
    trace.add_operation(42, [0, 1], [3.14])

    gates = list(trace.flatten())
    assert len(gates) == 1
    assert gates[0].id == 42
    assert gates[0].qubits == [0, 1]
    assert gates[0].params == [3.14]
