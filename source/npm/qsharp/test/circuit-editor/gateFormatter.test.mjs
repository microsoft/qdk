// Copyright (c) Microsoft Corporation.
// Licensed under the MIT license.

// gateFormatter unit tests — covers the pure-logic islands inside
// `renderer/formatters/gateFormatter.ts` that the snapshot suite catches only indirectly:
//
//   - `_getQuantumControlYs`: routing for mixed classical+quantum control arrays.
//   - `_zoomButton`: the expand/collapse decision tree and the classical-control x-offset
//     alignment.
//   - `_classicalControls`: marker emission for classical controls on groups.
//   - `_createGate`: the `classically-controlled-group` CSS-class hook the editor relies on.
//   - `_style_gate_text` (through `formatGate`): the italic, subscript, and dagger label rules,
//     and that markup in labels and arguments stays literal text.
//
// The bulk of the formatter (SVG primitives, `_unitary`, `_swap`, `_oplus`) is covered by the
// snapshot suite in `test/circuits.js`; duplicating that here would just re-spell the
// implementation.

// @ts-check

import { JSDOM } from "jsdom";
import { afterEach, beforeEach, test } from "node:test";
import assert from "node:assert/strict";
import {
  formatGate,
  _createGate,
  _zoomButton,
  _classicalControls,
  _ellipsis,
  _getQuantumControlYs,
} from "../../dist/ux/circuit-vis/renderer/formatters/gateFormatter.js";
import { mathChars } from "../../dist/ux/circuit-vis/utils.js";
import { GateType } from "../../dist/ux/circuit-vis/renderer/gateRenderData.js";
import {
  controlCircleOffset,
  gateHeight,
} from "../../dist/ux/circuit-vis/renderer/constants.js";
import { formatRegisters } from "../../dist/ux/circuit-vis/renderer/formatters/registerFormatter.js";
import { toRenderData } from "../../dist/ux/circuit-vis/editor/standaloneRenderData.js";
import {
  _opToRenderData,
  processOperations,
} from "../../dist/ux/circuit-vis/renderer/process.js";
import { RegisterType } from "../../dist/ux/circuit-vis/data/register.js";
import { OMITTED_LOOP_ITERATIONS_GATE } from "../../dist/ux/circuit-vis/data/circuit.js";

/** @type {JSDOM | null} */
let jsdom = null;

beforeEach(() => {
  jsdom = new JSDOM(`<!doctype html><html><body></body></html>`);
  globalThis.window = jsdom.window;
  globalThis.document = jsdom.window.document;
  globalThis.HTMLElement = jsdom.window.HTMLElement;
  globalThis.SVGElement = jsdom.window.SVGElement;
});

afterEach(() => {
  jsdom?.window.close();
  jsdom = null;
});

for (const [gateName, qubits, observable] of [
  ["MXX", [0, 1], "X0X1"],
  ["MYY", [0, 2], "Y0Y2"],
  ["MZZ", [1, 2], "Z1Z2"],
  // Operand order, not wire order: Z on q3 (lower wire), Y on q1.
  ["MZY", [3, 1], "Z3Y1"],
]) {
  test(`${gateName} on qubits ${qubits} renders two connected meters labelled ${observable}`, () => {
    const gate = formatGate(
      makeRenderData({
        type: GateType.Measure,
        label: gateName,
        controlsY: qubits.map((q) => 40 + 80 * q),
        measuredQubits: qubits,
      }),
    );

    assert.equal(gate.querySelectorAll(".gate-measure").length, 2);
    const connector = gate.querySelector(".measurement-connector");
    assert.notEqual(connector, null);
    assert.equal(connector?.getAttribute("stroke-dasharray"), null);
    const labels = Array.from(gate.querySelectorAll(".measurement-basis"));
    assert.deepEqual(
      labels.map((label) => label.textContent),
      [observable, observable],
    );
    assert.deepEqual(
      Array.from(labels[0].querySelectorAll("tspan"), (s) => s.textContent),
      qubits.map(String),
    );
  });
}

test("single-qubit measurement still renders one meter with its corner basis label", () => {
  const gate = formatGate(
    makeRenderData({
      type: GateType.Measure,
      label: "MX",
      controlsY: [40],
      measuredQubits: [0],
    }),
  );

  assert.equal(gate.querySelectorAll(".gate-measure").length, 1);
  assert.equal(gate.querySelector(".measurement-connector"), null);
  assert.equal(gate.querySelector(".measurement-basis")?.textContent, "X");
});

test("two-qubit measurement whose name isn't M plus bases renders meters without a label", () => {
  // e.g. a custom @Measurement operation: there's no basis per qubit to show.
  const gate = formatGate(
    makeRenderData({
      type: GateType.Measure,
      label: "Parity",
      controlsY: [40, 120],
      measuredQubits: [0, 1],
    }),
  );

  assert.equal(gate.querySelectorAll(".gate-measure").length, 2);
  assert.equal(gate.querySelector(".measurement-basis"), null);
});

test("toRenderData stacks a joint measurement's preview wires as one tall box", () => {
  const renderData = toRenderData(jointMeasurement("MZY", [3, 1], 3), 0, 0);

  assert.equal(renderData.type, GateType.Measure);
  const [top, bottom] = renderData.controlsY;
  assert.equal(bottom - top, gateHeight);
  assert.deepEqual(renderData.measuredQubitGroupsY, [[top, bottom]]);
  assert.deepEqual(renderData.measuredQubits, [3, 1]);
});

test("toRenderData gives a toolbox measurement without qubits one preview wire", () => {
  // Toolbox templates have no qubits yet; with no wire the icon would render with NaN coords.
  const renderData = toRenderData(
    { kind: "measurement", gate: "M", qubits: [], results: [] },
    0,
    0,
  );

  assert.equal(renderData.controlsY.length, 1);
  assert.ok(Number.isFinite(renderData.controlsY[0]));
});

test("a joint measurement's result wire starts at its lower meter", () => {
  const registers = {
    0: { type: RegisterType.Qubit, y: 40 },
    1: {
      type: RegisterType.Qubit,
      y: 120,
      children: [{ type: RegisterType.Classical, y: 150 }],
    },
  };
  const wires = formatRegisters(
    registers,
    [
      makeRenderData({
        type: GateType.Measure,
        label: "MXX",
        controlsY: [40, 120],
        targetsY: [150],
      }),
    ],
    300,
  );

  const verticals = Array.from(
    wires.querySelectorAll(".register-classical"),
  ).filter((l) => l.getAttribute("x1") === l.getAttribute("x2"));
  assert.ok(verticals.length > 0);
  for (const v of verticals) {
    assert.equal(Number(v.getAttribute("y1")), 120);
  }
});

/**
 * Lays out `grid` on three qubit wires (y = 40, 120, 200) and renders the last operation. `results`
 * lists the classical sub-wires each qubit has, at 30px below its wire.
 */
function renderLastJointMeasurement(grid, results = { 0: 0, 1: 1, 2: 0 }) {
  const registers = {};
  for (const q of [0, 1, 2]) {
    const y = 40 + 80 * q;
    registers[q] = {
      type: RegisterType.Qubit,
      y,
      children: Array.from({ length: results[q] }, (_, i) => ({
        type: RegisterType.Classical,
        y: y + 30 * (i + 1),
      })),
    };
  }
  const { renderDataArray } = processOperations(grid, 40, 200, registers);
  return formatGate(renderDataArray[renderDataArray.length - 1][0]);
}

const jointMeasurement = (gate, qubits, resultQubit) => ({
  kind: "measurement",
  gate,
  qubits: qubits.map((qubit) => ({ qubit })),
  results: [{ qubit: resultQubit, result: 0 }],
});

test("joint measurement on adjacent wires renders one tall meter box", () => {
  const gate = renderLastJointMeasurement([
    { components: [jointMeasurement("MZY", [0, 1], 1)] },
  ]);

  const boxes = gate.querySelectorAll(".gate-measure");
  assert.equal(boxes.length, 1);
  assert.deepEqual(
    JSON.parse(boxes[0].getAttribute("data-wire-ys")),
    [40, 120],
  );
  assert.equal(Number(boxes[0].getAttribute("height")), 120);
  assert.equal(gate.querySelectorAll(".arc-measure").length, 1);
  assert.equal(gate.querySelector(".measurement-connector"), null);
  assert.deepEqual(
    Array.from(
      gate.querySelectorAll(".measurement-basis"),
      (l) => l.textContent,
    ),
    ["Z0Y1"],
  );
});

test("joint measurement on non-adjacent wires renders two connected meter boxes", () => {
  const gate = renderLastJointMeasurement(
    [{ components: [jointMeasurement("MZZ", [0, 2], 2)] }],
    { 0: 0, 1: 0, 2: 1 },
  );

  assert.equal(gate.querySelectorAll(".gate-measure").length, 2);
  assert.notEqual(gate.querySelector(".measurement-connector"), null);
});

test("joint measurement splits around an earlier classical wire between adjacent qubits", () => {
  // q0's result wire from the first M runs between q0 and q1, so a tall box would cover it.
  const gate = renderLastJointMeasurement(
    [
      {
        components: [
          {
            kind: "measurement",
            gate: "M",
            qubits: [{ qubit: 0 }],
            results: [{ qubit: 0, result: 0 }],
          },
        ],
      },
      { components: [jointMeasurement("MXX", [0, 1], 1)] },
    ],
    { 0: 1, 1: 1, 2: 0 },
  );

  assert.equal(gate.querySelectorAll(".gate-measure").length, 2);
  assert.notEqual(gate.querySelector(".measurement-connector"), null);
});

test("gates inside a conditional split around a classical wire started before it", () => {
  // q0's result wire runs between q0 and q1 before the `if` group, so multi-wire bodies inside the
  // group must split around it just as they do outside.
  const registers = {};
  for (const [q, count] of [
    [0, 1],
    [1, 2],
  ]) {
    const y = 40 + 80 * q;
    registers[q] = {
      type: RegisterType.Qubit,
      y,
      children: Array.from({ length: count }, (_, i) => ({
        type: RegisterType.Classical,
        y: y + 30 * (i + 1),
      })),
    };
  }
  const measure = (qubit) => ({
    kind: "measurement",
    gate: "M",
    qubits: [{ qubit }],
    results: [{ qubit, result: 0 }],
  });
  const { renderDataArray } = processOperations(
    [
      { components: [measure(0)] },
      { components: [measure(1)] },
      {
        components: [
          {
            kind: "unitary",
            gate: "if",
            targets: [{ qubit: 0 }, { qubit: 1 }],
            controls: [{ qubit: 1, result: 0 }],
            children: [
              {
                components: [
                  {
                    kind: "unitary",
                    gate: "Rxx",
                    targets: [{ qubit: 0 }, { qubit: 1 }],
                  },
                ],
              },
              {
                components: [
                  {
                    kind: "measurement",
                    gate: "MYY",
                    qubits: [{ qubit: 0 }, { qubit: 1 }],
                    results: [{ qubit: 1, result: 1 }],
                  },
                ],
              },
            ],
          },
        ],
      },
    ],
    40,
    120,
    registers,
  );

  const [[rxx], [myy]] =
    renderDataArray[renderDataArray.length - 1][0].children;
  assert.deepEqual(rxx.targetsY, [[40], [120]]);
  assert.deepEqual(myy.measuredQubitGroupsY, [[40], [120]]);
});

// ---------------------------------------------------------------------------
// Test fixture helper
// ---------------------------------------------------------------------------

/**
 * Build a minimal `GateRenderData` for tests. Defaults cover the fields every code path reads;
 * overrides on top.
 *
 * @param {Partial<import("../../dist/ux/circuit-vis/renderer/gateRenderData.js").GateRenderData>} overrides
 */
function makeRenderData(overrides = {}) {
  return {
    type: GateType.Unitary,
    isExpanded: false,
    x: 100,
    controlsY: [],
    targetsY: [[40]],
    label: "H",
    width: 40,
    topPadding: 0,
    bottomPadding: 0,
    ...overrides,
  };
}

test("omitted loop iterations render as a dashed unitary box with an accessible count", () => {
  const renderData = _opToRenderData(
    {
      kind: "unitary",
      gate: OMITTED_LOOP_ITERATIONS_GATE,
      args: ["7"],
      targets: [{ qubit: 0 }],
    },
    { 0: { type: RegisterType.Qubit, y: 40 } },
  );

  assert.equal(renderData.type, GateType.Ellipsis);
  assert.equal(renderData.label, "...");
  assert.equal(renderData.displayArgs, "7");

  const elem = _ellipsis(renderData);
  assert.equal(elem.querySelector("text")?.textContent, "...");
  assert.equal(
    elem.querySelector("rect")?.getAttribute("class"),
    "gate-unitary",
  );
  assert.equal(
    elem.querySelector("rect")?.getAttribute("stroke-dasharray"),
    "8, 8",
  );
  assert.equal(
    elem.querySelector("title")?.textContent,
    "7 loop iterations omitted",
  );

  renderData.displayArgs = "1";
  assert.equal(
    _ellipsis(renderData).querySelector("title")?.textContent,
    "1 loop iteration omitted",
  );
});

// ---------------------------------------------------------------------------
// _getQuantumControlYs — pure-data filter (no JSDOM needed, but the `beforeEach` setup is harmless)
// ---------------------------------------------------------------------------

test("_getQuantumControlYs: keeps every quantum entry (no classical ids)", () => {
  // classicalControlIds omitted entirely, or present with every slot undefined — either way all
  // controls are quantum.
  assert.deepEqual(
    _getQuantumControlYs(makeRenderData({ controlsY: [40, 80, 120] })),
    [40, 80, 120],
  );
  assert.deepEqual(
    _getQuantumControlYs(
      makeRenderData({
        controlsY: [40, 80],
        classicalControlIds: [undefined, undefined],
      }),
    ),
    [40, 80],
  );
});

test("_getQuantumControlYs: filters out every classical entry (numeric id)", () => {
  const data = makeRenderData({
    controlsY: [40, 80, 120],
    classicalControlIds: [0, 1, 2],
  });

  assert.deepEqual(_getQuantumControlYs(data), []);
});

test("_getQuantumControlYs: in mixed arrays keeps quantum, drops classical (numeric id or null)", () => {
  // Only entries whose classicalControlIds slot is `undefined` are quantum. A numeric id is a
  // resolved classical ref; `null` is an unresolved one. Both route through the classical render
  // path (a quantum entry would draw a stray dot on the qubit wire).
  assert.deepEqual(
    _getQuantumControlYs(
      makeRenderData({
        controlsY: [40, 120],
        classicalControlIds: [0, undefined],
      }),
    ),
    [120],
  );
  assert.deepEqual(
    _getQuantumControlYs(
      makeRenderData({
        controlsY: [40, 120],
        classicalControlIds: [null, undefined],
      }),
    ),
    [120],
  );
});

// ---------------------------------------------------------------------------
// _zoomButton — expand/collapse decision tree + classical-control offset
// ---------------------------------------------------------------------------

test("_zoomButton: collapsed group returns an expand button", () => {
  const btn = _zoomButton(
    makeRenderData({ type: GateType.Group, isExpanded: false }),
  );

  assert.notEqual(btn, null);
  assert.equal(btn?.getAttribute("class"), "gate-control gate-expand");
  // Expand = plus sign = path with vertical and horizontal strokes.
  const path = btn?.querySelector("path")?.getAttribute("d") ?? "";
  assert.match(path, /v14/);
  assert.match(path, /h14/);
});

test("_zoomButton: expanded group returns a collapse button", () => {
  const btn = _zoomButton(
    makeRenderData({ type: GateType.Group, isExpanded: true }),
  );

  assert.notEqual(btn, null);
  assert.equal(btn?.getAttribute("class"), "gate-control gate-collapse");
  // Collapse = minus sign = horizontal stroke only.
  const path = btn?.querySelector("path")?.getAttribute("d") ?? "";
  assert.match(path, /h14/);
  assert.doesNotMatch(path, /v14/);
});

test("_zoomButton: expanded non-group (Unitary) returns a collapse button", () => {
  // The `expanded` branch fires for any op type, not just groups — expanded ControlledUnitary /
  // extracted-gate bodies also render a collapse chevron.
  const btn = _zoomButton(
    makeRenderData({ type: GateType.Unitary, isExpanded: true }),
  );

  assert.notEqual(btn, null);
  assert.equal(btn?.getAttribute("class"), "gate-control gate-collapse");
});

test("_zoomButton: collapsed non-group returns null", () => {
  // A plain non-group leaf has nothing to expand into, so no chevron is offered.
  assert.equal(
    _zoomButton(makeRenderData({ type: GateType.Unitary, isExpanded: false })),
    null,
  );
  assert.equal(
    _zoomButton(makeRenderData({ type: GateType.X, isExpanded: false })),
    null,
  );
});

test("_zoomButton: classical-control op shifts the button right by controlCircleOffset", () => {
  // When an op carries classical controls, the bounding box extends LEFT to make room for the
  // dashed control circles. The chevron must align with the gate body's left edge (where the dashed
  // box draws), not the bounding box's left edge.
  const baseline = _zoomButton(
    makeRenderData({
      type: GateType.Group,
      isExpanded: true,
    }),
  );

  const withClassicalControls = _zoomButton(
    makeRenderData({
      type: GateType.Group,
      isExpanded: true,
      controlsY: [200],
      classicalControlIds: [0],
    }),
  );

  const baselineCx = Number(
    baseline?.querySelector("circle")?.getAttribute("cx"),
  );
  const offsetCx = Number(
    withClassicalControls?.querySelector("circle")?.getAttribute("cx"),
  );

  // The bounding-box's left edge sits at `centerX - width/2` in both cases; the offset case adds
  // `controlCircleOffset` to nudge the chevron into the body's column.
  assert.equal(offsetCx - baselineCx, controlCircleOffset);
});

// ---------------------------------------------------------------------------
// _classicalControls — emission count + filter + unresolved-id fallback
// ---------------------------------------------------------------------------

test("_classicalControls: emits one circle + connector per classical entry", () => {
  // Each classical entry emits a dashed circle, a vertical dashed line, and a horizontal dashed
  // line — three elements.
  const elems = _classicalControls(
    50,
    makeRenderData({
      controlsY: [120, 200],
      classicalControlIds: [0, 1],
    }),
  );

  // _classicalControls pushes [horLine, vertLine, controlCircle] per entry, so 2 classical refs → 6
  // elements.
  assert.equal(elems.length, 6);

  // Each control circle is a `<g class="classically-controlled-btn">`.
  const btns = elems.filter(
    (e) => e.getAttribute("class") === "classically-controlled-btn",
  );
  assert.equal(btns.length, 2);
});

test("_classicalControls: skips undefined (quantum) entries in a mixed-control op", () => {
  // Quantum entries (`undefined`) must NOT be drawn here — otherwise the qubit wire gets a stray
  // dashed circle.
  const elems = _classicalControls(
    50,
    makeRenderData({
      controlsY: [120, 200, 280],
      classicalControlIds: [0, undefined, 2],
    }),
  );

  // Two classical entries → 6 elements; the undefined slot adds nothing.
  assert.equal(elems.length, 6);
  const btns = elems.filter(
    (e) => e.getAttribute("class") === "classically-controlled-btn",
  );
  assert.equal(btns.length, 2);
});

test("_classicalControls: renders null id (unresolved) without crashing", () => {
  // `null` marks a classical ref whose global id couldn't be resolved (e.g. a `.qsc` file missing
  // `controlResultIds` metadata). The render path still draws the dashed circle with a literal
  // "null" subscript label — the user needs to see something on the control wire.
  const elems = _classicalControls(
    50,
    makeRenderData({
      controlsY: [120],
      classicalControlIds: [null],
    }),
  );

  assert.equal(elems.length, 3);
  const btn = elems.find(
    (e) => e.getAttribute("class") === "classically-controlled-btn",
  );
  assert.notEqual(btn, undefined);
  // The tspan child carries the id-or-"null" subscript inside the `c<sub>…</sub>` label.
  const tspan = btn?.querySelector("tspan");
  assert.equal(tspan?.textContent, "null");
});

// ---------------------------------------------------------------------------
// _createGate — CSS-class hook for classically-controlled wrappers
// ---------------------------------------------------------------------------

test("_createGate: toggles classically-controlled-group class on presence of classical controls", () => {
  // The editor scopes CSS and selects wrappers via this class, so it must appear exactly when the
  // op carries classical controls.
  const withClassical = _createGate(
    [],
    makeRenderData({
      type: GateType.Group,
      isExpanded: true,
      controlsY: [200],
      classicalControlIds: [0],
      targetsY: [[60]],
      topPadding: 30,
      bottomPadding: 10,
    }),
  );
  assert.equal(
    withClassical.classList.contains("classically-controlled-group"),
    true,
  );

  const withoutClassical = _createGate(
    [],
    makeRenderData({
      type: GateType.Group,
      isExpanded: true,
      controlsY: [],
      targetsY: [[60]],
      topPadding: 30,
      bottomPadding: 10,
    }),
  );
  assert.equal(
    withoutClassical.classList.contains("classically-controlled-group"),
    false,
  );
});

// ---------------------------------------------------------------------------
// _style_gate_text (through formatGate) — label styling rules; markup in labels stays literal text
// ---------------------------------------------------------------------------

/**
 * Render a unitary gate through `formatGate` and return its label `<text>`, which
 * `_style_gate_text` styles.
 *
 * @param {string} label
 */
function renderLabel(label) {
  return formatGate(makeRenderData({ label })).querySelector("text");
}

/** @param {string} s */
const italic = (s) => `<tspan class="qs-mathtext">${s}</tspan>`;
/** @param {string} s */
const sub = (s) => `<tspan baseline-shift="sub" font-size="65%">${s}</tspan>`;
const dagger = `<tspan dx="2" dy="-3" style="font-size: 0.8em;">${mathChars.dagger}</tspan>`;

test("_style_gate_text: italicizes Latin and Greek letter runs; digits and symbols stay upright", () => {
  assert.equal(renderLabel("Rx(0.5)")?.innerHTML, `${italic("Rx")}(0.5)`);
  // Pin ASCII Latin range edges [A-Z] and [a-z] against their immediate neighbours (@, [, `, {).
  assert.equal(
    renderLabel("@AZ[`az{")?.innerHTML,
    `@${italic("AZ")}[\`${italic("az")}{`,
  );
  // The whole Greek + Coptic block U+0370..U+03FF is italic; its neighbours U+036F and U+0400 aren't.
  assert.equal(
    renderLabel("\u036f\u0370θ\u03ff\u0400")?.innerHTML,
    `\u036f${italic("\u0370θ\u03ff")}\u0400`,
  );
});

test("_style_gate_text: subscripts _<digits> and leaves any other underscore literal", () => {
  assert.equal(renderLabel("q_12")?.innerHTML, `${italic("q")}${sub("12")}`);
  assert.equal(renderLabel("__1")?.innerHTML, `_${sub("1")}`);
  assert.equal(
    renderLabel("a_b_")?.innerHTML,
    `${italic("a")}_${italic("b")}_`,
  );
});

test("_style_gate_text: turns only a final ' into a dagger", () => {
  assert.equal(
    renderLabel("X_1'")?.innerHTML,
    `${italic("X")}${sub("1")}${dagger}`,
  );
  assert.equal(renderLabel("U''")?.innerHTML, `${italic("U")}'${dagger}`);
  assert.equal(renderLabel("a'b")?.innerHTML, `${italic("a")}'${italic("b")}`);
  assert.equal(renderLabel("'")?.innerHTML, dagger);
});

test("_style_gate_text: leaves an empty label with no child nodes", () => {
  // Snapshots serialize a childless <text> as `<text … />`; an empty Text node would change that.
  assert.equal(renderLabel("")?.childNodes.length, 0);
});

test("_style_gate_text: renders markup in labels and arguments as literal text", () => {
  // Labels and arguments come from circuit data, so markup in them must reach the DOM as text: no
  // elements, comments, or decoded character references (CodeQL js/xss-through-dom).
  for (const markup of [
    `<img src='x' onerror="alert(1)">`,
    `</text><script>alert(1)</script>`,
    `&#60;img src=x onerror=alert(1)&#62;`,
    `a<!--b`,
  ]) {
    const gate = formatGate(
      makeRenderData({ label: markup, displayArgs: markup }),
    );
    const targets = [
      { kind: "label", styled: gate.querySelector("text") },
      { kind: "args", styled: gate.querySelector(".arg-button") },
    ];
    for (const { kind, styled } of targets) {
      assert.equal(
        styled?.textContent,
        markup,
        `${kind} textContent: ${markup}`,
      );
      // The only elements are the italic <tspan>s around the letter runs.
      styled?.querySelectorAll("*").forEach((el) => {
        assert.equal(
          el.outerHTML,
          italic(el.textContent ?? ""),
          `${kind} descendant element: ${markup}`,
        );
      });
    }
  }
});
