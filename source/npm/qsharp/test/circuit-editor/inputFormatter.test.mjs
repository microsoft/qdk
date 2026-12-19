// Copyright (c) Microsoft Corporation.
// Licensed under the MIT license.

// @ts-check

import { JSDOM } from "jsdom";
import { afterEach, beforeEach, test } from "node:test";
import assert from "node:assert/strict";
import { qubitInput } from "../../dist/ux/circuit-vis/renderer/formatters/inputFormatter.js";
import { svgNS } from "../../dist/ux/circuit-vis/renderer/constants.js";
import { mathChars } from "../../dist/ux/circuit-vis/utils.js";

const origDocument = globalThis.document;
/** @type {JSDOM | null} */
let jsdom = null;

/** @param {JSDOM} dom */
function useDom(dom) {
  jsdom?.window.close();
  jsdom = dom;
  globalThis.document = dom.window.document;
  return dom.window;
}

beforeEach(() => useDom(new JSDOM()));
afterEach(() => {
  jsdom?.window.close();
  jsdom = null;
  globalThis.document = origDocument;
});

const { psi, rangle } = mathChars;
const psiTspan = `<tspan class="qs-mathtext">${psi}</tspan>`;

test("qubitInput: renders ket label with and without subscript", () => {
  assert.equal(
    qubitInput(40, 2, "0").innerHTML,
    `|${psiTspan}<tspan baseline-shift="sub" font-size="65%">0</tspan>${rangle}`,
  );
  assert.equal(qubitInput(40, 0).innerHTML, `|${psiTspan}${rangle}`);
  assert.equal(qubitInput(40, 0, "").innerHTML, `|${psiTspan}${rangle}`);
});

test("qubitInput: builds well-formed SVG DOM in strict XML/SVG documents", () => {
  const { document, XMLSerializer, DOMParser } = useDom(
    new JSDOM(`<svg xmlns="${svgNS}"></svg>`, { contentType: "image/svg+xml" }),
  );
  document.documentElement.append(qubitInput(40, 0, "0"), qubitInput(40, 1));
  const xml = new XMLSerializer().serializeToString(document.documentElement);
  const doc = new DOMParser().parseFromString(xml, "image/svg+xml");
  assert.equal(doc.querySelector("parsererror"), null);
});

test("qubitInput: renders markup payloads in subscript as literal text", () => {
  for (const markup of [
    `<img src='x' onerror="alert(1)">`,
    `</tspan><script>alert(1)</script>`,
    `&#60;img src=x onerror=alert(1)&#62;`,
    `a<!--b`,
  ]) {
    const el = qubitInput(40, 0, markup);
    assert.equal(el.textContent, `|${psi}${markup}${rangle}`);
    const spans = el.querySelectorAll("*");
    assert.equal(spans.length, 2);
    assert.equal(spans[0].outerHTML, psiTspan);
    assert.equal(spans[1].tagName, "tspan");
    assert.equal(spans[1].textContent, markup);
  }
});
