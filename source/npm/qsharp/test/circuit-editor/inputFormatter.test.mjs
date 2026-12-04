// Copyright (c) Microsoft Corporation.
// Licensed under the MIT license.

// @ts-check

import { JSDOM } from "jsdom";
import { afterEach, beforeEach, test } from "node:test";
import assert from "node:assert/strict";
import { qubitInput } from "../../dist/ux/circuit-vis/renderer/formatters/inputFormatter.js";
import {
  leftPadding,
  svgNS,
} from "../../dist/ux/circuit-vis/renderer/constants.js";
import { mathChars } from "../../dist/ux/circuit-vis/utils.js";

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

const psiTspan = `<tspan class="qs-mathtext">${mathChars.psi}</tspan>`;
/** @param {string} s */
const subTspan = (s) =>
  `<tspan baseline-shift="sub" font-size="65%">${s}</tspan>`;

test("qubitInput: renders ket label with subscript and expected attributes", () => {
  const el = qubitInput(40, 2, "0");

  assert.equal(el.tagName, "text");
  assert.equal(el.namespaceURI, svgNS);
  assert.equal(el.getAttribute("x"), leftPadding.toString());
  assert.equal(el.getAttribute("y"), "40");
  assert.equal(el.getAttribute("font-size"), "16");
  assert.equal(el.getAttribute("text-anchor"), "start");
  assert.equal(el.getAttribute("dominant-baseline"), "middle");
  assert.equal(el.getAttribute("data-wire"), "2");
  assert.equal(el.classList.contains("qs-maintext"), true);
  assert.equal(el.classList.contains("qs-qubit-label"), true);

  assert.equal(el.innerHTML, `|${psiTspan}${subTspan("0")}${mathChars.rangle}`);
  assert.equal(el.textContent, `|${mathChars.psi}0${mathChars.rangle}`);
  assert.equal(el.childNodes.length, 4);
  assert.equal(el.childNodes[0].nodeValue, "|");
  assert.equal(el.childNodes[1].namespaceURI, svgNS);
  assert.equal(el.childNodes[2].namespaceURI, svgNS);
  assert.equal(el.childNodes[3].nodeValue, mathChars.rangle);
});

test("qubitInput: renders ket label without subscript when omitted or empty", () => {
  for (const el of [qubitInput(40, 0), qubitInput(40, 0, "")]) {
    assert.equal(el.innerHTML, `|${psiTspan}${mathChars.rangle}`);
    assert.equal(el.textContent, `|${mathChars.psi}${mathChars.rangle}`);
    assert.equal(el.childNodes.length, 3);
    assert.equal(el.querySelectorAll("tspan").length, 1);
  }
});

test("qubitInput: wraps label in a source link with title when link is provided", () => {
  const linkEl = qubitInput(60, 1, "1", {
    href: "file:///test.qs#L1",
    title: "test.qs:1",
  });

  assert.equal(linkEl.tagName, "a");
  assert.equal(linkEl.namespaceURI, svgNS);
  assert.equal(linkEl.getAttribute("href"), "file:///test.qs#L1");
  assert.equal(linkEl.getAttribute("class"), "qs-circuit-source-link");
  assert.equal(linkEl.querySelector("title")?.textContent, "test.qs:1");

  const labelEl = linkEl.querySelector("text");
  assert.notEqual(labelEl, null);
  assert.equal(labelEl?.getAttribute("data-wire"), "1");
  assert.equal(
    labelEl?.innerHTML,
    `|${psiTspan}${subTspan("1")}${mathChars.rangle}`,
  );
});

test("qubitInput: builds well-formed SVG DOM without stray closing </tspan> in XML documents", () => {
  const xmlDom = new JSDOM(`<svg xmlns="${svgNS}"></svg>`, {
    contentType: "image/svg+xml",
  });
  const prevWindow = globalThis.window;
  const prevDocument = globalThis.document;
  const prevSVGElement = globalThis.SVGElement;
  try {
    globalThis.window = xmlDom.window;
    globalThis.document = xmlDom.window.document;
    globalThis.SVGElement = xmlDom.window.SVGElement;

    const svgRoot = xmlDom.window.document.documentElement;

    const withSub = qubitInput(40, 0, "0");
    svgRoot.appendChild(withSub);
    assert.equal(withSub.textContent, `|${mathChars.psi}0${mathChars.rangle}`);
    assert.equal(withSub.childNodes.length, 4);
    assert.equal(withSub.querySelectorAll("tspan").length, 2);

    const withoutSub = qubitInput(40, 1);
    svgRoot.appendChild(withoutSub);
    assert.equal(
      withoutSub.textContent,
      `|${mathChars.psi}${mathChars.rangle}`,
    );
    assert.equal(withoutSub.childNodes.length, 3);
    assert.equal(withoutSub.querySelectorAll("tspan").length, 1);

    const serialized = new xmlDom.window.XMLSerializer().serializeToString(
      svgRoot,
    );
    assert.equal(
      serialized.includes(
        `|${psiTspan}${subTspan("0")}${mathChars.rangle}</text>`,
      ),
      true,
    );
    assert.equal(
      serialized.includes(`|${psiTspan}${mathChars.rangle}</text>`),
      true,
    );
    const reparsed = new xmlDom.window.DOMParser().parseFromString(
      serialized,
      "image/svg+xml",
    );
    assert.equal(reparsed.querySelector("parsererror"), null);
  } finally {
    globalThis.window = prevWindow;
    globalThis.document = prevDocument;
    globalThis.SVGElement = prevSVGElement;
    xmlDom.window.close();
  }
});

test("qubitInput: renders markup payloads in subscript as literal text", () => {
  for (const markup of [
    `<img src='x' onerror="alert(1)">`,
    `</tspan><script>alert(1)</script>`,
    `&#60;img src=x onerror=alert(1)&#62;`,
    `a<!--b`,
  ]) {
    const el = qubitInput(40, 0, markup);
    assert.equal(
      el.textContent,
      `|${mathChars.psi}${markup}${mathChars.rangle}`,
      `textContent: ${markup}`,
    );

    const descendants = Array.from(el.querySelectorAll("*"));
    assert.equal(descendants.length, 2, `descendant count: ${markup}`);
    assert.equal(descendants[0].outerHTML, psiTspan);
    assert.equal(descendants[1].tagName, "tspan");
    assert.equal(descendants[1].namespaceURI, svgNS);
    assert.equal(descendants[1].getAttribute("baseline-shift"), "sub");
    assert.equal(descendants[1].getAttribute("font-size"), "65%");
    assert.equal(descendants[1].textContent, markup);
    assert.equal(descendants[1].childNodes.length, 1);
    assert.equal(descendants[1].firstChild?.nodeType, 3);
  }
});
