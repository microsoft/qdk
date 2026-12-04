# Copyright (c) Microsoft Corporation.
# Licensed under the MIT License.

"""Differential and property checks for the Majorana scheduler, decomposer, and QIR tracer.

Compares ``schedule_tetrons``, ``decompose`` / ``schedule_virtual``, and
``DomBuilder`` against small declarative reference models under the suite's
``HYPOTHESIS_PROFILE`` setting (``fast`` by default; ``thorough`` for 1,000-case
sweeps). When ``source/npm/qsharp/dist/ux/majorana`` is built, also verifies
that scheduled output renders cleanly in the TypeScript widget.
"""

from collections import Counter
import importlib
import json
from pathlib import Path
import shutil
import subprocess
import sys
import types

from hypothesis import HealthCheck, example, given, seed, settings
from hypothesis import strategies as st
from pyqir import Context, Module, Opcode
import pytest


def _native_stand_in(attr):
    if attr.startswith("__"):
        raise AttributeError(attr)
    return type(attr, (), {})


def _load_majorana():
    try:
        return importlib.import_module("qdk._device._majorana")
    except ImportError:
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

SEED = 20261203
_COMMON = {
    "deadline": None,
    "database": None,
    "print_blob": True,
    "suppress_health_check": [HealthCheck.too_slow, HealthCheck.data_too_large],
}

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


def _op_island(name, row, col):
    if name.endswith("-lw"):
        return (row, col)
    if name.endswith("-up"):
        return (row - 1, col)
    return None


def _op_is_valid(name, row, col, rows, cols):
    cells = (
        [(row, col), (row, col + 1)]
        if name == "Mxx"
        else [(row, col), (row + 1, col)] if name in NATIVE_JOINTS else [(row, col)]
    )
    if not all(0 <= r < rows and 0 <= c < cols for r, c in cells):
        return False
    island = _op_island(name, row, col)
    island_rows = 1 if rows == 1 else rows - 1
    return island is None or 0 <= island[0] < island_rows


def reference_convert(name, targets):
    if name in NATIVE_SINGLES:
        return NATIVE_SINGLES[name], [targets[0]]
    first, second = targets
    if first > second:
        first, second = second, first
        name = {"Myz": "Mzy", "Mzy": "Myz"}.get(name, name)
    return name, [first, second]


def reference_schedule(layout, trace, branches=None):
    """Places each operation in the earliest step after the last step touching
    its qubits where its linear island is free, falling back from lower to
    upper island before starting a new step."""
    rows, cols = layout
    hit = branches.update if branches is not None else (lambda _: None)
    steps = []

    def island(op):
        name, targets = op
        return (
            None if len(targets) != 1 else _op_island(name, *divmod(targets[0], cols))
        )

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
            if first < k < len(steps):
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
    rows, cols = layout
    for step in steps:
        assert step, "empty step"
        qubits, islands = set(), set()
        for name, targets in step:
            r0, c0 = divmod(targets[0], cols)
            assert _op_is_valid(name, r0, c0, rows, cols), (name, targets)
            if len(targets) == 2:
                assert targets[1] == targets[0] + (1 if name == "Mxx" else cols), (
                    name,
                    targets,
                )
            assert not qubits & set(targets), ("qubit reused in a step", step)
            qubits |= set(targets)
            isl = _op_island(name, r0, c0)
            assert isl is None or isl not in islands, ("island reused in a step", step)
            islands.add(isl)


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
            pairs = (
                [(q, q + 1) for q in range(rows * cols) if q % cols + 1 < cols]
                if NATIVE_JOINTS[name] == "horizontal"
                else [(q, q + cols) for q in range(rows * cols - cols)]
            )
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
@settings(**_COMMON)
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
    @settings(**_COMMON, max_examples=max(settings().max_examples, 200))
    @given(native_traces())
    def run(case):
        reference_schedule(*case, branches)

    run()
    assert not BRANCHES - set(branches), BRANCHES - set(branches)


# ----- Virtual gate decomposition -----


def _data_ancilla(layout, virtual):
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
    tetrons = [_data_ancilla(layout, t) for t in targets]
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


VIRTUAL_LAYOUTS = [(2, 1), (2, 2), (2, 3), (4, 1), (4, 2), (4, 3), (2, 5), (6, 2)]
VIRTUAL_SINGLES = sorted(
    PAULIS
    | {"T", "Tadj", "M", "Mx", "My", "Mresetz", "Reset", "H", "S", "Sadj", "SX", "Sx"}
)


@st.composite
def virtual_traces(draw, max_gates=8):
    layout = draw(st.sampled_from(VIRTUAL_LAYOUTS))
    rows, cols = layout
    count = rows // 2 * cols
    pairs = [
        (a, b)
        for a in range(count)
        for b in range(count)
        if (a // cols == b // cols and abs(a - b) == 1) or abs(a - b) == cols
    ]
    trace = []
    for _ in range(draw(st.integers(1, max_gates))):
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
                    [draw(st.integers(0, count - 1))],
                )
            )
    return layout, trace


@seed(SEED)
@settings(**_COMMON)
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
    scheduled = majorana.schedule_virtual(layout, list(trace))
    assert [
        [(n, list(t)) for n, t in step] for step in scheduled
    ] == reference_schedule(layout, expected)
    check_schedule_contract(layout, scheduled)


# ----- QIR tracing and dominator analysis -----

_QIR_TEMPLATE = """%Result = type opaque
%Qubit = type opaque
define void @ENTRYPOINT__main() #0 {{
{body}}}
declare void @__quantum__qis__t__body(%Qubit*)
declare void @__quantum__qis__h__body(%Qubit*)
declare void @__quantum__qis__x__body(%Qubit*)
declare void @__quantum__qis__z__body(%Qubit*)
declare void @__quantum__qis__mresetz__body(%Qubit*, %Result*) #1
declare i1 @__quantum__rt__read_result(%Result*)
attributes #0 = {{ "entry_point" "output_labeling_schema" "qir_profiles"="adaptive_profile" "required_num_qubits"="2" "required_num_results"="2" }}
attributes #1 = {{ "irreversible" }}
!llvm.module.flags = !{{!0, !1, !2, !3{refs}}}
!0 = !{{i32 1, !"qir_major_version", i32 1}}
!1 = !{{i32 7, !"qir_minor_version", i32 0}}
!2 = !{{i32 1, !"dynamic_qubit_management", i1 false}}
!3 = !{{i32 1, !"dynamic_result_management", i1 false}}
{flags}
"""


def _q(i):
    return f"%Qubit* inttoptr (i64 {i} to %Qubit*)"


def _r(i):
    return f"%Result* inttoptr (i64 {i} to %Result*)"


def _trace(body, flags=()):
    refs = "".join(f", !{4 + i}" for i in range(len(flags)))
    extra = "\n".join(f"!{4 + i} = !{{{flag}}}" for i, flag in enumerate(flags))
    qir = _QIR_TEMPLATE.format(body=body, refs=refs, flags=extra)
    tracer = majorana.Trace()
    tracer.run(Module.from_ir(Context(), qir))
    return tracer.trace


def test_trace_conditional_paulis_and_flags():
    branch_0 = f"  %c0 = call i1 @__quantum__rt__read_result({_r(0)})\n  br i1 %c0, label %b1, label %b2\n"
    body = (
        f"b0:\n  call void @__quantum__qis__t__body({_q(0)})\n"
        f"  call void @__quantum__qis__mresetz__body({_q(0)}, {_r(0)})\n"
        + branch_0
        + f"b1:\n  call void @__quantum__qis__x__body({_q(1)})\n  br label %b2\n"
        f"b2:\n  call void @__quantum__qis__h__body({_q(1)})\n  ret void\n"
    )
    assert _trace(body) == [("T", [0]), ("Mresetz", [0]), ("X", [1]), ("H", [1])]
    with pytest.raises(RuntimeError, match="conditional branches"):
        _trace(body.replace("qis__x__body", "qis__h__body", 1))

    # Unconditional gate between two diamond branches stays in the return's dominator set.
    two_diamonds = (
        f"b0:\n  call void @__quantum__qis__mresetz__body({_q(0)}, {_r(0)})\n"
        + branch_0
        + f"b1:\n  call void @__quantum__qis__x__body({_q(1)})\n  br label %b3\n"
        "b2:\n  br label %b3\n"
        f"b3:\n  call void @__quantum__qis__t__body({_q(1)})\n"
        f"  call void @__quantum__qis__mresetz__body({_q(1)}, {_r(1)})\n"
        f"  %c1 = call i1 @__quantum__rt__read_result({_r(1)})\n  br i1 %c1, label %b4, label %b5\n"
        f"b4:\n  call void @__quantum__qis__z__body({_q(0)})\n  br label %b6\n"
        "b5:\n  br label %b6\n"
        "b6:\n  ret void\n"
    )
    assert ("T", [1]) in _trace(two_diamonds)

    simple = f"b0:\n  call void @__quantum__qis__t__body({_q(0)})\n  ret void\n"
    no_fn = ['i32 7, !"backwards_branching", i2 0', 'i32 1, !"ir_functions", i1 false']
    assert _trace(simple, no_fn) == [("T", [0])]
    with pytest.raises(RuntimeError, match="IR emitted functions"):
        _trace(simple, [no_fn[0], 'i32 1, !"ir_functions", i1 true'])
    with pytest.raises(RuntimeError, match="loops"):
        _trace(simple, ['i32 7, !"backwards_branching", i2 3'])


@st.composite
def acyclic_cfgs(draw):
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
    return successors, [0] + draw(st.permutations(range(1, count)))


def reference_return_dominators(successors):
    ret = next(i for i, s in successors.items() if not s)

    def reaches(skip):
        seen, stack = set(), [0]
        while stack:
            b = stack.pop()
            if b not in seen and b != skip:
                seen.add(b)
                stack += successors[b]
        return ret in seen

    return {b for b in successors if b in (0, ret) or not reaches(b)}


class _Block:
    def __init__(self, name):
        self.name = name
        self.terminator = None


@seed(SEED)
@settings(**_COMMON)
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
        succs = [blocks[s] for s in successors[i]]
        block.terminator = types.SimpleNamespace(
            opcode=Opcode.BR if succs else Opcode.RET, successors=succs
        )
    builder = majorana.DomBuilder()
    builder._on_function(types.SimpleNamespace(basic_blocks=[blocks[i] for i in order]))
    assert {
        int(b.name.split("_")[1]) for b in builder.dom_set
    } == reference_return_dominators(successors)


# ----- Python -> TypeScript widget contract (runs when dist/ux/majorana exists) -----

_DIST = (
    Path(__file__).resolve().parents[2] / "npm" / "qsharp" / "dist" / "ux" / "majorana"
)
_BRIDGE = Path(__file__).with_name("majorana_bridge.mjs")


@seed(SEED)
@settings(**_COMMON, max_examples=max(2, settings().max_examples // 25))
@given(
    st.lists(native_traces(), min_size=1, max_size=40),
    st.lists(virtual_traces(), min_size=1, max_size=20),
)
def test_scheduler_output_renders_in_typescript_widget(native, virtual):
    if shutil.which("node") is None or not (_DIST / "layout.js").exists():
        pytest.skip(
            "build the npm package (npm run build:ux) to run the TypeScript check"
        )
    cases = [
        (layout, steps)
        for layout, steps in [
            *((l, majorana.schedule_tetrons(l, list(t))) for l, t in native),
            *((l, majorana.schedule_virtual(l, list(t))) for l, t in virtual),
        ]
        if steps
    ]
    result = subprocess.run(
        ["node", str(_BRIDGE), str(_DIST)],
        input=json.dumps([{"layout": list(l), "trace": s} for l, s in cases]),
        capture_output=True,
        text=True,
        check=True,
    )
    for (layout, steps), response in zip(cases, json.loads(result.stdout)):
        assert "error" not in response, (layout, steps, response.get("error"))
        _, _, width, height = response["viewBox"]
        for step, loops in zip(steps, response["steps"]):
            segments = []
            for loop in loops:
                assert loop[0] == loop[-1], "open loop"
                assert all(0 <= x <= width and 0 <= y <= height for x, y in loop), (
                    layout,
                    step,
                )
                segments.append(list(zip(loop, loop[1:])))
            for i, seg_a in enumerate(segments):
                for seg_b in segments[i + 1 :]:
                    for p0, p1 in seg_a:
                        for q0, q1 in seg_b:
                            overlap = (
                                min(p0[0], p1[0]) <= max(q0[0], q1[0])
                                and min(q0[0], q1[0]) <= max(p0[0], p1[0])
                                and min(p0[1], p1[1]) <= max(q0[1], q1[1])
                                and min(q0[1], q1[1]) <= max(p0[1], p1[1])
                            )
                            assert not overlap, ("loops touch", layout, step)
