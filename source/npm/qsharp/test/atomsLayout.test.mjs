// Copyright (c) Microsoft Corporation.
// Licensed under the MIT license.

// @ts-check

import { test } from "node:test";
import assert from "node:assert/strict";
import { parseGate } from "../dist/ux/atoms/layout.js";

test("parseGate: parses single-qubit, multi-qubit, and parameterized gates", () => {
  assert.deepEqual(parseGate("sx 0"), {
    gate: "sx",
    qubits: [0],
    arg: undefined,
  });
  assert.deepEqual(parseGate("sx 0, 3, 4, 5"), {
    gate: "sx",
    qubits: [0, 3, 4, 5],
    arg: undefined,
  });
  assert.deepEqual(parseGate("cz 0, 1"), {
    gate: "cz",
    qubits: [0, 1],
    arg: undefined,
  });
  const rzSingle = parseGate("rz(1.570796) 0");
  assert.equal(rzSingle?.gate, "rz");
  assert.deepEqual(rzSingle?.qubits, [0]);
  assert.ok(rzSingle?.arg?.startsWith("1.57"));

  const rzMulti = parseGate("rz (0.5000) 2, 3, 4");
  assert.equal(rzMulti?.gate, "rz");
  assert.deepEqual(rzMulti?.qubits, [2, 3, 4]);
  assert.ok(rzMulti?.arg?.startsWith("0.50"));
});

test("parseGate: rejects malformed operations", () => {
  assert.equal(parseGate(""), undefined);
  assert.equal(parseGate("sx"), undefined);
  assert.equal(parseGate("rz(1.57 0"), undefined);
  assert.equal(parseGate("rz(1.57)0"), undefined);
  assert.equal(parseGate("sx abc"), undefined);
  assert.equal(parseGate("sx ,"), undefined);
});

test("parseGate: ignores trailing comma in qubit list", () => {
  assert.deepEqual(parseGate("sx 0, "), {
    gate: "sx",
    qubits: [0],
    arg: undefined,
  });
});

test("parseGate: rejects long repetitive inputs cleanly without backtracking hang", () => {
  assert.equal(parseGate("0".repeat(50_000) + "!"), undefined);
  assert.equal(parseGate("0(".repeat(25_000) + "!"), undefined);
  assert.equal(parseGate("a" + " ".repeat(50_000) + "!"), undefined);
});
