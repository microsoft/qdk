// Copyright (c) Microsoft Corporation.
// Licensed under the MIT license.

// Majorana controller tests — verify keyboard chords, error fallback and recovery, zoom clamping,
// disposal cleanup, accessibility, and responsive width scaling in JSDOM.

// @ts-check

import { JSDOM } from "jsdom";
import { afterEach, beforeEach, test } from "node:test";
import assert from "node:assert/strict";
import { Majorana } from "../../dist/ux/majorana/index.js";
import {
  MAJORANA_SCENE_SCALE,
  computeSceneWidths,
} from "../../dist/ux/majorana/app.js";
import { MAJORANA_ZOOM_LIMITS } from "../../dist/ux/majorana/state.js";

const INPUT = /** @type {const} */ ([
  [2, 2],
  [
    [
      ["Mzz", [0, 2]],
      ["Mx", [1]],
    ],
    [["Mxx", [0, 1]]],
    [["T-up", [3]]],
  ],
]);

/** @type {JSDOM} */
let jsdom;
/** @type {HTMLElement} */
let container;
/** @type {any[]} */
let controllers;
/** @type {Set<number>} */
let timers;
/** @type {Set<Function>} */
let motionListeners;
/** @type {Set<Element>} */
let observed;
/** @type {{ setTimeout: typeof setTimeout, clearTimeout: typeof clearTimeout }} */
let savedTimers;

beforeEach(() => {
  jsdom = new JSDOM(`<!doctype html><html><body></body></html>`);
  const { window } = jsdom;
  timers = new Set();
  motionListeners = new Set();
  observed = new Set();
  let nextTimerId = 1;
  savedTimers = {
    setTimeout: globalThis.setTimeout,
    clearTimeout: globalThis.clearTimeout,
  };
  // @ts-expect-error -- lightweight timer stub to track pending timeouts deterministically
  globalThis.setTimeout = () => {
    const id = nextTimerId++;
    timers.add(id);
    return id;
  };
  // @ts-expect-error -- lightweight timer stub
  globalThis.clearTimeout = (/** @type {number} */ id) => timers.delete(id);
  window.matchMedia = /** @type {any} */ (
    () => ({
      matches: false,
      addEventListener: (_type, fn) => motionListeners.add(fn),
      removeEventListener: (_type, fn) => motionListeners.delete(fn),
    })
  );
  globalThis.window = window;
  globalThis.document = window.document;
  globalThis.HTMLElement = window.HTMLElement;
  globalThis.HTMLInputElement = window.HTMLInputElement;
  globalThis.KeyboardEvent = window.KeyboardEvent;
  // @ts-expect-error -- lightweight ResizeObserver stub
  globalThis.ResizeObserver = class {
    observe(/** @type {Element} */ element) {
      observed.add(element);
    }
    disconnect() {
      observed.clear();
    }
  };
  container = document.createElement("div");
  document.body.appendChild(container);
  controllers = [];
});

afterEach(() => {
  for (const controller of controllers) {
    try {
      controller.dispose();
    } catch {
      // Already disposed by the test.
    }
  }
  globalThis.setTimeout = savedTimers.setTimeout;
  globalThis.clearTimeout = savedTimers.clearTimeout;
  // @ts-expect-error -- remove stub
  delete globalThis.ResizeObserver;
  jsdom.window.close();
});

/** @param {unknown} [input] @param {unknown} [options] */
function mount(input = INPUT, options) {
  // @ts-expect-error -- tests intentionally pass malformed inputs and unknown views
  const controller = Majorana(container, input, options);
  controllers.push(controller);
  return controller;
}

const root = () =>
  /** @type {HTMLElement} */ (container.querySelector(".qs-majorana-root"));
const scene = () =>
  /** @type {SVGSVGElement} */ (container.querySelector(".qs-majorana-scene"));
const selectedStep = () => Number(scene().dataset.selectedStep);
const zoom = () => Number(scene().dataset.zoom);
const button = (/** @type {string} */ label) =>
  /** @type {HTMLButtonElement} */ (
    container.querySelector(`button[aria-label="${label}"]`)
  );
const slider = () =>
  /** @type {HTMLInputElement} */ (
    container.querySelector('input[type="range"]')
  );

/**
 * @param {string} key
 * @param {KeyboardEventInit} [init]
 * @param {Element} [target]
 */
function press(key, init = {}, target = root()) {
  const event = new KeyboardEvent("keydown", {
    key,
    bubbles: true,
    cancelable: true,
    ...init,
  });
  target.dispatchEvent(event);
  return event;
}

test("shows one error banner for undrawable input, ignores controls, and recovers at step 0", () => {
  const controller = mount([[0, 2], []]);
  assert.equal(container.querySelectorAll('[role="alert"]').length, 1);
  for (const key of ["p", "ArrowRight", "ArrowUp", "ArrowDown"]) press(key);
  assert.equal(timers.size, 0);
  assert.throws(() => controller.setStep(1), RangeError);

  controller.updateInput(INPUT);
  assert.equal(container.querySelector('[role="alert"]'), null);
  assert.equal(selectedStep(), 0);
  assert.equal(zoom(), 1);

  controller.setStep(2);
  controller.updateInput([[2, 2], [[["Mx", [9]]]]]);
  assert.equal(container.querySelectorAll('[role="alert"]').length, 1);
  assert.equal(timers.size, 0);
  assert.throws(() => controller.setStep(1), RangeError);

  controller.updateInput(INPUT);
  assert.equal(container.querySelector('[role="alert"]'), null);
  assert.equal(selectedStep(), 0);
});

test("rejects oversized devices and defaults unknown views to Tetrons", () => {
  mount([[33, 1], []]);
  assert.equal(container.querySelectorAll('[role="alert"]').length, 1);

  const controller = mount(INPUT, { initialView: "Unknown" });
  assert.equal(scene().dataset.view, "Tetrons");
  controller.setView("Qubits");
  assert.equal(scene().dataset.view, "Qubits");
  // @ts-expect-error -- testing runtime fallback for an unknown view string
  controller.setView("Unknown");
  assert.equal(scene().dataset.view, "Tetrons");
});

test("clamps zoom between 0.25x and 8x and marks zoom buttons disabled at limits", () => {
  mount();
  for (let i = 0; i < 40; i++) press("ArrowUp");
  assert.equal(zoom(), MAJORANA_ZOOM_LIMITS.maximum);
  assert.equal(button("Zoom in").getAttribute("aria-disabled"), "true");
  button("Zoom in").click();
  assert.equal(zoom(), MAJORANA_ZOOM_LIMITS.maximum);

  for (let i = 0; i < 80; i++) button("Zoom out").click();
  assert.equal(zoom(), MAJORANA_ZOOM_LIMITS.minimum);
  assert.equal(button("Zoom out").getAttribute("aria-disabled"), "true");
  assert.equal(button("Zoom in").getAttribute("aria-disabled"), null);
});

test("leaves modified chords and slider arrow keys alone while handling widget shortcuts", () => {
  mount();
  for (const modifier of ["ctrlKey", "metaKey", "altKey"]) {
    for (const key of ["s", "f", "p", "t", "ArrowRight", "ArrowUp"]) {
      const event = press(key, { [modifier]: true });
      assert.equal(event.defaultPrevented, false, `${modifier}+${key}`);
    }
  }
  for (const key of ["ArrowUp", "ArrowDown", "ArrowLeft", "ArrowRight"]) {
    assert.equal(press(key, {}, slider()).defaultPrevented, false, key);
  }
  assert.equal(selectedStep(), 0);
  assert.equal(zoom(), 1);
  assert.equal(scene().dataset.view, "Tetrons");
  assert.equal(timers.size, 0);

  assert.equal(press("ArrowRight").defaultPrevented, true);
  assert.equal(selectedStep(), 1);
  press("t");
  assert.equal(scene().dataset.view, "Qubits");
  press("ArrowUp");
  assert.ok(zoom() > 1);
});

test("keeps focus on Previous and Next when reaching step bounds", () => {
  mount();
  const next = button("Next visualization step");
  next.focus();
  for (let i = 0; i < 5; i++) next.click();
  assert.equal(selectedStep(), 3);
  assert.equal(document.activeElement, next);
  assert.equal(next.getAttribute("aria-disabled"), "true");
  assert.equal(next.hasAttribute("disabled"), false);

  const previous = button("Previous visualization step");
  previous.focus();
  for (let i = 0; i < 5; i++) previous.click();
  assert.equal(selectedStep(), 0);
  assert.equal(document.activeElement, previous);
  assert.equal(previous.getAttribute("aria-disabled"), "true");
});

test("hides the drawing from assistive technology and announces each step", () => {
  const controller = mount();
  const status = () =>
    container.querySelector('[role="status"][aria-live="polite"]')?.textContent;
  assert.equal(scene().getAttribute("aria-hidden"), "true");
  assert.equal(scene().querySelector("[role], [aria-label]"), null);
  assert.equal(status(), "Tetrons view, step 0 of 3: idle");
  controller.setStep(1);
  assert.equal(
    status(),
    "Tetrons view, step 1 of 3: Mzz on Q0 and Q2; Mx on Q1",
  );
  controller.setView("Qubits");
  controller.setStep(3);
  assert.equal(status(), "Qubits view, step 3 of 3: T-up on Q3");
});

test("opens and closes keyboard help as a disclosure button", () => {
  mount();
  const help = button("Keyboard shortcuts");
  const panelId = help.getAttribute("aria-controls");
  assert.ok(panelId);
  const panel = /** @type {HTMLElement} */ (document.getElementById(panelId));
  assert.equal(help.getAttribute("aria-expanded"), "false");
  assert.equal(panel.hidden, true);

  help.click();
  assert.equal(help.getAttribute("aria-expanded"), "true");
  assert.equal(panel.hidden, false);

  assert.equal(press("Escape", {}, help).defaultPrevented, true);
  assert.equal(help.getAttribute("aria-expanded"), "false");
  assert.equal(panel.hidden, true);
  assert.equal(press("Escape").defaultPrevented, false);
});

test("dispose clears timers and listeners, and later calls throw", () => {
  const controller = mount();
  controller.setStep(2);
  button("Play visualization").click();
  assert.ok(timers.size > 0);
  assert.equal(observed.size, 1);
  assert.equal(motionListeners.size, 1);
  const widgetRoot = root();

  controller.dispose();
  assert.equal(timers.size, 0);
  assert.equal(observed.size, 0);
  assert.equal(motionListeners.size, 0);
  assert.equal(container.childElementCount, 0);
  assert.equal(press("ArrowRight", {}, widgetRoot).defaultPrevented, false);
  for (const call of [
    () => controller.dispose(),
    () => controller.setStep(0),
    () => controller.setView("Qubits"),
    () => controller.updateInput(INPUT),
    () => controller.updatePresentation({ showMzmLabels: true }),
  ]) {
    assert.throws(call, /disposed/);
  }
});

test("computeSceneWidths scrolls narrow containers and caps small grids", () => {
  const wideGrid = 400 + 2 * 380; // 2×3 device
  for (const availableWidth of [420, 600]) {
    const { componentWidth, sceneWidth } = computeSceneWidths(
      wideGrid,
      availableWidth,
      1,
    );
    assert.equal(componentWidth, availableWidth);
    assert.equal(sceneWidth, wideGrid * MAJORANA_SCENE_SCALE.minimum);
    assert.ok(sceneWidth > componentWidth);
  }

  const tiny = computeSceneWidths(400, 1600, 1);
  assert.equal(tiny.sceneWidth, 400 * MAJORANA_SCENE_SCALE.maximum);
  assert.ok(tiny.sceneWidth < tiny.componentWidth);

  const base = computeSceneWidths(wideGrid, 1200, 1);
  const zoomed = computeSceneWidths(wideGrid, 1200, 2);
  assert.equal(zoomed.sceneWidth, 2 * base.sceneWidth);
  const unbounded = computeSceneWidths(400 + 5 * 380, undefined, 1);
  assert.ok(unbounded.componentWidth >= unbounded.sceneWidth);
});
