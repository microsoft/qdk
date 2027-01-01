# Copyright (c) Microsoft Corporation.
# Licensed under the MIT License.

from dataclasses import asdict

import pytest

from qdk.estimator import LogicalCounts
from qdk.qre import EstimationTable, estimate
from qdk.qre.application import QSharpApplication
from qdk.qre.instruction_ids import T
from qdk.qre.models import BlackBoxFactory, GateBased, SurfaceCode
from qdk.qre.property_keys import PHYSICAL_FACTORY_QUBITS


def _estimate(
    factory: BlackBoxFactory | None, *, use_graph: bool = True
) -> EstimationTable:
    query = SurfaceCode.q(distance=7)
    if factory is not None:
        query = query * BlackBoxFactory.q(**asdict(factory))
    # The physical T gate fits the error budget but cannot supply logical T states.
    return estimate(
        QSharpApplication(LogicalCounts({"numQubits": 10, "tCount": 100})),
        GateBased(gate_time=50, measurement_time=100),
        query,
        max_error=0.1,
        use_graph=use_graph,
    )


def test_physical_t_cannot_replace_missing_factory():
    assert not _estimate(None)


def test_black_box_factory_matches_direct_estimation():
    factory = BlackBoxFactory(space=100, time=5000, error_rate=1e-8)
    (graph,) = _estimate(factory)
    (direct,) = _estimate(factory, use_graph=False)
    assert graph.source[T].transform == direct.source[T].transform == factory
    assert (graph.qubits, graph.runtime, graph.error) == (
        direct.qubits,
        direct.runtime,
        direct.error,
    )


def test_black_box_factory_costs():
    (base,) = _estimate(BlackBoxFactory(space=100, time=5000, error_rate=1e-8))
    (larger,) = _estimate(BlackBoxFactory(space=200, time=5000, error_rate=1e-8))
    (noisier,) = _estimate(BlackBoxFactory(space=100, time=5000, error_rate=2e-8))

    assert larger.qubits - base.qubits == 100 * base.factories[T].copies
    assert noisier.error - base.error == pytest.approx(100 * 1e-8)


@pytest.mark.parametrize("use_graph", [True, False])
@pytest.mark.parametrize(
    "latency, runs, copies", [(4900, 50, 2), (4901, 49, 3), (245000, 1, 100)]
)
def test_factory_production_boundary(use_graph, latency, runs, copies):
    # At 4900 ns, two copies produce exactly 100 states. One ns more costs a third.
    factory = BlackBoxFactory(space=100, time=latency, error_rate=1e-8)
    (result,) = _estimate(factory, use_graph=use_graph)
    production = result.factories[T]
    assert result.runtime == 245000
    assert production.states == 100
    assert production.runs == runs
    assert production.copies == copies
    assert result.properties[PHYSICAL_FACTORY_QUBITS] == copies * factory.space


@pytest.mark.parametrize("use_graph", [True, False])
@pytest.mark.parametrize(
    "latency, error_rate, reason",
    [
        (245001, 1e-8, "exceeds algorithm runtime"),
        (5000, 0.002, "exceeded the application's error budget"),
    ],
)
def test_infeasible_factory_is_not_replaced(
    use_graph, latency, error_rate, reason, capsys
):
    factory = BlackBoxFactory(space=100, time=latency, error_rate=error_rate)
    assert not _estimate(factory, use_graph=use_graph)
    assert reason in capsys.readouterr().out


def test_factory_rejects_error_rate_too_large_for_float():
    with pytest.raises(ValueError, match="error_rate"):
        BlackBoxFactory(space=100, time=5000, error_rate=10**1000)
