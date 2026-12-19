import assert from "node:assert/strict";
import { test } from "node:test";
import { JSDOM } from "jsdom";
import { Layout } from "../../dist/ux/atoms/layout.js";

for (const showDottedPath of [true, false]) {
  test(`gotoStep uses only the last move for a qubit with ${showDottedPath ? "dotted" : "gradient"} trails`, (t) => {
    const jsdom = new JSDOM("<!doctype html><html><body></body></html>");
    globalThis.document = jsdom.window.document;
    t.after(() => jsdom.window.close());

    const layout = new Layout(
      {
        cols: 6,
        zones: [{ title: "Register", rows: 6, kind: "register" }],
      },
      {
        metadata: {},
        qubits: [[0, 0]],
        steps: [{ id: 0, ops: ["move(5, 5) 0", "move(5, 0) 0"] }],
      },
    );
    layout.showDottedPath = showDottedPath;
    layout.container.getAnimations = () => [];

    const qubit = layout.container.querySelector(".qs-atoms-qubit");
    assert.ok(qubit);
    const animate = t.mock.fn(() => ({
      finished: Promise.resolve({
        commitStyles() {},
        cancel() {},
      }),
    }));
    qubit.animate = animate;

    layout.gotoStep(1);

    const trails = layout.trackParent.querySelectorAll("line");
    assert.equal(trails.length, 1);
    assert.deepEqual(
      ["x1", "y1", "x2", "y2"].map((attr) => trails[0].getAttribute(attr)),
      ["5", "13", "5", "63"],
    );
    assert.equal(animate.mock.callCount(), 1);
    assert.deepEqual(animate.mock.calls[0].arguments[0], [
      { transform: "translate(5px, 13px)" },
      { transform: "translate(5px, 63px)" },
    ]);
  });
}
