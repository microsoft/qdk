# Copyright (c) Microsoft Corporation.
# Licensed under the MIT License.

import pytest

from qdk.qre import LOGICAL, PHYSICAL, Trace, estimate
from qdk.qre.application import TraceApplication
from qdk.qre.instruction_ids import LATTICE_SURGERY, MEMORY
from qdk.qre.models import GateBased, Majorana, OneCatLine, SurfaceCode, ThreeAux
from qdk.qre.property_keys import (
    DISTANCE,
    LOGICAL_MEMORY_QUBITS,
    PHYSICAL_COMPUTE_QUBITS,
    PHYSICAL_MEMORY_QUBITS,
)


@pytest.mark.parametrize("name", ["crossing_prefactor", "error_correction_threshold"])
def test_one_cat_line_rejects_unused_calibration(name):
    overrides = {name: 0.1}
    with pytest.raises(TypeError):
        OneCatLine(**overrides)

    ctx = Majorana().context()
    code = ThreeAux.q(distance=7, single_rail=False)
    with pytest.raises(TypeError):
        list(OneCatLine.q(source=code, **overrides).enumerate(ctx))


@pytest.mark.parametrize(
    "encoding, properties", [(PHYSICAL, {"distance": 7}), (LOGICAL, {})]
)
def test_one_cat_line_requires_logical_surgery_with_distance(encoding, properties):
    ctx = Majorana().context()
    node = ctx.add_instruction(
        LATTICE_SURGERY, encoding=encoding, arity=None, space=1, **properties
    )
    assert not ctx.make_isa(node).satisfies(OneCatLine.required_isa())


@pytest.mark.parametrize("physical_error", [1e-4, 1e-3])
def test_one_cat_line_uses_source_patch_costs(physical_error):
    arch = GateBased(error_rate=physical_error, gate_time=50, measurement_time=100)
    code = SurfaceCode.q(distance=5, code_cycle_override=200)
    (isa,) = OneCatLine.q(source=code).enumerate(arch.context())
    memory = isa[MEMORY]
    assert memory.encoding == LOGICAL
    assert memory.get_property(DISTANCE) == 5
    patch_error = 0.03 * (physical_error / 0.01) ** 3
    for stored in (1, 10):
        assert memory.expect_space(stored) == 2 * stored * 49
        assert memory.expect_time(stored) == 3 * 5 * 200
        assert memory.expect_error_rate(stored) == pytest.approx(
            6 * stored * patch_error, rel=1e-12, abs=0
        )


@pytest.mark.parametrize("use_graph", [False, True])
@pytest.mark.parametrize("distance", [7, 9])
@pytest.mark.parametrize("steps, rounds", [(1, 1), (2, 1), (3, 1), (4, 2)])
def test_one_cat_line_memory_accounting(use_graph, distance, steps, rounds):
    """A partial final memory round costs a full round but adds no runtime."""
    stored = 10
    trace = Trace(1)
    trace.memory_qubits = stored
    trace.add_block(steps).add_operation(LATTICE_SURGERY, [0])
    app = TraceApplication(trace)
    code = ThreeAux.q(distance=distance, single_rail=False)
    (result,) = estimate(
        app,
        Majorana(error_rate=1e-6, time=1000),
        code * OneCatLine.q(source=code),
        app.q(),
        use_graph=use_graph,
    )

    patch = 4 * distance**2 - 3
    idle_ns = 1000 * (4 * distance + 4)
    patch_error = 0.05 * (1e-6 / 0.0066) ** ((distance + 1) // 2)
    memory = result.source[MEMORY].instruction
    assert memory.get_property(DISTANCE) == distance
    assert memory.expect_time(stored) == 3 * idle_ns
    assert result.properties[LOGICAL_MEMORY_QUBITS] == stored
    assert result.properties[PHYSICAL_MEMORY_QUBITS] == 2 * stored * patch
    assert result.properties[PHYSICAL_COMPUTE_QUBITS] == patch
    assert result.qubits == (1 + 2 * stored) * patch
    assert result.runtime == steps * idle_ns
    memory_error = result.error - steps * patch_error
    assert memory_error == pytest.approx(
        rounds * 6 * stored * patch_error, rel=1e-12, abs=0
    )
