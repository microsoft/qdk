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
//
// The bulk of the formatter (SVG primitives, `_unitary`, `_swap`, `_oplus`) is covered by the
// snapshot suite in `test/circuits.js`; duplicating that here would just re-spell the
// implementation.

// @ts-check

import { JSDOM } from "jsdom";
import { afterEach, beforeEach, test } from "node:test";
import assert from "node:assert/strict";
import {
  _createGate,
  _zoomButton,
  _classicalControls,
  _ellipsis,
  _getQuantumControlYs,
  _style_gate_text,
} from "../../dist/ux/circuit-vis/renderer/formatters/gateFormatter.js";
import { qubitInput } from "../../dist/ux/circuit-vis/renderer/formatters/inputFormatter.js";
import { text } from "../../dist/ux/circuit-vis/renderer/formatters/formatUtils.js";
import { GateType } from "../../dist/ux/circuit-vis/renderer/gateRenderData.js";
import { controlCircleOffset } from "../../dist/ux/circuit-vis/renderer/constants.js";
import { _opToRenderData } from "../../dist/ux/circuit-vis/renderer/process.js";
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
// _style_gate_text & qubitInput — DOM-based styling without innerHTML XSS
// ---------------------------------------------------------------------------

test("_style_gate_text: styles letters, subscripts, and trailing dagger", () => {
  const el = text("Rx_0'", 0, 0);
  _style_gate_text(el);

  assert.equal(el.classList.contains("qs-maintext"), true);
  const tspans = [...el.querySelectorAll("tspan")];
  assert.equal(tspans.length, 3);
  assert.equal(tspans[0].getAttribute("class"), "qs-mathtext");
  assert.equal(tspans[0].textContent, "Rx");
  assert.equal(tspans[1].getAttribute("baseline-shift"), "sub");
  assert.equal(tspans[1].getAttribute("font-size"), "65%");
  assert.equal(tspans[1].textContent, "0");
  assert.equal(tspans[2].getAttribute("dx"), "2");
  assert.equal(tspans[2].textContent, "\u2020");
});

test("_style_gate_text: styles Greek/Coptic letters and preserves digits and symbols", () => {
  const el = text("|\u03c8_12\u27e9 + \u03b8/2", 0, 0);
  _style_gate_text(el);

  assert.equal(el.textContent, "|\u03c812\u27e9 + \u03b8/2");
  const tspans = [...el.querySelectorAll("tspan")];
  assert.deepEqual(
    tspans.map((t) => ({
      cls: t.getAttribute("class"),
      sub: t.getAttribute("baseline-shift"),
      text: t.textContent,
    })),
    [
      { cls: "qs-mathtext", sub: null, text: "\u03c8" },
      { cls: null, sub: "sub", text: "12" },
      { cls: "qs-mathtext", sub: null, text: "\u03b8" },
    ],
  );
});

test("_style_gate_text: handles underscore, quote, and empty-string edge cases", () => {
  // Non-trailing quote and plain digits
  const nonTrailing = text("a'b2", 0, 0);
  _style_gate_text(nonTrailing);
  assert.equal(nonTrailing.textContent, "a'b2");
  assert.deepEqual(
    [...nonTrailing.querySelectorAll("tspan")].map((t) => t.textContent),
    ["a", "b"],
  );

  // Double trailing quote: only the final quote becomes dagger
  const doubleQuote = text("T''", 0, 0);
  _style_gate_text(doubleQuote);
  assert.equal(doubleQuote.textContent, "T'\u2020");
  assert.deepEqual(
    [...doubleQuote.querySelectorAll("tspan")].map((t) => t.textContent),
    ["T", "\u2020"],
  );

  // Underscore without digits, trailing underscore, and double underscore before digits
  const underscores = text("a_b a__0 a_", 0, 0);
  _style_gate_text(underscores);
  assert.equal(underscores.textContent, "a_b a_0 a_");
  assert.deepEqual(
    [...underscores.querySelectorAll("tspan")].map((t) => ({
      sub: t.getAttribute("baseline-shift"),
      text: t.textContent,
    })),
    [
      { sub: null, text: "a" },
      { sub: null, text: "b" },
      { sub: null, text: "a" },
      { sub: "sub", text: "0" },
      { sub: null, text: "a" },
    ],
  );

  // Empty string produces no child nodes
  const empty = text("", 0, 0);
  _style_gate_text(empty);
  assert.equal(empty.childNodes.length, 0);
});

test("_style_gate_text: treats HTML/SVG markup in labels as literal text", () => {
  const payload = `<img src=x onerror=alert(1)> & <script>alert("xss")</script>`;
  const el = text(payload, 0, 0);
  _style_gate_text(el);

  // Only <tspan> elements should be created; no injected <img> or <script> nodes.
  const children = [...el.querySelectorAll("*")];
  assert.equal(
    children.every((node) => node.tagName.toLowerCase() === "tspan"),
    true,
  );
  assert.equal(el.querySelector("img"), null);
  assert.equal(el.querySelector("script"), null);
  assert.equal(el.textContent, payload);
});

test("qubitInput: renders subscript safely as text without innerHTML injection", () => {
  const payload = `<img src=x onerror=alert(1)>`;
  const el = qubitInput(40, 0, payload);

  assert.equal(el.querySelector("img"), null);
  const tspans = [...el.querySelectorAll("tspan")];
  assert.equal(tspans.length, 2);
  assert.equal(tspans[0].textContent, "\u03c8");
  assert.equal(tspans[1].textContent, payload);
});
