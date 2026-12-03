# Copyright (c) Microsoft Corporation.
# Licensed under the MIT License.

"""Formal and differential checks for the Majorana device scheduler and layout.

Part 1 uses Z3 to prove the layout and routing rules for every device size
(rows >= 1, cols >= 1), not just sampled ones. Part 2 runs seeded Hypothesis
tests that compare the production scheduler, the virtual-gate decomposition,
and QIR tracing against small declarative reference models, and (when the npm
package has been built) feeds the scheduler's output through the TypeScript
widget to check the two halves agree end to end. Example counts follow the
suite's ``HYPOTHESIS_PROFILE`` setting (``fast`` by default; ``thorough`` for
1,000-example sweeps).

The reference geometry below restates the constants and routing rules of
`source/npm/qsharp/ux/majorana/layout.ts` and `operations.ts`; the
cross-language tests check that the TypeScript code matches it exactly.
"""

import importlib
import json
import shutil
import subprocess
import sys
import types
from collections import Counter
from pathlib import Path

import pytest

z3 = pytest.importorskip("z3")
from hypothesis import HealthCheck, example, given, seed, settings
from hypothesis import strategies as st


def _native_stand_in(attr):
    if attr.startswith("__"):
        raise AttributeError(attr)
    return type(attr, (), {})


def _load_majorana():
    try:
        return importlib.import_module("qdk._device._majorana")
    except ImportError:
        # Without an installed qdk wheel (and its compiled qdk._native), load
        # the pure-Python module from source, skipping the package __init__
        # files and standing in for the native types they import.
        source = Path(__file__).resolve().parents[1] / "qdk"
        for name in [n for n in sys.modules if n == "qdk" or n.startswith("qdk.")]:
            del sys.modules[name]
        for name, path in (("qdk", source), ("qdk._device", source / "_device")):
            package = types.ModuleType(name)
            package.__path__ = [str(path)]
            sys.modules[name] = package
        native = types.ModuleType("qdk._native")
        native.__file__ = str(source / "_native.pyi")
        native.__getattr__ = _native_stand_in
        sys.modules["qdk._native"] = native
        return importlib.import_module("qdk._device._majorana")


majorana = _load_majorana()
from pyqir import Context, Module, Opcode

SEED = 20261203
_COMMON_SETTINGS = {
    "deadline": None,
    "database": None,
    "print_blob": True,
    "suppress_health_check": [HealthCheck.too_slow, HealthCheck.data_too_large],
}


def _profile_examples() -> int:
    return settings().max_examples


# ---------------------------------------------------------------------------
# Reference geometry (layout.ts MAJORANA_GEOMETRY and operations.ts routing).
# ---------------------------------------------------------------------------

MARGIN = 24
TETRON_W, TETRON_H = 200, 72
COL_PITCH, ROW_PITCH = 380, 212
BOX_W, BOX_H = 176, 112
BLOCK, GAP = 42, 34
CONN_W, CONN_H = 14, 40  # MZM connectors
VCONN_W, VCONN_H = 42, 14  # vertical connectors

AX, AY = TETRON_W // 2, TETRON_H // 2  # MZM anchor offset from tetron center
OUT = AX + GAP + BLOCK // 2  # x of a loop routed around a tetron's side
ISL = ROW_PITCH // 2  # island offset below its upper tetron's center
EXTENT = GAP + BLOCK
ANCHORS = {1: (-AX, -AY), 2: (AX, -AY), 3: (-AX, AY), 4: (AX, AY)}


def _if(cond, a, b):
    return z3.If(cond, a, b) if z3.is_expr(cond) else (a if cond else b)


def center_x(c):
    return MARGIN + EXTENT + AX + c * COL_PITCH


def center_y(r):
    return MARGIN + AY + r * ROW_PITCH


def island_rows(rows, rule="fixed"):
    """Rows of linear islands. Before 17031ffd70 a single-row device had none."""
    if rule == "pre-17031ffd70":
        return rows - 1
    return _if(rows == 1, 1, rows - 1)


def has_lower_stack_connector(rows, r, rule="fixed"):
    # 17031ffd70 drew both stack connectors for every island, even with no
    # tetron below it.
    return True if rule == "17031ffd70" else r + 1 < rows


def view_width(cols):
    return 2 * MARGIN + 2 * EXTENT + TETRON_W + (cols - 1) * COL_PITCH


def tetrons_view_height(rows, rule="fixed"):
    multi_row = 2 * MARGIN + TETRON_H + (rows - 1) * ROW_PITCH
    if rule == "pre-17031ffd70":
        return multi_row
    if rule == "17031ffd70":
        return _if(rows == 1, 2 * MARGIN + TETRON_H + ISL, multi_row)
    # A single row ends with the islands below it, with the same margin below
    # their blocks as above the top row's blocks.
    return _if(rows == 1, 2 * MARGIN + AY + ISL, multi_row)


def qubits_view_height(rows, rule="fixed"):
    if rule == "fixed":
        return 2 * MARGIN + TETRON_H + (rows - 1) * ROW_PITCH
    return tetrons_view_height(rows, rule)


def _endpoint_rects(name, ax, ay, d):
    return [
        (
            f"{name}-connector",
            "mzm-connector",
            (ax + d * GAP // 2 - CONN_W // 2, ay - CONN_H // 2, CONN_W, CONN_H),
        ),
        (
            f"{name}-block",
            "block",
            (ax + d * (GAP + BLOCK // 2) - BLOCK // 2, ay - BLOCK // 2, BLOCK, BLOCK),
        ),
    ]


def _side(d):
    return "left" if d < 0 else "right"


# Rectangles relative to a tetron's center.
TETRON_RECTS = [
    rect
    for m, (ax, ay) in ANCHORS.items()
    for rect in _endpoint_rects(f"m{m}", ax, ay, -1 if ax < 0 else 1)
] + [
    (
        f"{_side(d)}-vertical-connector",
        "vertical-connector",
        (d * OUT - VCONN_W // 2, -VCONN_H // 2, VCONN_W, VCONN_H),
    )
    for d in (-1, 1)
]

# Rectangles relative to an island's center; "lower" ones need a tetron below.
ISLAND_RECTS = [
    rect for d in (-1, 1) for rect in _endpoint_rects(_side(d), d * AX, 0, d)
] + [
    (
        f"{_side(d)}-{pos}-vertical-connector",
        "vertical-connector",
        (d * OUT - VCONN_W // 2, s * AY - VCONN_H // 2, VCONN_W, VCONN_H),
    )
    for d in (-1, 1)
    for pos, s in (("upper", -1), ("lower", 1))
]

# Rectangles relative to the left tetron of a horizontal adjacency edge.
EDGE_RECTS = [
    (
        f"{pos}-connector",
        "mzm-connector",
        (COL_PITCH // 2 - CONN_W // 2, s * AY - CONN_H // 2, CONN_W, CONN_H),
    )
    for pos, s in (("upper", -1), ("lower", 1))
]

# Loop vertices relative to the (first) target's center, closing on the start.
# Single loops run between the operation's two MZMs through the tetron, then
# around the outside (Mx) or out and back along the island below (-lw) or
# above (-up). Joint loops join both tetrons' MZM paths via the routing column
# (vertical) or the channel midway between the tetrons (horizontal).
_Z_LW = [
    (-AX, AY),
    (AX, AY),
    (OUT, AY),
    (OUT, ISL),
    (AX, ISL),
    (-AX, ISL),
    (-OUT, ISL),
    (-OUT, AY),
    (-AX, AY),
]
_Y_LW = [
    (-AX, -AY),
    (0, -AY),
    (0, AY),
    (AX, AY),
    (OUT, AY),
    (OUT, ISL),
    (AX, ISL),
    (-AX, ISL),
    (-OUT, ISL),
    (-OUT, -AY),
    (-AX, -AY),
]
_Z_UP = [
    (-AX, -AY),
    (AX, -AY),
    (OUT, -AY),
    (OUT, -ISL),
    (AX, -ISL),
    (-AX, -ISL),
    (-OUT, -ISL),
    (-OUT, -AY),
    (-AX, -AY),
]
_Y_UP = [
    (-AX, -AY),
    (0, -AY),
    (0, AY),
    (AX, AY),
    (OUT, AY),
    (OUT, -ISL),
    (AX, -ISL),
    (-AX, -ISL),
    (-OUT, -ISL),
    (-OUT, -AY),
    (-AX, -AY),
]
_P, _C, _M = ROW_PITCH, COL_PITCH, COL_PITCH // 2
LOOPS = {
    "Mx": [(AX, -AY), (0, -AY), (0, AY), (AX, AY), (OUT, AY), (OUT, -AY), (AX, -AY)],
    "My-lw": _Y_LW,
    "Mz-lw": _Z_LW,
    "T-lw": _Z_LW,
    "My-up": _Y_UP,
    "Mz-up": _Z_UP,
    "T-up": _Z_UP,
    "Mxx": [
        (AX, -AY),
        (0, -AY),
        (0, AY),
        (AX, AY),
        (_M, AY),
        (_C - AX, AY),
        (_C, AY),
        (_C, -AY),
        (_C - AX, -AY),
        (_M, -AY),
        (AX, -AY),
    ],
    "Mzz": [
        (-AX, AY),
        (AX, AY),
        (OUT, AY),
        (OUT, _P - AY),
        (AX, _P - AY),
        (-AX, _P - AY),
        (-OUT, _P - AY),
        (-OUT, AY),
        (-AX, AY),
    ],
    "Mzy": [
        (-AX, AY),
        (AX, AY),
        (OUT, AY),
        (OUT, _P - AY),
        (AX, _P - AY),
        (0, _P - AY),
        (0, _P + AY),
        (-AX, _P + AY),
        (-OUT, _P + AY),
        (-OUT, AY),
        (-AX, AY),
    ],
    "Myy": [
        (-AX, -AY),
        (0, -AY),
        (0, AY),
        (AX, AY),
        (OUT, AY),
        (OUT, _P + AY),
        (AX, _P + AY),
        (0, _P + AY),
        (0, _P - AY),
        (-AX, _P - AY),
        (-OUT, _P - AY),
        (-OUT, -AY),
        (-AX, -AY),
    ],
    "Myz": [
        (-AX, -AY),
        (0, -AY),
        (0, AY),
        (AX, AY),
        (OUT, AY),
        (OUT, _P - AY),
        (AX, _P - AY),
        (-AX, _P - AY),
        (-OUT, _P - AY),
        (-OUT, -AY),
        (-AX, -AY),
    ],
}
# MZM pairs from types.ts SINGLE_OPERATIONS / JOINT_OPERATIONS.
SINGLE_MZMS = {
    "Mx": (2, 4),
    "My-up": (1, 4),
    "My-lw": (1, 4),
    "Mz-up": (1, 2),
    "Mz-lw": (3, 4),
    "T-up": (1, 2),
    "T-lw": (3, 4),
}
JOINT_MZMS = {
    "Mzz": ((3, 4), (1, 2)),
    "Mzy": ((3, 4), (2, 3)),
    "Myy": ((1, 4), (1, 4)),
    "Myz": ((1, 4), (1, 2)),
    "Mxx": ((2, 4), (1, 3)),
}
OP_NAMES = list(LOOPS)
SINGLE_OPS = list(SINGLE_MZMS)
JOINT_OPS = list(JOINT_MZMS)


def op_cells(name, r, c):
    if name == "Mxx":
        return [(r, c), (r, c + 1)]
    if name in JOINT_MZMS:
        return [(r, c), (r + 1, c)]
    return [(r, c)]


def op_island(name, r, c):
    """The linear island (row, column) an operation borrows, if any."""
    if name.endswith("-lw"):
        return (r, c)
    if name.endswith("-up"):
        return (r - 1, c)
    return None


def op_is_valid(name, r, c, rows, cols, rule="fixed"):
    cells_ok = [
        (
            z3.And(0 <= rr, rr < rows, 0 <= cc, cc < cols)
            if z3.is_expr(rows)
            else (0 <= rr < rows and 0 <= cc < cols)
        )
        for rr, cc in op_cells(name, r, c)
    ]
    island = op_island(name, r, c)
    if island is not None:
        ir, ic = island
        cond = (0 <= ir) if not z3.is_expr(rows) else (ir >= 0)
        rows_of_islands = island_rows(rows, rule)
        cells_ok.append(
            z3.And(cond, ir < rows_of_islands)
            if z3.is_expr(rows)
            else (cond and ir < rows_of_islands)
        )
    return z3.And(*cells_ok) if z3.is_expr(rows) else all(cells_ok)


def loop_points(name, r, c):
    return [(x + center_x(c), y + center_y(r)) for x, y in LOOPS[name]]


def reference_layout(rows, cols):
    """Every element of a rows x cols layout, keyed like layout.ts."""
    obstacles = []
    tetrons = {}
    for r in range(rows):
        for c in range(cols):
            q = r * cols + c
            x, y = center_x(c), center_y(r)
            tetrons[q] = {
                "center": (x, y),
                "anchors": {m: (x + ax, y + ay) for m, (ax, ay) in ANCHORS.items()},
            }
            obstacles += [
                (f"q{q}-{name}", kind, (x + rx, y + ry, w, h))
                for name, kind, (rx, ry, w, h) in TETRON_RECTS
            ]
    islands = {}
    for r in range(island_rows(rows)):
        for c in range(cols):
            iid = f"island-r{r}-c{c}"
            x, y = center_x(c), center_y(r) + ISL
            lower = (r + 1) * cols + c if r + 1 < rows else None
            islands[iid] = {
                "upper": r * cols + c,
                "lower": lower,
                "start": (x - AX, y),
                "end": (x + AX, y),
            }
            obstacles += [
                (f"{iid}-{name}", kind, (x + rx, y + ry, w, h))
                for name, kind, (rx, ry, w, h) in ISLAND_RECTS
                if "lower" not in name or has_lower_stack_connector(rows, r)
            ]
    edges = {}
    for r in range(rows):
        for c in range(cols):
            q, x, y = r * cols + c, center_x(c), center_y(r)
            if c + 1 < cols:
                eid = f"horizontal-q{q}-q{q + 1}"
                edges[eid] = ((x + BOX_W // 2, y), (x + COL_PITCH - BOX_W // 2, y))
                obstacles += [
                    (f"{eid}-{name}", kind, (x + rx, y + ry, w, h))
                    for name, kind, (rx, ry, w, h) in EDGE_RECTS
                ]
            if r + 1 < rows:
                eid = f"vertical-q{q}-q{q + cols}"
                edges[eid] = ((x, y + BOX_H // 2), (x, y + ROW_PITCH - BOX_H // 2))
    return {
        "viewBox": [0, 0, view_width(cols), tetrons_view_height(rows)],
        "qubitsViewBox": [0, 0, view_width(cols), qubits_view_height(rows)],
        "tetrons": tetrons,
        "islands": islands,
        "edges": edges,
        "obstacles": sorted(obstacles),
    }


def valid_operations(rows, cols):
    """Every operation the widget can draw on a rows x cols device."""
    ops = []
    for r in range(rows):
        for c in range(cols):
            q = r * cols + c
            for name in OP_NAMES:
                if op_is_valid(name, r, c, rows, cols):
                    second = q + 1 if name == "Mxx" else q + cols
                    ops.append((name, [q] if name in SINGLE_MZMS else [q, second]))
    return ops


# ---------------------------------------------------------------------------
# Part 1: Z3 proofs over every device size.
# ---------------------------------------------------------------------------


def _check(claim, *assumptions):
    """Returns None when `claim` follows from `assumptions`, else a counterexample."""
    solver = z3.Solver()
    solver.add(*assumptions)
    solver.add(z3.Not(claim))
    result = solver.check()
    assert result != z3.unknown, f"Z3 could not decide {claim}"
    if result == z3.unsat:
        return None
    model = solver.model()
    return {str(d): model[d].as_long() for d in model.decls()}


def _prove(claim, *assumptions):
    counterexample = _check(claim, *assumptions)
    assert counterexample is None, f"counterexample: {counterexample}"


rows, cols, r, c, r2, c2 = z3.Ints("rows cols r c r2 c2")
DEVICE = [rows >= 1, cols >= 1]
CELL = [0 <= r, r < rows, 0 <= c, c < cols]


def _bottom_row_rewrite(rule):
    # schedule_tetrons moves lower-island operations on the bottom row up.
    if rule == "pre-17031ffd70":
        return r == rows - 1
    return z3.And(rows > 1, r == rows - 1)


@pytest.mark.parametrize("rule", ["fixed", "17031ffd70"])
def test_z3_every_native_single_qubit_event_has_an_island(rule):
    upper = _bottom_row_rewrite(rule)
    island_row = z3.If(upper, r - 1, r)
    island_index = island_row * cols + c
    _prove(
        z3.And(0 <= island_index, island_index < cols * island_rows(rows, rule)),
        *DEVICE,
        *CELL,
    )


def test_z3_single_row_devices_lacked_islands_before_17031ffd70():
    rule = "pre-17031ffd70"
    island_row = z3.If(_bottom_row_rewrite(rule), r - 1, r)
    island_index = island_row * cols + c
    counterexample = _check(
        z3.And(0 <= island_index, island_index < cols * island_rows(rows, rule)),
        *DEVICE,
        *CELL,
    )
    assert counterexample is not None and counterexample["rows"] == 1


@pytest.mark.parametrize("rule", ["fixed", "17031ffd70"])
def test_z3_island_stack_connectors_attach_to_existing_tetrons(rule):
    island = [0 <= r, r < island_rows(rows, rule), 0 <= c, c < cols]
    _prove(r < rows, *DEVICE, *island)  # an upper tetron always exists
    counterexample = _check(
        has_lower_stack_connector(rows, r, rule) == (r + 1 < rows), *DEVICE, *island
    )
    if rule == "fixed":
        assert counterexample is None, counterexample
    else:
        assert counterexample is not None and counterexample["rows"] == 1


def _inside(x0, y0, x1, y1, height):
    return z3.And(0 <= x0, x1 <= view_width(cols), 0 <= y0, y1 <= height)


def _tetrons_view_elements(rule):
    """(rectangle, domain) for every element family drawn in Tetrons view."""
    x, y = center_x(c), center_y(r)
    items = [
        ((x + rx, y + ry, x + rx + w, y + ry + h), CELL)
        for _, _, (rx, ry, w, h) in TETRON_RECTS
    ]
    items.append(((x - AX, y - AY, x + AX, y + AY), CELL))  # rails, bridge, MZMs
    island = [0 <= r, r < island_rows(rows, rule), 0 <= c, c < cols]
    iy = y + ISL
    items.append(((x - AX, iy, x + AX, iy), island))
    for name, _, (rx, ry, w, h) in ISLAND_RECTS:
        domain = island + (
            [has_lower_stack_connector(rows, r, rule)] if "lower" in name else []
        )
        items.append(((x + rx, iy + ry, x + rx + w, iy + ry + h), domain))
    edge = CELL + [c + 1 < cols]
    items += [
        ((x + rx, y + ry, x + rx + w, y + ry + h), edge)
        for _, _, (rx, ry, w, h) in EDGE_RECTS
    ]
    for name in OP_NAMES:
        xs, ys = zip(*LOOPS[name])
        box = (x + min(xs), y + min(ys), x + max(xs), y + max(ys))
        items.append((box, [op_is_valid(name, r, c, rows, cols, rule)]))
    return items


@pytest.mark.parametrize("rule", ["fixed", "17031ffd70"])
def test_z3_tetrons_view_contains_every_element(rule):
    height = tetrons_view_height(rows, rule)
    failures = []
    for (x0, y0, x1, y1), domain in _tetrons_view_elements(rule):
        counterexample = _check(_inside(x0, y0, x1, y1, height), *DEVICE, *domain)
        if counterexample:
            failures.append(((x0, y0, x1, y1), counterexample))
    assert not failures, failures


def _bottom_margin_matches_top(rule, view):
    """The space below the lowest element equals the space above the highest."""
    if view == "Qubits":
        top = center_y(0) - BOX_H // 2
        bottom = center_y(rows - 1) + BOX_H // 2
        return qubits_view_height(rows, rule) - bottom == top
    top = center_y(0) - AY - BLOCK // 2
    tetron_bottom = center_y(rows - 1) + AY + BLOCK // 2
    island_y = center_y(island_rows(rows, rule) - 1) + ISL
    island_bottom = island_y + z3.If(
        has_lower_stack_connector(rows, island_rows(rows, rule) - 1, rule),
        AY + VCONN_H // 2,
        BLOCK // 2,
    )
    bottom = z3.If(island_bottom > tetron_bottom, island_bottom, tetron_bottom)
    return tetrons_view_height(rows, rule) - bottom == top


@pytest.mark.parametrize("view", ["Tetrons", "Qubits"])
def test_z3_views_have_no_empty_band_below_the_device(view):
    _prove(_bottom_margin_matches_top("fixed", view), *DEVICE)
    counterexample = _check(_bottom_margin_matches_top("17031ffd70", view), *DEVICE)
    assert counterexample is not None and counterexample["rows"] == 1


def test_z3_qubits_view_contains_every_element():
    height = qubits_view_height(rows)
    x, y = center_x(c), center_y(r)
    _prove(
        _inside(x - BOX_W // 2, y - BOX_H // 2, x + BOX_W // 2, y + BOX_H // 2, height),
        *DEVICE,
        *CELL,
    )
    _prove(
        _inside(x + BOX_W // 2, y, x + COL_PITCH - BOX_W // 2, y, height),
        *DEVICE,
        *CELL,
        c + 1 < cols,
    )
    _prove(
        _inside(x, y + BOX_H // 2, x, y + ROW_PITCH - BOX_H // 2, height),
        *DEVICE,
        *CELL,
        r + 1 < rows,
    )


def _touch(first, second):
    (ax0, ay0, ax1, ay1), (bx0, by0, bx1, by1) = first, second
    return z3.And(ax0 <= bx1, bx0 <= ax1, ay0 <= by1, by0 <= ay1)


def _loop_boxes(name, row, col):
    cx, cy = center_x(col), center_y(row)
    pts = LOOPS[name]
    return [
        (cx + min(x0, x1), cy + min(y0, y1), cx + max(x0, x1), cy + max(y0, y1))
        for (x0, y0), (x1, y1) in zip(pts, pts[1:])
    ]


def _loops_touch(first, second):
    return z3.Or(
        *[
            _touch(s, t)
            for s in _loop_boxes(first, r, c)
            for t in _loop_boxes(second, r2, c2)
        ]
    )


def _shared_qubit(first, second):
    return z3.Or(
        *[
            z3.And(a == b, x == y)
            for a, x in op_cells(first, r, c)
            for b, y in op_cells(second, r2, c2)
        ]
    )


def _shared_island(first, second):
    a, b = op_island(first, r, c), op_island(second, r2, c2)
    return (
        z3.BoolVal(False)
        if a is None or b is None
        else z3.And(a[0] == b[0], a[1] == b[1])
    )


PAIRS = [(a, b) for i, a in enumerate(OP_NAMES) for b in OP_NAMES[i:]]


def test_z3_operations_that_may_share_a_step_never_touch():
    for first, second in PAIRS:
        valid = [
            *DEVICE,
            op_is_valid(first, r, c, rows, cols),
            op_is_valid(second, r2, c2, rows, cols),
        ]
        may_share = z3.And(
            z3.Not(_shared_qubit(first, second)), z3.Not(_shared_island(first, second))
        )
        _prove(z3.Not(_loops_touch(first, second)), *valid, may_share)
        # A shared island always collides, so the scheduler must keep it exclusive.
        _prove(_loops_touch(first, second), *valid, _shared_island(first, second))


def test_z3_qubit_exclusivity_is_a_scheduling_rule_not_a_geometric_one():
    # Upper and lower routes on one tetron do not touch, so only the
    # scheduler's one-operation-per-qubit rule keeps them apart.
    valid = [
        *DEVICE,
        op_is_valid("Mz-up", r, c, rows, cols),
        op_is_valid("Mz-lw", r2, c2, rows, cols),
    ]
    counterexample = _check(_loops_touch("Mz-up", "Mz-lw"), *valid, r == r2, c == c2)
    assert counterexample is not None and counterexample["rows"] >= 3


# ---------------------------------------------------------------------------
# Part 2: declarative reference models and seeded differential tests.
# ---------------------------------------------------------------------------

PAULIS = {"X", "Y", "Z"}
NATIVE_SINGLES = {
    "Mx": "Mx",
    "My": "My-lw",
    "M": "Mz-lw",
    "Mresetz": "Mz-lw",
    "Reset": "Mz-lw",
    "T": "T-lw",
    "Tadj": "T-lw",
}
NATIVE_JOINTS = {
    "Mxx": "horizontal",
    "Mzz": "vertical",
    "Myy": "vertical",
    "Myz": "vertical",
    "Mzy": "vertical",
}
# Repeating a measurement in the same basis is idempotent; repeating a T is not.
IDEMPOTENT = {"Mx", "My", "Mz"}
BRANCHES = {
    "pauli",
    "dedupe",
    "repeated-t",
    "joint-reordered",
    "new-step",
    "earlier-step",
    "bottom-row-up",
    "single-row-lower",
    "lower-pushed-back",
    "upper-pushed-back",
    "lower-falls-back-to-upper",
    "lower-appended-after-upper-blocked",
}


def reference_convert(name, targets):
    if name in NATIVE_SINGLES:
        return NATIVE_SINGLES[name], [targets[0]]
    first, second = targets
    if first > second:
        first, second = second, first
        name = {"Myz": "Mzy", "Mzy": "Myz"}.get(name, name)
    return name, [first, second]


def reference_schedule(layout, trace, branches=None):
    """Places each operation in the earliest step after the last step that uses
    any of its qubits, where its linear island is free. A lower-island
    operation blocked through the last step uses its upper island if that is
    free earlier; otherwise it starts a new step. Repeating the previous
    measurement on a qubit in the same basis is dropped."""
    rows, cols = layout
    hit = branches.update if branches is not None else (lambda _: None)
    steps = []

    def island(op):
        name, targets = op
        return None if len(targets) != 1 else op_island(name, *divmod(targets[0], cols))

    def first_free(start, wanted):
        return next(
            (
                k
                for k in range(start, len(steps))
                if all(island(op) != wanted for op in steps[k])
            ),
            len(steps),
        )

    for event in trace:
        name, targets = event[0], event[1]
        if name in PAULIS:
            hit(["pauli"])
            continue
        if len(targets) == 2 and targets[0] > targets[1]:
            hit(["joint-reordered"])
        name, targets = reference_convert(name, targets)
        base = name.split("-")[0]
        row, column = divmod(targets[0], cols)
        if name.endswith("-lw") and rows > 1 and row == rows - 1:
            name = f"{base}-up"
            hit(["bottom-row-up"])
        used = [
            k for k, step in enumerate(steps) for _, t in step if set(t) & set(targets)
        ]
        last = used[-1] if used else -1
        if len(targets) == 1 and last >= 0:
            previous = next(op for op in steps[last] if targets[0] in op[1])
            if len(previous[1]) == 1 and previous[0].split("-")[0] == base:
                if base in IDEMPOTENT:
                    hit(["dedupe"])
                    continue
                hit(["repeated-t"])
        first = last + 1
        if name.endswith("-lw"):
            k = first_free(first, (row, column))
            if k > first and k < len(steps):
                hit(["lower-pushed-back"])
            if k == len(steps) and row > 0:
                upper = first_free(first, (row - 1, column))
                if upper < len(steps):
                    name, k = f"{base}-up", upper
                    hit(["lower-falls-back-to-upper"])
                elif first < len(steps):
                    hit(["lower-appended-after-upper-blocked"])
            if rows == 1:
                hit(["single-row-lower"])
        elif name.endswith("-up"):
            k = first_free(first, (row - 1, column))
            if first < k:
                hit(["upper-pushed-back"])
        else:
            k = first
        hit(["new-step" if k == len(steps) else "earlier-step"])
        if k == len(steps):
            steps.append([])
        steps[k].append((name, targets))
    return steps


def check_schedule_contract(layout, steps):
    """The widget's contract: every operation is drawable and operations in one
    step share no qubit and no island."""
    rows, cols = layout
    for step in steps:
        assert step, "empty step"
        qubits, islands = set(), set()
        for name, targets in step:
            r0, c0 = divmod(targets[0], cols)
            assert op_is_valid(name, r0, c0, rows, cols), (name, targets)
            if len(targets) == 2:
                assert targets[1] == targets[0] + (1 if name == "Mxx" else cols), (
                    name,
                    targets,
                )
            assert not qubits & set(targets), ("qubit reused in a step", step)
            qubits |= set(targets)
            isl = op_island(name, r0, c0)
            assert isl is None or isl not in islands, ("island reused in a step", step)
            islands.add(isl)


SMALL_LAYOUTS = [
    (1, 1),
    (1, 2),
    (1, 3),
    (1, 5),
    (2, 1),
    (3, 1),
    (4, 1),
    (2, 2),
    (2, 3),
    (3, 2),
    (3, 3),
    (4, 2),
    (4, 3),
    (5, 2),
]


def _pairs(rows, cols, orientation):
    if orientation == "horizontal":
        return [(q, q + 1) for q in range(rows * cols) if q % cols + 1 < cols]
    return [(q, q + cols) for q in range(rows * cols - cols)]


@st.composite
def native_traces(draw, max_events=24):
    layout = draw(
        st.sampled_from(SMALL_LAYOUTS) | st.tuples(st.integers(1, 6), st.integers(1, 6))
    )
    rows, cols = layout
    names = sorted(PAULIS | set(NATIVE_SINGLES) | set(NATIVE_JOINTS))
    trace = []
    for _ in range(draw(st.integers(0, max_events))):
        name = draw(st.sampled_from(names))
        if name in NATIVE_JOINTS:
            pairs = _pairs(rows, cols, NATIVE_JOINTS[name])
            if not pairs:
                continue
            targets = list(draw(st.sampled_from(pairs)))
            if draw(st.booleans()):
                targets.reverse()
        else:
            targets = [draw(st.integers(0, rows * cols - 1))]
        trace.append((name, targets))
    return layout, trace


@seed(SEED)
@settings(**_COMMON_SETTINGS)
@given(native_traces())
@example(((3, 1), [("M", [2]), ("M", [1])]))
@example(((3, 1), [("M", [0]), ("My", [1]), ("M", [1])]))
@example(((1, 3), [("M", [0]), ("My", [1]), ("T", [2]), ("Mxx", [0, 1])]))
@example(((1, 1), [("T", [0]), ("T", [0])]))
def test_schedule_tetrons_matches_reference(case):
    layout, trace = case
    expected = reference_schedule(layout, trace)
    actual = majorana.schedule_tetrons(layout, list(trace))
    assert [[(n, list(t)) for n, t in step] for step in actual] == expected
    check_schedule_contract(layout, actual)


def test_reference_scheduler_branches_are_reachable():
    branches = Counter()

    @seed(SEED)
    @settings(**_COMMON_SETTINGS, max_examples=max(_profile_examples(), 200))
    @given(native_traces())
    def run(case):
        reference_schedule(*case, branches)

    run()
    assert not BRANCHES - set(
        branches
    ), f"never reached: {BRANCHES - set(branches)}; reached: {branches}"


def reference_data_ancilla(layout, virtual):
    """Each virtual qubit is a data tetron and an ancilla tetron stacked in one
    column; the data tetron alternates top/bottom by column so horizontal
    neighbors put an ancilla beside the other qubit's data tetron, and
    vertical neighbors share the same arrangement."""
    _, cols = layout
    virtual_row, col = divmod(virtual, cols)
    top, bottom = (2 * virtual_row) * cols + col, (2 * virtual_row + 1) * cols + col
    return (top, bottom) if col % 2 == 0 else (bottom, top)


def _h(t, a):
    return [("Mx", [a]), ("Mzy", [a, t]), ("My", [a])]


def _s(t, a):
    return [("Mx", [a]), ("Mzz", [a, t]), ("My", [a])]


def _cx_h(ctl, tgt, a):
    return [("Mx", [a]), ("Mzz", [a, ctl]), ("Mxx", [a, tgt]), ("M", [a])]


def _cz_v(ctl, tgt, a):
    return [("M", [a]), ("Mzy", [ctl, a]), ("Mzz", [a, tgt]), ("My", [a])]


def _cy_v(ctl, tgt, a):
    return [("M", [a]), ("Mzy", [ctl, a]), ("Mzy", [a, tgt]), ("My", [a])]


def reference_decompose(layout, name, targets):
    _, cols = layout
    tetrons = [reference_data_ancilla(layout, t) for t in targets]
    if name in PAULIS | {"T", "Tadj", "M", "Mx", "My", "Mresetz", "Reset"}:
        return [(name, [tetrons[0][0]])]
    if name == "H":
        return _h(*tetrons[0])
    if name in ("S", "Sadj"):
        return _s(*tetrons[0])
    if name in ("SX", "Sx"):
        t, a = tetrons[0]
        return [("Mx", [a]), ("Mzz", [a, t]), ("Mzy", [a, t]), ("Mx", [a])]
    (d0, a0), (d1, a1) = tetrons
    horizontal = targets[0] // cols == targets[1] // cols
    # Vertically, the ancilla lying between the two data tetrons serves both.
    shared, owner_first = (a0, True) if abs(a0 - d1) == cols else (a1, False)
    if name == "CX":
        return (
            _cx_h(d0, d1, a0)
            if horizontal
            else _h(d1, a1) + _cz_v(d0, d1, shared) + _h(d1, a1)
        )
    if name == "CZ":
        return (
            _h(d1, a1) + _cx_h(d0, d1, a0) + _h(d1, a1)
            if horizontal
            else _cz_v(d0, d1, shared)
        )
    if name == "CY":
        return (
            _s(d1, a1) + _cx_h(d0, d1, a0) + _s(d1, a1)
            if horizontal
            else _cy_v(d0, d1, shared)
        )
    if name == "Swap":
        if horizontal:
            return _cx_h(d0, d1, a0) + _cx_h(d1, d0, a1) + _cx_h(d0, d1, a0)
        t1, t2 = (d0, d1) if owner_first else (d1, d0)
        return _cy_v(t1, t2, shared) + _cy_v(t2, t1, shared) + _cy_v(t1, t2, shared)
    raise ValueError(name)


VIRTUAL_LAYOUTS = [
    (2, 1),
    (2, 2),
    (2, 3),
    (4, 1),
    (4, 2),
    (4, 3),
    (2, 5),
    (6, 2),
    (6, 3),
]
VIRTUAL_SINGLES = sorted(
    PAULIS
    | {"T", "Tadj", "M", "Mx", "My", "Mresetz", "Reset", "H", "S", "Sadj", "SX", "Sx"}
)


def _virtual_neighbors(layout):
    rows, cols = layout
    count = rows // 2 * cols
    return [
        (a, b)
        for a in range(count)
        for b in range(count)
        if (a // cols == b // cols and abs(a - b) == 1) or abs(a - b) == cols
    ]


@st.composite
def virtual_traces(draw, max_gates=8):
    layout = draw(st.sampled_from(VIRTUAL_LAYOUTS))
    rows, cols = layout
    trace = []
    for _ in range(draw(st.integers(1, max_gates))):
        pairs = _virtual_neighbors(layout)
        if pairs and draw(st.booleans()):
            trace.append(
                (
                    draw(st.sampled_from(["CX", "CZ", "CY", "Swap"])),
                    list(draw(st.sampled_from(pairs))),
                )
            )
        else:
            trace.append(
                (
                    draw(st.sampled_from(VIRTUAL_SINGLES)),
                    [draw(st.integers(0, rows // 2 * cols - 1))],
                )
            )
    return layout, trace


@seed(SEED)
@settings(**_COMMON_SETTINGS)
@given(virtual_traces())
@example(((4, 3), [("CZ", [0, 3])]))
@example(((4, 2), [("CX", [2, 0])]))
@example(((2, 1), [("Tadj", [0]), ("Sx", [0])]))
def test_decompose_and_schedule_virtual_match_reference(case):
    layout, trace = case
    expected = [
        op
        for name, targets in trace
        for op in reference_decompose(layout, name, targets)
    ]
    actual = [
        (e[0], list(e[1]))
        for name, targets in trace
        for e in majorana.decompose(layout, (name, targets))
    ]
    assert actual == expected
    for name, targets in actual:
        if len(targets) == 2:
            a, b = sorted(targets)
            assert b - a == (
                1 if name == "Mxx" else layout[1]
            ), f"{name} on non-adjacent tetrons {targets}"
            assert name == "Mxx" or a % layout[1] == b % layout[1], (name, targets)
    scheduled = majorana.schedule_virtual(layout, list(trace))
    assert [
        [(n, list(t)) for n, t in step] for step in scheduled
    ] == reference_schedule(layout, expected)
    check_schedule_contract(layout, scheduled)


# ----- QIR tracing and the dominator analysis behind conditional Paulis -----

_QIR_HEADER = """%Result = type opaque
%Qubit = type opaque

define void @ENTRYPOINT__main() #0 {
"""
_QIR_FOOTER = """}}

declare void @__quantum__qis__t__body(%Qubit*)
declare void @__quantum__qis__h__body(%Qubit*)
declare void @__quantum__qis__x__body(%Qubit*)
declare void @__quantum__qis__z__body(%Qubit*)
declare void @__quantum__qis__mresetz__body(%Qubit*, %Result*) #1
declare i1 @__quantum__rt__read_result(%Result*)

attributes #0 = {{ "entry_point" "output_labeling_schema" "qir_profiles"="adaptive_profile" "required_num_qubits"="2" "required_num_results"="2" }}
attributes #1 = {{ "irreversible" }}

!llvm.module.flags = !{{!0, !1, !2, !3{extra_refs}}}
!0 = !{{i32 1, !"qir_major_version", i32 1}}
!1 = !{{i32 7, !"qir_minor_version", i32 0}}
!2 = !{{i32 1, !"dynamic_qubit_management", i1 false}}
!3 = !{{i32 1, !"dynamic_result_management", i1 false}}
{extra_flags}
"""


def _q(i):
    return f"%Qubit* inttoptr (i64 {i} to %Qubit*)"


def _r(i):
    return f"%Result* inttoptr (i64 {i} to %Result*)"


def _qir(body, flags=()):
    refs = "".join(f", !{4 + i}" for i in range(len(flags)))
    extra = "\n".join(f"!{4 + i} = !{{{flag}}}" for i, flag in enumerate(flags))
    return _QIR_HEADER + body + _QIR_FOOTER.format(extra_refs=refs, extra_flags=extra)


def _branch_on(result, then_label, else_label, var):
    return (
        f"  %{var} = call i1 @__quantum__rt__read_result({_r(result)})\n"
        f"  br i1 %{var}, label %{then_label}, label %{else_label}\n"
    )


def _trace(qir):
    tracer = majorana.Trace()
    tracer.run(Module.from_ir(Context(), qir))
    return tracer.trace


def test_trace_keeps_conditional_paulis_and_rejects_other_conditional_gates():
    body = (
        "block_0:\n"
        f"  call void @__quantum__qis__t__body({_q(0)})\n"
        f"  call void @__quantum__qis__mresetz__body({_q(0)}, {_r(0)})\n"
        + _branch_on(0, "block_1", "block_2", "c0")
        + f"block_1:\n  call void @__quantum__qis__x__body({_q(1)})\n  br label %block_2\n"
        f"block_2:\n  call void @__quantum__qis__h__body({_q(1)})\n  ret void\n"
    )
    assert _trace(_qir(body)) == [("T", [0]), ("Mresetz", [0]), ("X", [1]), ("H", [1])]
    with pytest.raises(RuntimeError, match="conditional branches"):
        _trace(_qir(body.replace("qis__x__body", "qis__h__body", 1)))


def test_trace_accepts_gates_between_two_conditional_corrections():
    # entry -> {b1 | b2} -> b3 (unconditional T) -> {b4 | b5} -> b6
    body = (
        "block_0:\n"
        f"  call void @__quantum__qis__mresetz__body({_q(0)}, {_r(0)})\n"
        + _branch_on(0, "block_1", "block_2", "c0")
        + f"block_1:\n  call void @__quantum__qis__x__body({_q(1)})\n  br label %block_3\n"
        "block_2:\n  br label %block_3\n"
        f"block_3:\n  call void @__quantum__qis__t__body({_q(1)})\n"
        f"  call void @__quantum__qis__mresetz__body({_q(1)}, {_r(1)})\n"
        + _branch_on(1, "block_4", "block_5", "c1")
        + f"block_4:\n  call void @__quantum__qis__z__body({_q(0)})\n  br label %block_6\n"
        "block_5:\n  br label %block_6\n"
        "block_6:\n  ret void\n"
    )
    assert ("T", [1]) in _trace(_qir(body))


def test_trace_accepts_qir_without_ir_functions():
    body = f"block_0:\n  call void @__quantum__qis__t__body({_q(0)})\n  ret void\n"
    flags = ['i32 7, !"backwards_branching", i2 0', 'i32 1, !"ir_functions", i1 false']
    assert _trace(_qir(body, flags)) == [("T", [0])]
    with pytest.raises(RuntimeError, match="IR emitted functions"):
        _trace(_qir(body, [flags[0], 'i32 1, !"ir_functions", i1 true']))
    with pytest.raises(RuntimeError, match="loops"):
        _trace(_qir(body, ['i32 7, !"backwards_branching", i2 3']))


class _Terminator:
    def __init__(self, successors):
        self.opcode = Opcode.BR if successors else Opcode.RET
        self.successors = successors


class _Block:
    def __init__(self, name):
        self.name = name
        self.terminator = None

    def __repr__(self):
        return self.name


@st.composite
def acyclic_cfgs(draw):
    """A loop-free CFG whose blocks are all reachable and end at one return."""
    count = draw(st.integers(2, 9))
    successors = {i: [] for i in range(count)}
    for i in range(1, count):
        parent = draw(
            st.sampled_from([j for j in range(i) if len(successors[j]) < 2] or [0])
        )
        if len(successors[parent]) < 2 and i not in successors[parent]:
            successors[parent].append(i)
    for i in range(count - 1):
        if len(successors[i]) < 2 and draw(st.booleans()):
            extra = draw(st.integers(i + 1, count - 1))
            if extra not in successors[i]:
                successors[i].append(extra)
        if not successors[i]:
            successors[i].append(count - 1)
    order = [0] + draw(st.permutations(range(1, count)))
    return successors, order


def reference_return_dominators(successors):
    ret = next(i for i, s in successors.items() if not s)

    def reaches(skip):
        seen, stack = set(), [0]
        while stack:
            b = stack.pop()
            if b in seen or b == skip:
                continue
            seen.add(b)
            stack += successors[b]
        return ret in seen

    return {b for b in successors if b in (0, ret) or not reaches(b)}


@seed(SEED)
@settings(**_COMMON_SETTINGS)
@given(acyclic_cfgs())
@example(
    (
        {0: [1, 2], 1: [3], 2: [3], 3: [4, 5], 4: [6], 5: [6], 6: []},
        [0, 6, 4, 5, 3, 1, 2],
    )
)
def test_dom_builder_matches_reference_dominators(cfg):
    successors, order = cfg
    blocks = {i: _Block(f"block_{i}") for i in successors}
    for i, block in blocks.items():
        block.terminator = _Terminator([blocks[s] for s in successors[i]])
    function = types.SimpleNamespace(basic_blocks=[blocks[i] for i in order])
    builder = majorana.DomBuilder()
    builder._on_function(function)
    assert {
        int(b.name.split("_")[1]) for b in builder.dom_set
    } == reference_return_dominators(successors)


# ----- Python -> TypeScript: run scheduler output through the built widget -----

_NPM = Path(__file__).resolve().parents[2] / "npm" / "qsharp"
_DIST = _NPM / "dist" / "ux" / "majorana"
_BRIDGE = Path(__file__).with_name("majorana_bridge.mjs")


def _widget(requests):
    if shutil.which("node") is None or not (_DIST / "layout.js").exists():
        pytest.skip(
            "build the npm package (npm run build:ux) to run the TypeScript checks"
        )
    result = subprocess.run(
        ["node", str(_BRIDGE), str(_DIST)],
        input=json.dumps(requests),
        capture_output=True,
        text=True,
        check=True,
    )
    return json.loads(result.stdout)


BRIDGE_LAYOUTS = [(rows, cols) for rows in range(1, 6) for cols in range(1, 6)]


def test_typescript_layout_matches_reference_geometry():
    responses = _widget([{"layout": list(layout)} for layout in BRIDGE_LAYOUTS])
    mismatches = []
    for layout, actual in zip(BRIDGE_LAYOUTS, responses):
        expected = reference_layout(*layout)
        for key in ("viewBox", "qubitsViewBox", "islands", "edges"):
            if actual[key] != json.loads(json.dumps(expected[key])):
                mismatches.append((layout, key, actual[key], expected[key]))
        ids = [o[0] for o in actual["obstacles"]]
        if len(ids) != len(set(ids)):
            mismatches.append(
                (
                    layout,
                    "duplicate obstacle ids",
                    sorted(i for i in ids if ids.count(i) > 1)[:4],
                )
            )
        produced = {(o[0], o[1], tuple(o[2])) for o in actual["obstacles"]}
        wanted = set(expected["obstacles"])
        if produced != wanted:
            mismatches.append(
                (
                    layout,
                    "obstacles",
                    sorted(produced - wanted)[:4],
                    sorted(wanted - produced)[:4],
                )
            )
    assert not mismatches, mismatches[:6]


def test_typescript_loops_match_reference_routes():
    requests = [
        {
            "layout": list(layout),
            "trace": [[[n, t]] for n, t in valid_operations(*layout)],
        }
        for layout in BRIDGE_LAYOUTS
    ]
    mismatches = []
    for request, response in zip(requests, _widget(requests)):
        assert "error" not in response, (request["layout"], response.get("error"))
        cols = request["layout"][1]
        for [[name, targets]], [loop] in zip(request["trace"], response["steps"]):
            expected = [list(p) for p in loop_points(name, *divmod(targets[0], cols))]
            if loop != expected:
                mismatches.append((request["layout"], name, targets, loop, expected))
    assert not mismatches, mismatches[:4]


def _check_rendered(layout, steps, response):
    assert "error" not in response, (layout, steps, response.get("error"))
    _, _, width, height = response["viewBox"]
    for step, loops in zip(steps, response["steps"]):
        segments = []
        for loop in loops:
            assert loop[0] == loop[-1], "open loop"
            assert all(0 <= x <= width and 0 <= y <= height for x, y in loop), (
                "outside viewBox",
                layout,
                step,
            )
            segments.append(list(zip(loop, loop[1:])))
        for i in range(len(segments)):
            for j in range(i + 1, len(segments)):
                for p0, p1 in segments[i]:
                    for q0, q1 in segments[j]:
                        overlap = (
                            min(p0[0], p1[0]) <= max(q0[0], q1[0])
                            and min(q0[0], q1[0]) <= max(p0[0], p1[0])
                            and min(p0[1], p1[1]) <= max(q0[1], q1[1])
                            and min(q0[1], q1[1]) <= max(p0[1], p1[1])
                        )
                        assert not overlap, ("loops touch", layout, step)


@seed(SEED)
@settings(**_COMMON_SETTINGS, max_examples=max(2, _profile_examples() // 25))
@given(
    st.lists(native_traces(), min_size=1, max_size=40),
    st.lists(virtual_traces(), min_size=1, max_size=20),
)
def test_scheduler_output_renders_in_typescript_widget(native, virtual):
    cases = [
        (layout, majorana.schedule_tetrons(layout, list(trace)))
        for layout, trace in native
    ]
    cases += [
        (layout, majorana.schedule_virtual(layout, list(trace)))
        for layout, trace in virtual
    ]
    cases = [(layout, steps) for layout, steps in cases if steps]
    responses = _widget(
        [{"layout": list(layout), "trace": steps} for layout, steps in cases]
    )
    for (layout, steps), response in zip(cases, responses):
        _check_rendered(layout, steps, response)
