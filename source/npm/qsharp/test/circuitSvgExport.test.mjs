// Copyright (c) Microsoft Corporation.
// Licensed under the MIT License.

// @ts-check

import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { test } from "node:test";
import { JSDOM, VirtualConsole } from "jsdom";
import { h, render } from "preact";
import { draw } from "../dist/ux/circuit-vis/index.js";
import { KATEX_MAIN_REGULAR_GLYPHS } from "../dist/ux/circuit-vis/renderer/circuitSvgGlyphs.js";
import { Circuit } from "../dist/ux/circuit.js";
const XLINK_NS = "http://www.w3.org/1999/xlink";
const exportCoverageCircuit = JSON.parse(
  readFileSync(new URL("./svg-export.qsc", import.meta.url), "utf8"),
);

test("renderer export draws the view's geometry without changing the view or its zoom", async () => {
  await withDom(async (document) => {
    const circuit = representativeCircuit();
    const before = JSON.stringify(circuit);
    const { renderer, container } = drawCircuit(document, circuit);
    renderer.userSetZoomLevel(25);
    const mounted = container.querySelector("svg.qviz");
    const markup = container.innerHTML;
    const options = {
      title: "Parameterized Bell circuit",
      description: "A Bell circuit with an Rx gate and measurement.",
    };
    const exported = renderer.exportSvg(options);
    const first = exported.svg;
    const parsed = parseSvg(exported);

    assert.equal(first, renderer.exportSvg(options).svg);
    assert.equal(JSON.stringify(circuit), before);
    assert.equal(container.innerHTML, markup);
    assert.deepEqual(geometry(parsed), geometry(mounted));
    assert.equal(parsed.getAttribute("width"), mounted.getAttribute("width"));
    assert.equal(parsed.getAttribute("height"), mounted.getAttribute("height"));
    assert.equal(
      parsed.getAttribute("viewBox"),
      mounted.getAttribute("viewBox"),
    );
    assert.equal(parsed.getAttribute("style"), null);
    assert.match(first, /^<\?xml version="1\.0" encoding="UTF-8"\?>\n/);
    assert.doesNotMatch(first, /<text\b|@font-face/);
    assert.deepEqual(exported.missingGlyphs, []);
    assert.deepEqual(labelTexts(parsed), labelTexts(mounted));
    for (const use of parsed.querySelectorAll("use")) {
      const reference = use.getAttributeNS(XLINK_NS, "href") ?? "";
      assert.match(reference, /^#qdk-glyph-(?:main|math)-[0-9a-f]+$/);
      assert.ok(
        parsed.querySelector(`defs > path[id="${reference.slice(1)}"]`),
      );
    }
    assert.doesNotMatch(first, /QDKCircuitMain|QDKCircuitMath|var\(--/);
    assert.doesNotMatch(first, /gate-control|\sdata-[A-Za-z0-9_-]+=/);
    assert.equal(parsed.getAttribute("xmlns"), "http://www.w3.org/2000/svg");
    assert.equal(parsed.getAttribute("role"), "img");
    assert.equal(
      parsed.getAttribute("aria-labelledby"),
      "qdk-circuit-title qdk-circuit-description",
    );
    assert.equal(parsed.querySelector("title")?.textContent, options.title);
    assert.equal(
      parsed.querySelector("desc")?.textContent,
      options.description,
    );
    assert.equal(parsed.querySelector(".qdk-circuit-export-background"), null);
    assert.ok(parsed.querySelector(".oplus"));
    assert.ok(parsed.querySelector(".gate-measure"));
    assert.match(
      parsed.querySelector(".arg-button")?.textContent ?? "",
      /π\/2/,
    );
    assert.ok(container.querySelector("[data-location]"));
  });
});

test("renderer export leaves out source links, expand buttons and editor hooks", async () => {
  await withDom(async (document) => {
    const circuit = groupedCircuit();
    const source = { file: "Main.qs", line: 0, column: 0 };
    circuit.qubits[0].declarations = [source];
    circuit.componentGrid[1].components[0].metadata = { source };
    const container = document.createElement("div");
    document.body.appendChild(container);
    const renderer = draw({ version: 2, circuits: [circuit] }, container, {
      renderLocations: () => ({
        title: "Main.qs:1:1",
        href: "command:qsharp-vscode.open-source",
      }),
    });
    const svg = container.querySelector("svg.qviz");
    for (const selector of ["a", ".gate-control", "[data-location]"]) {
      assert.ok(svg.querySelector(selector), selector);
    }
    const before = container.innerHTML;

    const exported = renderer.exportSvg();
    const parsed = parseSvg(exported);
    assert.equal(parsed.querySelector("a,.gate-control"), null);
    assert.equal(parsed.querySelectorAll("title").length, 1);
    assert.doesNotMatch(exported.svg, /\sdata-[\w-]+=/);
    assert.deepEqual(geometry(parsed), geometry(svg));
    assert.equal(container.innerHTML, before);
  });
});

test("renderer export leaves out the editor's add-qubit row without editing the circuit", async () => {
  await withDom(async (document) => {
    // The editor drops the unused last qubit from its model after drawing it. The export still
    // shows the circuit as drawn.
    const circuit = () => {
      const circuit = representativeCircuit();
      circuit.qubits.push({ id: 2 });
      return circuit;
    };
    const { renderer: viewer } = drawCircuit(document, circuit());
    const container = document.createElement("div");
    document.body.appendChild(container);
    let edits = 0;
    const editor = draw({ version: 2, circuits: [circuit()] }, container, {
      editor: { editCallback: () => edits++ },
    });
    const mounted = container.querySelector("svg.qviz");
    const editsBeforeExport = edits;
    const expected = parseSvg(viewer.exportSvg());
    const exported = parseSvg(editor.exportSvg());

    assert.equal(edits, editsBeforeExport);
    assert.equal(exported.querySelector(".editor-overlay"), null);
    assert.equal(exported.querySelectorAll(".qs-qubit-label").length, 3);
    assert.ok(
      Number(mounted?.getAttribute("height")) >
        Number(expected.getAttribute("height")),
    );
    for (const name of ["width", "height", "viewBox"]) {
      assert.equal(
        exported.getAttribute(name),
        expected.getAttribute(name),
        name,
      );
    }
  });
});

test("standalone SWAP hitboxes do not become black rectangles in SVG viewers", async () => {
  await withDom(async (document) => {
    const circuit = representativeCircuit();
    circuit.componentGrid.push({
      components: [
        {
          kind: "unitary",
          gate: "SWAP",
          targets: [{ qubit: 0 }, { qubit: 1 }],
        },
      ],
    });
    const { renderer } = drawCircuit(document, circuit);
    const parsed = parseSvg(renderer.exportSvg());
    assert.ok(parsed.querySelector("rect.gate-swap"));
    assert.match(
      parsed.querySelector("style")?.textContent ?? "",
      /rect\.gate-swap\{fill:none;stroke:none\}/,
    );
  });
});

test("renderer export styles every circuit rule as the screen does in the light theme", async () => {
  // The light theme's variables, as on a page outside VS Code and Jupyter.
  const themeRule = Array.from(parseCss(readUx("qdk-theme.css"))).find((rule) =>
    rule.selectorText
      ?.split(",")
      .some((selector) => selector.trim() === ":root"),
  );
  const theme = new Map(
    Array.from(themeRule?.style ?? [], (name) => [
      name,
      themeRule.style.getPropertyValue(name).trim(),
    ]),
  );
  const circuitRule = Array.from(parseCss(readUx("qsharp-circuit.css"))).find(
    (rule) => rule.selectorText === ".qs-circuit",
  );
  const screen = declarationsBySelector(circuitRule?.cssRules ?? [], "&");
  assert.ok(screen.size > 0);

  await withDom(async (document) => {
    const { renderer } = drawCircuit(document, representativeCircuit());
    const css =
      parseSvg(renderer.exportSvg()).querySelector("style")?.textContent ?? "";
    const exported = declarationsBySelector(
      parseCss(css),
      ".qdk-circuit-export",
    );
    const probe = document.createElement("div").style;
    const normalize = (property, value) => {
      probe.setProperty(property, value);
      return probe.getPropertyValue(property);
    };

    const problems = [];
    for (const [selector, declarations] of screen) {
      if (isScreenOnly(selector)) {
        continue;
      }
      for (const [property, value] of declarations) {
        if (
          IGNORED_PROPERTIES.has(property) ||
          NOT_EXPORTED.has(`${selector} ${property}`)
        ) {
          continue;
        }
        const expected = normalize(
          property,
          resolveVariables(EXPORT_VALUES.get(value) ?? value, theme),
        );
        const actual = exported.get(selector)?.get(property);
        if (actual !== expected) {
          problems.push(
            `${selector} { ${property}: ${expected} }, but the export has ${actual ?? "none"}`,
          );
        }
      }
    }
    // To fix a problem, update buildStyle in circuitSvgDocument.ts, or if the export never draws
    // that part, add its class to SCREEN_ONLY_CLASSES below.
    assert.deepEqual(problems, []);
  });
});

// Classes of what only the interactive view draws: source links, expand and collapse buttons, the
// editor's drop zones, panels and run button, and the HTML around the circuit.
const SCREEN_ONLY_CLASSES = new Set([
  "qs-circuit-error",
  "qs-circuit-source-link",
  "edit-mode",
  "gate-expand",
  "gate-collapse",
  "dropzone-layer",
  "dropzone",
  "dropzone-full-wire",
  "shift-extend-ghost",
  "grab",
  "moving",
  "copying",
  "panel",
  "container",
  "edit-panel",
  "title",
  "block",
  "target-input",
  "controls-input",
  "parameters-input",
  "toolbox-panel",
  "toolbox-panel-svg",
  "ghost",
  "ghost-opacity",
  "svg-run-button",
  "svg-run-button-rect",
  "svg-run-button-text",
]);

// Properties a file doesn't use, and fonts: the export always draws labels with KaTeX's fonts, as
// glyph outlines or as text in the embedded fonts.
const IGNORED_PROPERTIES = new Set([
  "cursor",
  "pointer-events",
  "user-select",
  "font-family",
  "font-style",
]);

// What the export draws differently on purpose. A file has no page around it, so the circuit's
// main color is the file's own color, and what the screen fills with the page background is white.
// SVG 1.1 apps don't know `transparent`.
const EXPORT_VALUES = new Map([
  ["var(--main-color)", "currentColor"],
  ["var(--main-background)", "#fff"],
  ["transparent", "none"],
]);

// On screen `.gate text` always overrides this fill. In the export the class is also on argument
// outlines, whose own fill must win.
const NOT_EXPORTED = new Set([".arg-button fill"]);

function readUx(file) {
  return readFileSync(new URL(`../ux/${file}`, import.meta.url), "utf8");
}

function parseCss(css) {
  // jsdom reads nested rules after reporting an error for each, so its errors are dropped.
  const { document } = new JSDOM("<style></style>", {
    virtualConsole: new VirtualConsole(),
  }).window;
  const style = document.querySelector("style");
  if (style) {
    style.textContent = css;
  }
  return document.styleSheets[0].cssRules;
}

/** Each selector's declarations, without the `prefix` that scopes the rules to the circuit. */
function declarationsBySelector(rules, prefix) {
  const result = new Map();
  for (const rule of Array.from(rules)) {
    for (const part of rule.selectorText?.split(",") ?? []) {
      const selector = part
        .trim()
        .replace(prefix, "")
        .replace(/\s*>\s*/g, " > ")
        .trim();
      const declarations = result.get(selector) ?? new Map();
      for (const property of Array.from(rule.style)) {
        declarations.set(property, rule.style.getPropertyValue(property));
      }
      result.set(selector, declarations);
    }
  }
  return result;
}

function isScreenOnly(selector) {
  return (
    /:hover|:focus/.test(selector) ||
    Array.from(selector.matchAll(/\.([\w-]+)/g)).some(([, name]) =>
      SCREEN_ONLY_CLASSES.has(name),
    )
  );
}

/** Fills in each `var()` with the theme's value, or its fallback, as for VS Code's variables. */
function resolveVariables(value, theme) {
  const start = value.indexOf("var(");
  if (start < 0) {
    return value;
  }
  let end = start + 4;
  for (let depth = 1; depth > 0 && end < value.length; end++) {
    depth += value[end] === "(" ? 1 : value[end] === ")" ? -1 : 0;
  }
  const [name, ...fallback] = value.slice(start + 4, end - 1).split(",");
  const replacement = theme.get(name.trim()) ?? fallback.join(",").trim();
  return resolveVariables(
    value.slice(0, start) + replacement + value.slice(end),
    theme,
  );
}

test("renderer export preserves all supported gate forms and classical markers", async () => {
  await withDom(async (document) => {
    for (const renderDepth of [0, 999999]) {
      const container = document.createElement("div");
      document.body.appendChild(container);
      const before = JSON.stringify(exportCoverageCircuit);
      const renderer = draw(exportCoverageCircuit, container, { renderDepth });
      const mounted = container.querySelector("svg.qviz");
      const markup = container.innerHTML;
      const parsed = parseSvg(renderer.exportSvg());

      assert.deepEqual(geometry(parsed), geometry(mounted));
      assert.equal(container.innerHTML, markup);
      assert.equal(JSON.stringify(exportCoverageCircuit), before);
      for (const selector of [
        ".gate-unitary",
        ".oplus",
        "rect.gate-swap",
        ".control-dot",
        ".anti-control-dot",
        ".gate-measure",
        ".gate-ket",
        ".register-classical",
        ".classically-controlled-btn",
        ".arg-button",
      ]) {
        assert.ok(parsed.querySelector(selector), selector);
      }
      assert.equal(
        parsed.querySelector(".gate-control,.editor-overlay,a"),
        null,
      );
      assert.ok(parsed.textContent?.includes("U12†"));
      assert.ok(parsed.textContent?.includes("θ2 + π/4"));
      assert.equal(parsed.querySelectorAll(".qs-qubit-label").length, 4);
      container.remove();
    }
  });
});

test("renderer export lowers subscripts by the viewer's offset for each font size", async () => {
  await withDom(async (document) => {
    const container = document.createElement("div");
    document.body.appendChild(container);
    const renderer = draw(exportCoverageCircuit, container, {
      renderDepth: 999999,
    });
    const mounted = Array.from(container.querySelectorAll("svg.qviz text"));
    const exported = Array.from(
      parseSvg(renderer.exportSvg()).querySelectorAll("g > desc"),
    );

    // Chromium's `baseline-shift: sub` offsets for 16, 14, and 12 px labels.
    for (const [label, offset] of [
      ["|ψ12⟩", 6],
      ["U12†", 5],
      ["θ2 + π/4", 4.5],
      ["c3", 5],
    ]) {
      const y = Number(
        mounted.find((text) => text.textContent === label)?.getAttribute("y"),
      );
      const glyphs = Array.from(
        exported
          .find((description) => description.textContent === label)
          ?.parentElement?.querySelectorAll("use") ?? [],
        (use) => {
          const [, scale, glyphY] =
            /^matrix\((\S+) 0 0 \S+ \S+ (\S+)\)$/.exec(
              use.getAttribute("transform") ?? "",
            ) ?? [];
          return { scale: Number(scale), y: Number(glyphY) };
        },
      );
      const subscriptScale = Math.min(...glyphs.map((glyph) => glyph.scale));
      const subscripts = glyphs.filter(
        (glyph) => glyph.scale === subscriptScale,
      );
      assert.ok(subscripts.length > 0, label);
      for (const glyph of subscripts) {
        // Each run is centered on its KaTeX_Main x-height (442 units).
        const shift = glyph.y - y - (442 * glyph.scale) / 2;
        assert.equal(Number(shift.toFixed(3)), offset, label);
      }
    }
  });
});

test("conditional ket labels draw U+3009 with the KaTeX bracket", async () => {
  await withDom(async (document) => {
    const container = document.createElement("div");
    document.body.appendChild(container);
    const renderer = draw(exportCoverageCircuit, container, {
      renderDepth: 999999,
    });
    const parsed = parseSvg(renderer.exportSvg());
    const label = Array.from(parsed.querySelectorAll("g > desc")).find(
      (description) => description.textContent === "if: c3 = |1\u3009",
    )?.parentElement;

    assert.equal(parsed.querySelector("text"), null);
    assert.equal(
      label?.lastElementChild?.getAttributeNS(XLINK_NS, "href"),
      "#qdk-glyph-main-27e9",
    );
    assert.ok(container.textContent?.includes("if: c3 = |1\u3009"));
  });
});

test("measurement basis labels export as white KaTeX outlines", async () => {
  await withDom(async (document) => {
    const { renderer } = drawCircuit(document, {
      qubits: [
        { id: 0, numResults: 1 },
        { id: 1, numResults: 1 },
      ],
      componentGrid: [
        {
          components: [
            {
              kind: "measurement",
              gate: "MX",
              qubits: [{ qubit: 0 }],
              results: [{ qubit: 0, result: 0 }],
            },
            {
              kind: "measurement",
              gate: "MZ",
              qubits: [{ qubit: 1 }],
              results: [{ qubit: 1, result: 0 }],
            },
          ],
        },
      ],
    });
    const parsed = parseSvg(renderer.exportSvg());

    assert.equal(parsed.querySelector("text"), null);
    assert.deepEqual(
      Array.from(parsed.querySelectorAll("g.measurement-basis"), (label) => [
        label.querySelector("desc")?.textContent,
        label.getAttribute("fill"),
        label.querySelector("use")?.getAttributeNS(XLINK_NS, "href"),
      ]),
      [
        ["X", "#fff", "#qdk-glyph-main-58"],
        ["Z", "#fff", "#qdk-glyph-main-5a"],
      ],
    );
  });
});

test("joint measurement labels export as outlines that end where the screen aligns them", async () => {
  await withDom(async (document) => {
    const { renderer, container } = drawCircuit(document, {
      qubits: [{ id: 0 }, { id: 1 }, { id: 2, numResults: 1 }],
      componentGrid: [
        {
          components: [
            {
              kind: "measurement",
              gate: "MZY",
              qubits: [{ qubit: 0 }, { qubit: 2 }],
              results: [{ qubit: 2, result: 0 }],
            },
          ],
        },
      ],
    });
    const exported = renderer.exportSvg();
    const parsed = parseSvg(exported);

    assert.deepEqual(exported.missingGlyphs, []);
    assert.equal(parsed.querySelector("text"), null);
    assert.ok(parsed.querySelector(".measurement-connector"));
    const labels = Array.from(parsed.querySelectorAll("g.measurement-basis"));
    assert.deepEqual(
      labels.map((label) => label.querySelector("desc")?.textContent),
      ["Z0Y2", "Z0Y2"],
    );
    // On screen each label is right-aligned on its x, so its last glyph must end there.
    const anchors = Array.from(
      container.querySelectorAll("text.measurement-basis"),
      (text) => Number(text.getAttribute("x")),
    );
    labels.forEach((label, i) => {
      const last = Array.from(label.querySelectorAll("use")).at(-1);
      const [scale, , , , x] = (last?.getAttribute("transform") ?? "")
        .match(/[-\d.]+/g)
        ?.map(Number) ?? [NaN];
      const codePoint = parseInt(
        last?.getAttributeNS(XLINK_NS, "href")?.split("-").at(-1) ?? "",
        16,
      );
      const end = x + KATEX_MAIN_REGULAR_GLYPHS.glyphs[codePoint][0] * scale;
      assert.ok(
        Math.abs(end - anchors[i]) < 0.01,
        `label ${i} ends at ${end}, not ${anchors[i]}`,
      );
    });
  });
});

test("renderer export keeps labels with unsupported characters as complete text", async () => {
  await withDom(async (document) => {
    const circuit = singleQubitCircuit("Opération");
    circuit.componentGrid.push(singleQubitCircuit("H").componentGrid[0]);
    const { renderer } = drawCircuit(document, circuit);
    const exported = renderer.exportSvg();
    const parsed = parseSvg(exported);

    assert.deepEqual(
      Array.from(parsed.querySelectorAll("text"), (text) => text.textContent),
      ["Opération"],
    );
    assert.deepEqual(exported.missingGlyphs, ["é"]);
    assert.doesNotMatch(exported.svg, /\sdata-[\w-]+=/);
    assert.match(exported.svg, /@font-face\{font-family:"KaTeX_Main";/);
    assert.match(exported.svg, /@font-face\{font-family:"KaTeX_Math";/);
    assert.ok(labelTexts(parsed).includes("H"));
    assert.ok(parsed.querySelector("use"));
  });
});

test("renderer export collapses label white space like browsers", async () => {
  await withDom(async (document) => {
    const { renderer } = drawCircuit(
      document,
      singleQubitCircuit(" loop: 0..\r\n\tn - 1 "),
    );
    const parsed = parseSvg(renderer.exportSvg());
    const label = Array.from(parsed.querySelectorAll("g > desc")).find(
      (description) => description.textContent === "loop: 0.. n - 1",
    );

    assert.equal(parsed.querySelector("text"), null);
    assert.equal(
      label?.parentElement?.querySelectorAll("use").length,
      "loop:0..n-1".length,
    );
  });
});

test("renderer export escapes labels and accessible titles", async () => {
  await withDom(async (document) => {
    const { renderer } = drawCircuit(document, singleQubitCircuit("<A&B>"));
    const exported = renderer.exportSvg({ title: "A & B" });
    assert.match(exported.svg, /&lt;/);
    assert.match(exported.svg, /&amp;/);
    const parsed = parseSvg(exported);
    assert.equal(parsed.textContent?.includes("<A&B>"), true);
    assert.equal(parsed.querySelector("title")?.textContent, "A & B");
  });
});

test("renderer export rejects invalid XML characters instead of saving a broken SVG", async () => {
  await withDom(async (document) => {
    for (const label of ["bad\u0000label", "bad\uD800label"]) {
      const { renderer } = drawCircuit(document, singleQubitCircuit(label));
      assert.throws(() => renderer.exportSvg(), /invalid XML character/);
    }

    const { renderer } = drawCircuit(document, singleQubitCircuit("H"));
    assert.throws(
      () => renderer.exportSvg({ title: "bad\u0000title" }),
      /invalid XML character/,
    );
  });
});

test("renderer export preserves the current expansion state", async () => {
  await withDom(async (document) => {
    const container = document.createElement("div");
    document.body.appendChild(container);
    const renderer = draw(
      {
        version: 2,
        circuits: [groupedCircuit()],
      },
      container,
    );

    assert.equal(
      parseSvg(renderer.exportSvg()).textContent?.includes("ChildH"),
      false,
    );
    const expand = container.querySelector(".gate-expand");
    assert.ok(expand);
    expand.dispatchEvent(new document.defaultView.Event("click"));

    assert.equal(
      parseSvg(renderer.exportSvg()).textContent?.includes("ChildH"),
      true,
    );
  });
});

test("notebook SVGs keep a transparent canvas, glyphs and colors without a stylesheet", async () => {
  await withDom(async (document) => {
    const { renderer } = drawCircuit(document, representativeCircuit());
    const svg = parseSvg(renderer.exportSvg({ inlineStyles: true }));
    assert.equal(svg.querySelector("style, text"), null);
    assert.ok(svg.querySelector(".qs-qubit-label use"));
    assert.equal(svg.style.backgroundColor, "");
    assert.equal(svg.querySelector(".qubit-wire").style.stroke, "currentcolor");
    assert.equal(
      svg.querySelector(".gate-measure").style.fill,
      "rgb(0, 95, 184)",
    );
    assert.equal(svg.querySelector(".oplus circle").style.strokeWidth, "2");
  });
});

test("notebook redraws preserve expansion and zoom without zooming the SVG export", async () => {
  await withDom(async (document) => {
    const host = document.createElement("div");
    document.body.appendChild(host);
    /** @type {string[]} */
    const snapshots = [];
    /** @type {import("../dist/ux/circuit.js").CircuitViewProps["viewState"]} */
    let viewState;
    const mount = async () => {
      render(
        h(Circuit, {
          circuit: groupedCircuit(),
          viewState,
          onRender: (renderer) => {
            viewState = renderer.viewState;
            snapshots.push(renderer.exportSvg({ inlineStyles: true }).svg);
          },
        }),
        host,
      );
      await waitFor(() => host.querySelector("#qs-circuit-zoom") !== null);
    };
    await mount();
    assert.doesNotMatch(snapshots[0], /ChildH/);
    const zoom = host.querySelector("#qs-circuit-zoom");
    zoom.value = "50";
    zoom.dispatchEvent(
      new document.defaultView.Event("input", { bubbles: true }),
    );
    host
      .querySelector(".gate-expand")
      .dispatchEvent(new document.defaultView.Event("click"));
    assert.match(snapshots[1], /ChildH/);
    render(null, host);
    await mount();
    assert.equal(host.querySelector("#qs-circuit-zoom").value, "50");
    assert.equal(snapshots[2], snapshots[1]);
    host
      .querySelector(".gate-collapse")
      .dispatchEvent(new document.defaultView.Event("click"));
    assert.equal(snapshots[3], snapshots[0]);
    render(null, host);
  });
});

test("Circuit exports through its host callback", async () => {
  await withDom(async (document) => {
    const host = document.createElement("div");
    document.body.appendChild(host);
    /** @type {{ contents: string; suggestedName: string } | undefined} */
    let saved;
    render(
      h(Circuit, {
        title: "Bell pair",
        circuit: representativeCircuit(),
        onExportSvg: (contents, suggestedName) => {
          saved = { contents, suggestedName };
        },
      }),
      host,
    );

    await waitFor(() => host.querySelector("button")?.disabled === false);
    const button = host.querySelector("button");
    assert.equal(button?.textContent, "Export as SVG");
    button?.click();
    await waitFor(() => saved !== undefined);

    assert.equal(saved?.suggestedName, "bell-pair.svg");
    const parsed = parseSvg({ svg: saved?.contents ?? "" });
    assert.equal(parsed.querySelector("title")?.textContent, "Bell pair");
    assert.equal(host.querySelector(".qs-circuit-export-notice"), null);
    render(null, host);
  });
});

test("Circuit reports labels that remain text after export", async () => {
  await withDom(async (document) => {
    const host = document.createElement("div");
    document.body.appendChild(host);
    render(
      h(Circuit, {
        circuit: singleQubitCircuit("Opération"),
        onExportSvg: () => {},
      }),
      host,
    );

    await waitFor(() => host.querySelector("button")?.disabled === false);
    host.querySelector("button")?.click();
    await waitFor(
      () => host.querySelector(".qs-circuit-export-notice") !== null,
    );

    assert.match(
      host.querySelector(".qs-circuit-export-notice")?.textContent ?? "",
      /\(U\+00E9\)/,
    );
    render(null, host);
  });
});

test("Circuit clears export messages when its circuit changes", async () => {
  await withDom(async (document) => {
    // A viewer draws each new circuit from scratch, while an editor updates its circuit in place.
    for (const editor of [undefined, { editCallback: () => {} }]) {
      const host = document.createElement("div");
      document.body.appendChild(host);
      let saveError;
      const show = (gate) =>
        render(
          h(Circuit, {
            circuit: singleQubitCircuit(gate),
            editor,
            onExportSvg: () => {
              if (saveError !== undefined) {
                throw saveError;
              }
            },
          }),
          host,
        );
      const exportAndWaitFor = async (selector) => {
        await waitFor(() => host.querySelector("button")?.disabled === false);
        host.querySelector("button")?.click();
        await waitFor(() => host.querySelector(selector) !== null);
      };

      show("Opération");
      await exportAndWaitFor(".qs-circuit-export-notice");
      show("H");
      await waitFor(
        () => host.querySelector(".qs-circuit-export-notice") === null,
      );

      saveError = new Error("The save failed.");
      await exportAndWaitFor(".qs-circuit-export-error");
      show("X");
      await waitFor(
        () => host.querySelector(".qs-circuit-export-error") === null,
      );
      render(null, host);
    }
  });
});

test("Circuit clears export messages when an edit in the editor changes the circuit", async () => {
  await withDom(async (document, window) => {
    const host = document.createElement("div");
    document.body.appendChild(host);
    const circuit = singleQubitCircuit("Opération");
    circuit.componentGrid.push(...groupedCircuit().componentGrid);
    render(
      h(Circuit, {
        circuit,
        editor: { editCallback: () => {} },
        onExportSvg: () => {},
      }),
      host,
    );
    await waitFor(() => host.querySelector("button")?.disabled === false);
    host.querySelector("button")?.click();
    await waitFor(
      () => host.querySelector(".qs-circuit-export-notice") !== null,
    );

    // Expanding a group redraws the editor but leaves the circuit as it was.
    host
      .querySelector(".gate-expand")
      ?.dispatchEvent(new window.Event("click"));
    assert.ok(host.querySelector(".gate-collapse"));
    await new Promise((resolve) => setTimeout(resolve, 20));
    assert.ok(host.querySelector(".qs-circuit-export-notice"));

    host
      .querySelector('svg.qviz [data-location="0,0"] .gate-unitary')
      ?.dispatchEvent(
        new window.MouseEvent("contextmenu", {
          bubbles: true,
          cancelable: true,
        }),
      );
    const toggleAdjoint = Array.from(
      document.querySelectorAll(".context-menu-option"),
    ).find((option) => option.textContent === "Toggle Adjoint");
    assert.ok(toggleAdjoint);
    toggleAdjoint.click();
    await waitFor(
      () => host.querySelector(".qs-circuit-export-notice") === null,
    );
    render(null, host);
  });
});

test("Circuit bounds host export filenames for long titles", async () => {
  await withDom(async (document) => {
    const host = document.createElement("div");
    document.body.appendChild(host);
    let suggestedName;
    render(
      h(Circuit, {
        title: "a".repeat(200),
        circuit: singleQubitCircuit("H"),
        onExportSvg: (_contents, name) => {
          suggestedName = name;
        },
      }),
      host,
    );

    await waitFor(() => host.querySelector("button")?.disabled === false);
    host.querySelector("button")?.click();
    await waitFor(() => suggestedName !== undefined);

    assert.equal(suggestedName?.length, 128);
    assert.equal(suggestedName?.endsWith(".svg"), true);
    render(null, host);
  });
});

test("Circuit avoids Windows reserved device names in export filenames", async () => {
  await withDom(async (document) => {
    const host = document.createElement("div");
    document.body.appendChild(host);
    for (const [title, expectedName] of [
      ["CON", "quantum-circuit.svg"],
      ["PRN", "quantum-circuit.svg"],
      ["AUX", "quantum-circuit.svg"],
      ["NUL", "quantum-circuit.svg"],
      ["COM1", "quantum-circuit.svg"],
      ["LPT9", "quantum-circuit.svg"],
      ["Con.details", "quantum-circuit.svg"],
      ["Control", "control.svg"],
      ["COM10", "com10.svg"],
    ]) {
      let suggestedName;
      render(
        h(Circuit, {
          title,
          circuit: singleQubitCircuit("H"),
          onExportSvg: (_contents, name) => {
            suggestedName = name;
          },
        }),
        host,
      );

      await waitFor(() => host.querySelector("button")?.disabled === false);
      host.querySelector("button")?.click();
      await waitFor(() => suggestedName !== undefined);

      assert.equal(suggestedName, expectedName, title);
      render(null, host);
    }
  });
});

test("Circuit downloads in browser hosts without a save callback", async () => {
  await withDom(async (document, window) => {
    const host = document.createElement("div");
    document.body.appendChild(host);
    let downloadedName;
    let revokedUrl;
    window.URL.createObjectURL = () => "blob:qdk-circuit";
    window.URL.revokeObjectURL = (url) => {
      revokedUrl = url;
    };
    const originalClick = window.HTMLAnchorElement.prototype.click;
    window.HTMLAnchorElement.prototype.click = function () {
      downloadedName = this.download;
    };

    try {
      render(
        h(Circuit, {
          title: "Browser circuit",
          circuit: singleQubitCircuit("H"),
        }),
        host,
      );
      await waitFor(() => host.querySelector("button")?.disabled === false);
      host.querySelector("button")?.click();
      await waitFor(() => downloadedName !== undefined);
      await waitFor(() => revokedUrl !== undefined);

      assert.equal(downloadedName, "browser-circuit.svg");
      assert.equal(revokedUrl, "blob:qdk-circuit");
    } finally {
      window.HTMLAnchorElement.prototype.click = originalClick;
      render(null, host);
    }
  });
});

function representativeCircuit() {
  return {
    qubits: [{ id: 0, numResults: 1 }, { id: 1 }],
    componentGrid: [
      {
        components: [
          {
            kind: "unitary",
            gate: "H",
            targets: [{ qubit: 0 }],
          },
        ],
      },
      {
        components: [
          {
            kind: "unitary",
            gate: "X",
            controls: [{ qubit: 0 }],
            targets: [{ qubit: 1 }],
          },
        ],
      },
      {
        components: [
          {
            kind: "unitary",
            gate: "Rx",
            args: ["π/2"],
            targets: [{ qubit: 1 }],
          },
        ],
      },
      {
        components: [
          {
            kind: "measurement",
            gate: "Measure",
            qubits: [{ qubit: 0 }],
            results: [{ qubit: 0, result: 0 }],
          },
        ],
      },
    ],
  };
}

function groupedCircuit() {
  return {
    qubits: [{ id: 0 }],
    componentGrid: [
      {
        components: [
          {
            kind: "unitary",
            gate: "Group",
            targets: [{ qubit: 0 }],
            children: [
              {
                components: [
                  {
                    kind: "unitary",
                    gate: "ChildH",
                    targets: [{ qubit: 0 }],
                  },
                ],
              },
            ],
          },
        ],
      },
      {
        components: [
          {
            kind: "unitary",
            gate: "X",
            targets: [{ qubit: 0 }],
          },
        ],
      },
    ],
  };
}

function singleQubitCircuit(gate) {
  return {
    qubits: [{ id: 0 }],
    componentGrid: [
      {
        components: [
          {
            kind: "unitary",
            gate,
            targets: [{ qubit: 0 }],
          },
        ],
      },
    ],
  };
}

/** Parses the SVG file of a circuit export. */
function parseSvg({ svg }) {
  return new JSDOM(svg, {
    contentType: "image/svg+xml",
  }).window.document.documentElement;
}

function drawCircuit(document, circuit) {
  const container = document.createElement("div");
  document.body.appendChild(container);
  const renderer = draw({ version: 2, circuits: [circuit] }, container);
  return { renderer, container };
}

function geometry(svg) {
  return Array.from(svg.querySelectorAll("*"))
    .filter(
      (element) =>
        ["line", "rect", "circle", "path"].includes(element.localName) &&
        !element.closest(".gate-control,.editor-overlay,defs"),
    )
    .map((element) => ({
      tag: element.localName,
      attributes: Array.from(element.attributes)
        .filter((attribute) => !attribute.name.startsWith("data-"))
        .map((attribute) => [attribute.name, attribute.value]),
    }));
}

// Label text from live text or from the descriptions of outlined labels.
function labelTexts(svg) {
  return Array.from(svg.querySelectorAll("text, g > desc"))
    .filter((element) => !element.closest(".gate-control,.editor-overlay"))
    .map((element) => element.textContent.replace(/[\t\n\r ]+/g, " ").trim());
}

async function withDom(callback) {
  const jsdom = new JSDOM("<!doctype html><html><body></body></html>", {
    pretendToBeVisual: true,
  });
  const previous = {
    window: globalThis.window,
    document: globalThis.document,
    Node: globalThis.Node,
    HTMLElement: globalThis.HTMLElement,
    SVGElement: globalThis.SVGElement,
    XMLSerializer: globalThis.XMLSerializer,
  };
  globalThis.window = jsdom.window;
  globalThis.document = jsdom.window.document;
  globalThis.Node = jsdom.window.Node;
  globalThis.HTMLElement = jsdom.window.HTMLElement;
  globalThis.SVGElement = jsdom.window.SVGElement;
  globalThis.XMLSerializer = jsdom.window.XMLSerializer;
  try {
    await callback(jsdom.window.document, jsdom.window);
  } finally {
    for (const [name, value] of Object.entries(previous)) {
      if (value === undefined) {
        delete globalThis[name];
      } else {
        globalThis[name] = value;
      }
    }
    jsdom.window.close();
  }
}

async function waitFor(predicate) {
  for (let attempt = 0; attempt < 100; attempt++) {
    if (predicate()) {
      return;
    }
    await new Promise((resolve) => setTimeout(resolve, 10));
  }
  throw new Error("Timed out waiting for the circuit UI.");
}
