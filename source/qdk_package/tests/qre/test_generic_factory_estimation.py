# Copyright (c) Microsoft Corporation.
# Licensed under the MIT License.

from dataclasses import asdict

import pytest

from qdk.estimator import LogicalCounts
from qdk.qre import EstimationTable, estimate
from qdk.qre.application import QSharpApplication
from qdk.qre.instruction_ids import T
from qdk.qre.models import BlackBoxFactory, GateBased, SurfaceCode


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
    (slower,) = _estimate(BlackBoxFactory(space=100, time=10000, error_rate=1e-8))
    (noisier,) = _estimate(BlackBoxFactory(space=100, time=5000, error_rate=2e-8))

    assert larger.qubits - base.qubits == 100 * base.factories[T].copies
    assert slower.factories[T].copies > base.factories[T].copies
    assert noisier.error - base.error == pytest.approx(100 * 1e-8)
