// Copyright (c) Microsoft Corporation.
// Licensed under the MIT license.

// Majorana controller tests — drive the widget through its controller, buttons, and keyboard in
// JSDOM with a fake clock, so playback, transitions, and disposal are deterministic. Also checks
// the pure scene-width calculation that keeps labels readable in narrow containers.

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

/** A minimal fake clock that replaces the global setTimeout and clearTimeout. */
class FakeClock {
  now = 0;
  nextId = 1;
  /** @type {Map<number, { due: number, callback: () => void }>} */
  timers = new Map();

  install() {
    this.saved = {
      setTimeout: globalThis.setTimeout,
      clearTimeout: globalThis.clearTimeout,
    };
    // @ts-expect-error -- test double for the global timer API
    globalThis.setTimeout = (/** @type {() => void} */ callback, delay = 0) => {
      const id = this.nextId++;
      this.timers.set(id, { due: this.now + delay, callback });
      return id;
    };
    // @ts-expect-error -- test double for the global timer API
    globalThis.clearTimeout = (/** @type {number} */ id) => {
      this.timers.delete(id);
    };
  }

  uninstall() {
    if (this.saved) {
      globalThis.setTimeout = this.saved.setTimeout;
      globalThis.clearTimeout = this.saved.clearTimeout;
    }
  }

  /** Runs every timer due within `ms`, including timers those timers schedule. */
  tick(/** @type {number} */ ms) {
    const end = this.now + ms;
    for (;;) {
      const next = [...this.timers.entries()]
        .filter(([, timer]) => timer.due <= end)
        .sort(([, a], [, b]) => a.due - b.due)[0];
      if (!next) break;
      const [id, timer] = next;
      this.timers.delete(id);
      this.now = timer.due;
      timer.callback();
    }
    this.now = end;
  }
}

/** A fake prefers-reduced-motion media query that records its listeners. */
class FakeMotionQuery {
  /** @type {Set<(event: { matches: boolean }) => void>} */
  listeners = new Set();
  constructor(/** @type {boolean} */ matches) {
    this.matches = matches;
  }
  addEventListener(
    /** @type {string} */ _type,
    /** @type {(event: { matches: boolean }) => void} */ listener,
  ) {
    this.listeners.add(listener);
  }
  removeEventListener(
    /** @type {string} */ _type,
    /** @type {(event: { matches: boolean }) => void} */ listener,
  ) {
    this.listeners.delete(listener);
  }
  change(/** @type {boolean} */ matches) {
    this.matches = matches;
    for (const listener of this.listeners) listener({ matches });
  }
}

/** A fake ResizeObserver that records which elements it observes. */
class FakeResizeObserver {
  /** @type {FakeResizeObserver[]} */
  static instances = [];
  /** @type {Set<Element>} */
  observed = new Set();
  constructor(/** @type {(entries: unknown[]) => void} */ callback) {
    this.callback = callback;
    FakeResizeObserver.instances.push(this);
  }
  observe(/** @type {Element} */ element) {
    this.observed.add(element);
  }
  disconnect() {
    this.observed.clear();
  }
  resize(/** @type {number} */ width) {
    this.callback([{ contentRect: { width } }]);
  }
}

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
/** @type {FakeClock} */
let clock;
/** @type {FakeMotionQuery} */
let motionQuery;
/** @type {HTMLElement} */
let container;
/** @type {any[]} */
let controllers;

beforeEach(() => {
  jsdom = new JSDOM(`<!doctype html><html><body></body></html>`);
  const { window } = jsdom;
  motionQuery = new FakeMotionQuery(false);
  window.matchMedia = () => motionQuery;
  globalThis.window = window;
  globalThis.document = window.document;
  globalThis.HTMLElement = window.HTMLElement;
  globalThis.HTMLInputElement = window.HTMLInputElement;
  globalThis.KeyboardEvent = window.KeyboardEvent;
  // @ts-expect-error -- test double
  globalThis.ResizeObserver = FakeResizeObserver;
  FakeResizeObserver.instances = [];
  clock = new FakeClock();
  clock.install();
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
  clock.uninstall();
  // @ts-expect-error -- remove the test double
  delete globalThis.ResizeObserver;
  jsdom.window.close();
});

/** @param {unknown} input @param {unknown} [options] */
function mount(input = INPUT, options) {
  // @ts-expect-error -- tests pass invalid inputs on purpose
  const controller = Majorana(container, input, options);
  controllers.push(controller);
  return controller;
}

const root = () =>
  /** @type {HTMLElement} */ (container.querySelector(".qs-majorana-root"));
const scene = () =>
  /** @type {SVGSVGElement} */ (container.querySelector(".qs-majorana-scene"));
const selectedStep = () => Number(scene().dataset.selectedStep);
const renderedStep = () => Number(scene().dataset.step);
const zoom = () => Number(scene().dataset.zoom);
const button = (/** @type {string} */ label) =>
  /** @type {HTMLButtonElement} */ (
    container.querySelector(`button[aria-label="${label}"]`)
  );
const playButton = () =>
  /** @type {HTMLButtonElement} */ (
    container.querySelector(
      'button[aria-label="Play visualization"], button[aria-label="Pause playback"]',
    )
  );
const status = () =>
  container.querySelector('[role="status"][aria-live="polite"]')?.textContent;
const slider = () =>
  /** @type {HTMLInputElement} */ (
    container.querySelector('input[type="range"]')
  );

/**
 * Dispatches a keydown on `target` (the widget root by default) and returns the event.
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

test("plays through every step, stops at the end, and wraps to step 0 on replay", () => {
  mount();
  assert.equal(selectedStep(), 0);
  playButton().click();
  assert.equal(playButton().getAttribute("aria-label"), "Pause playback");
  clock.tick(1000);
  assert.equal(selectedStep(), 1);
  clock.tick(2000);
  assert.equal(selectedStep(), 3);
  clock.tick(1000);
  assert.equal(renderedStep(), 3);
  assert.equal(playButton().getAttribute("aria-label"), "Play visualization");
  assert.equal(clock.timers.size, 0);

  press("p");
  assert.equal(selectedStep(), 0);
  clock.tick(1000);
  assert.equal(selectedStep(), 1);
  press("p");
  clock.tick(5000);
  assert.equal(selectedStep(), 1, "paused playback does not advance");
});

test("fades between manually selected steps and skips the fade for reduced motion", () => {
  const controller = mount();
  controller.setStep(2);
  assert.equal(selectedStep(), 2);
  assert.equal(scene().dataset.transition, "out");
  assert.equal(renderedStep(), 0);
  clock.tick(75);
  assert.equal(scene().dataset.transition, "in");
  assert.equal(renderedStep(), 2);
  clock.tick(75);
  assert.equal(scene().dataset.transition, "stable");

  controller.setStep(1);
  assert.equal(scene().dataset.transition, "out");
  motionQuery.change(true);
  assert.equal(scene().dataset.transition, "stable");
  assert.equal(renderedStep(), 1);
  assert.equal(clock.timers.size, 0);

  controller.setStep(3);
  assert.equal(scene().dataset.transition, "stable");
  assert.equal(renderedStep(), 3);
});

test("keeps steps within bounds", () => {
  const controller = mount();
  assert.throws(() => controller.setStep(4), RangeError);
  assert.throws(() => controller.setStep(-1), RangeError);
  assert.throws(() => controller.setStep(1.5), RangeError);
  press("ArrowLeft");
  assert.equal(selectedStep(), 0);
  controller.setStep(3);
  press("ArrowRight");
  assert.equal(selectedStep(), 3);
  press("ArrowLeft");
  assert.equal(selectedStep(), 2);
});

test("ignores playback, navigation, and zoom while no valid scene is shown", () => {
  const controller = mount([[0, 2], []]);
  assert.match(
    container.querySelector('[role="alert"]')?.textContent ?? "",
    /deviceSize\[0\]/,
  );
  for (const key of ["p", "ArrowRight", "ArrowUp", "ArrowDown"]) {
    press(key);
  }
  clock.tick(10_000);
  assert.equal(clock.timers.size, 0);
  assert.throws(() => controller.setStep(1), RangeError);

  controller.updateInput(INPUT);
  assert.equal(container.querySelector('[role="alert"]'), null);
  assert.equal(selectedStep(), 0);
  assert.equal(zoom(), 1);
});

test("keeps the last valid scene when an update fails, then recovers", () => {
  const controller = mount();
  controller.setStep(2);
  clock.tick(150);
  controller.updateInput([[2, 2], [[["Mx", [9]]]]]);
  assert.match(
    container.querySelector('[role="alert"]')?.textContent ?? "",
    /trace\[0\]\[0\]\.targets\[0\]/,
  );
  assert.equal(selectedStep(), 2, "the previous scene stays visible");

  controller.updateInput([[1, 1], [[["Mx", [0]]]]]);
  assert.equal(container.querySelector('[role="alert"]'), null);
  assert.equal(selectedStep(), 1, "the step is clamped to the new trace");
});

test("clamps zoom between 0.25x and 8x and marks zoom buttons disabled at the limits", () => {
  mount();
  for (let index = 0; index < 40; index++) press("ArrowUp");
  assert.equal(zoom(), MAJORANA_ZOOM_LIMITS.maximum);
  assert.equal(button("Zoom in").getAttribute("aria-disabled"), "true");
  button("Zoom in").click();
  assert.equal(zoom(), MAJORANA_ZOOM_LIMITS.maximum);

  for (let index = 0; index < 80; index++) button("Zoom out").click();
  assert.equal(zoom(), MAJORANA_ZOOM_LIMITS.minimum);
  assert.equal(button("Zoom out").getAttribute("aria-disabled"), "true");
  assert.equal(button("Zoom in").getAttribute("aria-disabled"), null);
});

test("leaves modified chords to the browser and host", () => {
  mount();
  for (const modifier of ["ctrlKey", "metaKey", "altKey"]) {
    for (const key of ["s", "f", "p", "t", "ArrowRight", "ArrowUp"]) {
      const event = press(key, { [modifier]: true });
      assert.equal(event.defaultPrevented, false, `${modifier}+${key}`);
    }
  }
  assert.equal(selectedStep(), 0);
  assert.equal(zoom(), 1);
  assert.equal(scene().dataset.view, "Tetrons");
  assert.equal(clock.timers.size, 0);
});

test("lets the step slider own its arrow keys", () => {
  mount();
  for (const key of ["ArrowUp", "ArrowDown", "ArrowLeft", "ArrowRight"]) {
    const event = press(key, {}, slider());
    assert.equal(event.defaultPrevented, false, key);
  }
  assert.equal(zoom(), 1);
  assert.equal(selectedStep(), 0);

  slider().value = "2";
  slider().dispatchEvent(new window.Event("input", { bubbles: true }));
  assert.equal(selectedStep(), 2);
});

test("handles unmodified shortcuts on the widget", () => {
  mount();
  const event = press("ArrowRight");
  assert.equal(event.defaultPrevented, true);
  assert.equal(selectedStep(), 1);
  press("t");
  assert.equal(scene().dataset.view, "Qubits");
  press("ArrowUp");
  assert.ok(zoom() > 1);
  assert.equal(press("x").defaultPrevented, false);
});

test("keeps focus on Previous and Next when they reach the first or last step", () => {
  mount();
  const next = button("Next visualization step");
  next.focus();
  for (let index = 0; index < 5; index++) next.click();
  assert.equal(selectedStep(), 3);
  assert.equal(document.activeElement, next);
  assert.equal(next.getAttribute("aria-disabled"), "true");
  assert.equal(next.hasAttribute("disabled"), false);

  const previous = button("Previous visualization step");
  previous.focus();
  for (let index = 0; index < 5; index++) previous.click();
  assert.equal(selectedStep(), 0);
  assert.equal(document.activeElement, previous);
  assert.equal(previous.getAttribute("aria-disabled"), "true");
});

test("hides the drawing from assistive technology and announces each step", () => {
  const controller = mount();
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

  const escape = press("Escape", {}, help);
  assert.equal(escape.defaultPrevented, true);
  assert.equal(help.getAttribute("aria-expanded"), "false");
  assert.equal(panel.hidden, true);
  assert.equal(
    press("Escape").defaultPrevented,
    false,
    "Escape passes through when closed",
  );

  help.click();
  help.click();
  assert.equal(panel.hidden, true);
});

test("gives each widget its own help panel id", () => {
  mount();
  const other = document.createElement("div");
  document.body.appendChild(other);
  // @ts-expect-error -- INPUT is a valid MajoranaInput
  controllers.push(Majorana(other, INPUT));
  const ids = [
    ...document.querySelectorAll(".qs-majorana-keyboard-help-panel"),
  ].map((panel) => panel.id);
  assert.equal(ids.length, 2);
  assert.notEqual(ids[0], ids[1]);
});

test("dispose clears timers and listeners, and later calls throw", () => {
  const controller = mount();
  controller.setStep(2);
  playButton().click();
  assert.ok(clock.timers.size > 0);
  const [observer] = FakeResizeObserver.instances;
  assert.equal(observer.observed.size, 1);
  assert.equal(motionQuery.listeners.size, 1);
  const widgetRoot = root();

  controller.dispose();
  assert.equal(clock.timers.size, 0);
  assert.equal(observer.observed.size, 0);
  assert.equal(motionQuery.listeners.size, 0);
  assert.equal(container.childElementCount, 0);
  assert.equal(
    press("ArrowRight", {}, widgetRoot).defaultPrevented,
    false,
    "the keydown listener is removed",
  );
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

test("re-renders when the container is resized", () => {
  mount();
  const before = scene().style.width;
  FakeResizeObserver.instances[0].resize(420);
  const card = /** @type {HTMLElement} */ (
    container.querySelector(".qs-majorana")
  );
  assert.equal(card.style.width, "420px");
  assert.notEqual(scene().style.width, "");
  assert.ok(parseFloat(scene().style.width) <= parseFloat(before));
});

test("narrow containers scroll instead of shrinking labels below the minimum scale", () => {
  const viewBoxWidth = 400 + 2 * 380; // 2×3 device
  for (const availableWidth of [420, 500, 600]) {
    const { componentWidth, sceneWidth } = computeSceneWidths(
      viewBoxWidth,
      availableWidth,
      1,
    );
    assert.equal(componentWidth, availableWidth);
    assert.equal(sceneWidth, viewBoxWidth * MAJORANA_SCENE_SCALE.minimum);
    assert.ok(sceneWidth > componentWidth, "the scene overflows and scrolls");
  }
});

test("small grids do not stretch beyond the maximum scale", () => {
  const { componentWidth, sceneWidth } = computeSceneWidths(400, 1600, 1);
  assert.equal(sceneWidth, 400 * MAJORANA_SCENE_SCALE.maximum);
  assert.ok(componentWidth <= 1600);
  assert.ok(sceneWidth < componentWidth);
});

test("scene width scales with zoom and fits large grids without a container width", () => {
  const viewBoxWidth = 400 + 5 * 380; // 6 columns
  const fitted = computeSceneWidths(viewBoxWidth, undefined, 1);
  assert.equal(fitted.sceneWidth, viewBoxWidth * MAJORANA_SCENE_SCALE.minimum);
  assert.ok(fitted.componentWidth >= fitted.sceneWidth);
  const zoomed = computeSceneWidths(viewBoxWidth, 1200, 2);
  assert.equal(
    zoomed.sceneWidth,
    2 * viewBoxWidth * MAJORANA_SCENE_SCALE.minimum,
  );
  assert.equal(zoomed.componentWidth, 1200);
});
