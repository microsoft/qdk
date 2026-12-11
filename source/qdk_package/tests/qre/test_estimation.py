# Copyright (c) Microsoft Corporation.
# Licensed under the MIT License.

import os
from types import SimpleNamespace
from typing import Generator, cast

import pytest


from qdk.estimator import LogicalCounts
from qdk.qre import (
    ISA,
    LOGICAL,
    ISAContext,
    ISAQuery,
    LatticeSurgery,
    PSSPC,
    Trace,
    estimate,
)
from qdk.qre._estimation import _EstimationCollection, _zero_results_warning_message
from qdk.qre.instruction_ids import CCX, MEAS_Z, T
from qdk.qre.application import QSharpApplication, TraceApplication
from qdk.qre.models import (
    SurfaceCode,
    GateBased,
    GSJ24Factory,
    RoundBasedFactory,
    TwoDimensionalYokedSurfaceCode,
)

from .conftest import ExampleFactory


def _adder_frontier(use_graph: bool) -> list[tuple[int, int, float]]:
    # 9 Toffolis (36 T states), few enough that a raw 1e-4 physical T gate
    # fits the error budget on its own.
    trace = Trace(30)
    trace.add_block(9).add_operation(CCX, [0, 1, 2])
    trace.add_block(9).add_operation(MEAS_Z, [0])
    results = estimate(
        TraceApplication(trace),
        GateBased(error_rate=1e-4, gate_time=100, measurement_time=500),
        SurfaceCode.q() * RoundBasedFactory.q(use_cache=False),
        max_error=0.01,
        use_graph=use_graph,
    )
    return sorted((r.qubits, r.runtime, r.factories[T].error_rate) for r in results)


def test_graph_estimation_never_consumes_physical_t():
    """The graph search must respect the encoding of instruction constraints."""
    frontier = _adder_frontier(use_graph=True)
    assert all(error != pytest.approx(1e-4) for _, _, error in frontier)
    assert frontier == _adder_frontier(use_graph=False)


@pytest.mark.parametrize("post_process", [False, True])
@pytest.mark.parametrize("output_error", [0.0, 0.1])
def test_graph_estimation_only_uses_query_outputs(post_process, output_error, capsys):
    class OutputQuery(ISAQuery):
        def enumerate(self, ctx: ISAContext) -> Generator[ISA, None, None]:
            intermediate = ctx.make_isa(
                ctx.add_instruction(T, encoding=LOGICAL, space=1, time=1)
            )
            yield ctx.make_isa(
                ctx.add_instruction(
                    T,
                    encoding=LOGICAL,
                    space=5,
                    time=10,
                    error_rate=output_error,
                    source=[intermediate[T]],
                )
            )

    trace = Trace(1)
    trace.add_operation(T, [0])
    frontiers = []
    for use_graph in [False, True]:
        results = estimate(
            TraceApplication(trace),
            GateBased(gate_time=50, measurement_time=100),
            OutputQuery(),
            TraceApplication.q(),
            use_graph=use_graph,
            post_process=post_process,
            max_error=0.01,
        )
        frontiers.append([(r.qubits, r.runtime) for r in results])
        if output_error:
            assert "minimum error" in capsys.readouterr().out
    assert frontiers == ([[], []] if output_error else [[(5, 10)], [(5, 10)]])


@pytest.mark.parametrize("use_graph", [False, True])
@pytest.mark.parametrize("has_isa", [False, True])
def test_estimation_distinguishes_empty_query_and_empty_isa(use_graph, has_isa):
    class EmptyQuery(ISAQuery):
        def enumerate(self, ctx: ISAContext) -> Generator[ISA, None, None]:
            if has_isa:
                yield ctx.make_isa()

    results = estimate(
        TraceApplication(Trace(0)),
        GateBased(gate_time=50, measurement_time=100),
        EmptyQuery(),
        TraceApplication.q(),
        use_graph=use_graph,
    )
    assert len(results) == int(has_isa)


@pytest.mark.parametrize("use_graph", [False, True])
def test_estimation_distills_the_explicit_cultivated_source(use_graph):
    trace = Trace(30)
    trace.add_block(9).add_operation(CCX, [0, 1, 2])
    trace.add_block(9).add_operation(MEAS_Z, [0])
    results = estimate(
        TraceApplication(trace),
        GateBased(error_rate=1e-3, gate_time=50, measurement_time=100),
        SurfaceCode.q() * RoundBasedFactory.q(source=GSJ24Factory.q(), use_cache=False),
        max_error=0.01,
        use_graph=use_graph,
    )
    assert len(results) > 0
    for result in results:
        source = result.source
        factory = source[T]
        assert isinstance(factory.transform, RoundBasedFactory)
        assert isinstance(factory[T].transform, GSJ24Factory)


def test_zero_results_warning_suggests_expanding_isa_search_space():
    collection = cast(
        _EstimationCollection,
        SimpleNamespace(
            total_jobs=6,
            successful_estimates=0,
            maximum_error_exceeded=6,
            minimum_error_for_success=0.125,
            missing_instruction_ids=[],
            errors=[],
        ),
    )
    warning = _zero_results_warning_message(
        collection,
        num_traces=2,
        num_isas=3,
    )

    assert "minimum error" in warning
    assert "0.125" in warning
    assert "max_error were greater than this value" in warning
    assert "No compatible trace/ISA candidates" not in warning


def test_zero_results_warning_reports_missing_instruction_ids():
    collection = cast(
        _EstimationCollection,
        SimpleNamespace(
            total_jobs=0,
            successful_estimates=0,
            maximum_error_exceeded=0,
            minimum_error_for_success=None,
            missing_instruction_ids=[T],
            errors=[],
        ),
    )
    warning = _zero_results_warning_message(
        collection,
        num_traces=1,
        num_isas=2,
    )

    assert f"T ({T})" in warning
    assert "trace transforms or ISA transforms" in warning


def test_estimation_max_error():
    """Test that estimation results respect the max_error constraint."""
    app = QSharpApplication(LogicalCounts({"numQubits": 100, "measurementCount": 100}))
    arch = GateBased(gate_time=50, measurement_time=100)

    for max_error in [1e-1, 1e-2, 1e-3, 1e-4]:
        results = estimate(
            app,
            arch,
            SurfaceCode.q() * ExampleFactory.q(),
            PSSPC.q() * LatticeSurgery.q(),
            max_error=max_error,
        )

        assert len(results) == 1
        assert next(iter(results)).error <= max_error


@pytest.mark.skipif(
    "SLOW_TESTS" not in os.environ,
    reason="turn on slow tests by setting SLOW_TESTS=1 in the environment",
)
@pytest.mark.parametrize(
    "post_process, use_graph",
    [
        (False, False),
        (True, False),
        (False, True),
        (True, True),
    ],
)
def test_estimation_methods(post_process, use_graph):
    """Test all combinations of post_process and use_graph estimation paths."""
    counts = LogicalCounts(
        {
            "numQubits": 1000,
            "tCount": 1_500_000,
            "rotationCount": 0,
            "rotationDepth": 0,
            "cczCount": 1_000_000_000,
            "ccixCount": 0,
            "measurementCount": 25_000_000,
            "numComputeQubits": 200,
            "readFromMemoryCount": 30_000_000,
            "writeToMemoryCount": 30_000_000,
        }
    )

    trace_query = PSSPC.q() * LatticeSurgery.q(slow_down_factor=[1.0, 2.0])
    isa_query = (
        SurfaceCode.q()
        * RoundBasedFactory.q()
        * TwoDimensionalYokedSurfaceCode.q(source=SurfaceCode.q())
    )

    app = QSharpApplication(counts)
    arch = GateBased(gate_time=50, measurement_time=100)

    results = estimate(
        app,
        arch,
        isa_query,
        trace_query,
        max_error=1 / 3,
        post_process=post_process,
        use_graph=use_graph,
    )
    results.add_factory_summary_column()

    assert [(result.qubits, result.runtime) for result in results] == [
        (238707, 23997050000000),
        (240407, 11998525000000),
    ]

    print()
    print(results.stats)
