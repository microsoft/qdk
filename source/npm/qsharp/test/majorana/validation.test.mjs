// Copyright (c) Microsoft Corporation.
// Licensed under the MIT license.

// Majorana validation tests — every error code reports the exact input path, steps reject
// operations that share a qubit or a linear island, and oversized or very large inputs fail fast
// with short messages.

// @ts-check

import { test } from "node:test";
import assert from "node:assert/strict";
import {
  MAJORANA_DEVICE_LIMITS,
  MajoranaValidationError,
  validateMajoranaInput,
  validateMajoranaOptions,
  validateMajoranaPresentationOptions,
} from "../../dist/ux/majorana/validation.js";

/**
 * Asserts that `run` throws a MajoranaValidationError with `code` at `path`.
 * @param {() => unknown} run
 * @param {string} code
 * @param {string} path
 */
function assertInvalid(run, code, path) {
  assert.throws(run, (error) => {
    assert.ok(error instanceof MajoranaValidationError);
    assert.equal(error.code, code);
    assert.equal(error.path, path);
    assert.ok(error.message.startsWith(`${path}: `), error.message);
    return true;
  });
}

/**
 * @param {unknown} deviceSize
 * @param {unknown} trace
 */
const validate = (deviceSize, trace) =>
  validateMajoranaInput([deviceSize, trace]);

test("accepts a valid input and reads deviceSize as [rows, columns]", () => {
  const result = validate(
    [2, 3],
    [[["Mx", [0]]], [["Mzz", [2, 5]]], [["Mxx", [3, 4]]]],
  );
  assert.deepEqual(result.device, {
    tetronRows: 2,
    tetronColumns: 3,
    qubitCount: 6,
  });
  assert.equal(result.trace.length, 3);
});

test("rejects input that is not [deviceSize, trace]", () => {
  assertInvalid(
    () => validateMajoranaInput({}),
    "invalid-input-shape",
    "input",
  );
  assertInvalid(
    () => validateMajoranaInput([[1, 1]]),
    "invalid-input-shape",
    "input",
  );
});

test("reports invalid rows at deviceSize[0] and columns at deviceSize[1]", () => {
  assertInvalid(
    () => validate([1], [[["Mx", [0]]]]),
    "invalid-device-size",
    "deviceSize",
  );
  for (const rows of [0, -1, 1.5, "2", Number.NaN]) {
    assertInvalid(
      () => validate([rows, 2], [[["Mx", [0]]]]),
      "invalid-device-size",
      "deviceSize[0]",
    );
  }
  for (const columns of [0, 2.5, null]) {
    assertInvalid(
      () => validate([2, columns], [[["Mx", [0]]]]),
      "invalid-device-size",
      "deviceSize[1]",
    );
  }
  assert.throws(
    () => validate("2x2", [[["Mx", [0]]]]),
    /expected \[tetronRows, tetronColumns\]/,
  );
});

test("rejects devices larger than the interactive limits", () => {
  const { maxDimension, maxQubits } = MAJORANA_DEVICE_LIMITS;
  assert.equal(maxDimension, 32);
  assert.equal(maxQubits, 256);
  assertInvalid(
    () => validate([maxDimension + 1, 1], [[["Mx", [0]]]]),
    "invalid-device-size",
    "deviceSize[0]",
  );
  assertInvalid(
    () => validate([1, 1e9], [[["Mx", [0]]]]),
    "invalid-device-size",
    "deviceSize[1]",
  );
  assertInvalid(
    () => validate([16, 17], [[["Mx", [0]]]]),
    "invalid-device-size",
    "deviceSize",
  );
  assert.equal(validate([16, 16], [[["Mx", [255]]]]).device.qubitCount, 256);
  assert.equal(validate([32, 1], [[["Mx", [31]]]]).device.qubitCount, 32);
});

test("rejects an empty or non-array trace and empty steps", () => {
  assertInvalid(() => validate([1, 1], []), "invalid-trace", "trace");
  assertInvalid(() => validate([1, 1], "Mx"), "invalid-trace", "trace");
  assertInvalid(() => validate([1, 1], [[]]), "invalid-step", "trace[0]");
  assertInvalid(
    () => validate([1, 1], [[["Mx", [0]]], "Mx"]),
    "invalid-step",
    "trace[1]",
  );
  assertInvalid(
    () => validate([1, 1], [[["Mx"]]]),
    "invalid-step",
    "trace[0][0]",
  );
});

test("rejects unknown operations, wrong target counts, and invalid targets", () => {
  assertInvalid(
    () => validate([1, 1], [[["H", [0]]]]),
    "unknown-operation",
    "trace[0][0].operation",
  );
  assertInvalid(
    () => validate([1, 1], [[["toString", [0]]]]),
    "unknown-operation",
    "trace[0][0].operation",
  );
  assertInvalid(
    () => validate([1, 2], [[["Mx", [0, 1]]]]),
    "invalid-target-count",
    "trace[0][0].targets",
  );
  assertInvalid(
    () => validate([1, 2], [[["Mxx", [0]]]]),
    "invalid-target-count",
    "trace[0][0].targets",
  );
  for (const target of [-1, 2, 0.5, "0"]) {
    assertInvalid(
      () => validate([1, 2], [[["Mx", [target]]]]),
      "invalid-target",
      "trace[0][0].targets[0]",
    );
  }
  assertInvalid(
    () => validate([1, 2], [[["Mxx", [0, 7]]]]),
    "invalid-target",
    "trace[0][0].targets[1]",
  );
});

test("requires an island above or below single-qubit island routes", () => {
  for (const name of ["My-up", "Mz-up", "T-up"]) {
    assertInvalid(
      () => validate([2, 2], [[[name, [1]]]]),
      "unavailable-island",
      "trace[0][0].targets[0]",
    );
    assert.doesNotThrow(() => validate([2, 2], [[[name, [3]]]]));
  }
  for (const name of ["My-lw", "Mz-lw", "T-lw"]) {
    assertInvalid(
      () => validate([2, 2], [[[name, [2]]]]),
      "unavailable-island",
      "trace[0][0].targets[0]",
    );
    assert.doesNotThrow(() => validate([2, 2], [[[name, [0]]]]));
  }
  assertInvalid(
    () => validate([1, 1], [[["Mz-lw", [0]]]]),
    "unavailable-island",
    "trace[0][0].targets[0]",
  );
});

test("requires adjacent, ordered targets for joint operations", () => {
  assertInvalid(
    () => validate([2, 2], [[["Mxx", [1, 1]]]]),
    "duplicate-target",
    "trace[0][0].targets",
  );
  assertInvalid(
    () => validate([2, 2], [[["Mxx", [0, 2]]]]),
    "invalid-adjacency",
    "trace[0][0].targets",
  );
  assertInvalid(
    () => validate([2, 2], [[["Mxx", [1, 2]]]]),
    "invalid-adjacency",
    "trace[0][0].targets",
  );
  assertInvalid(
    () => validate([2, 2], [[["Mxx", [1, 0]]]]),
    "invalid-target-order",
    "trace[0][0].targets",
  );
  for (const name of ["Mzz", "Mzy", "Myy", "Myz"]) {
    assertInvalid(
      () => validate([2, 2], [[[name, [0, 1]]]]),
      "invalid-adjacency",
      "trace[0][0].targets",
    );
    assertInvalid(
      () => validate([2, 2], [[[name, [2, 0]]]]),
      "invalid-target-order",
      "trace[0][0].targets",
    );
    assert.doesNotThrow(() => validate([2, 2], [[[name, [1, 3]]]]));
  }
});

test("rejects a qubit targeted by two operations in one step", () => {
  assertInvalid(
    () =>
      validate(
        [1, 2],
        [
          [
            ["Mx", [0]],
            ["Mx", [0]],
          ],
        ],
      ),
    "duplicate-target",
    "trace[0][1].targets[0]",
  );
  assertInvalid(
    () =>
      validate(
        [2, 2],
        [
          [
            ["Mx", [2]],
            ["Mzz", [0, 2]],
          ],
        ],
      ),
    "duplicate-target",
    "trace[0][1].targets[1]",
  );
  assertInvalid(
    () =>
      validate(
        [1, 3],
        [
          [
            ["Mxx", [0, 1]],
            ["Mxx", [1, 2]],
          ],
        ],
      ),
    "duplicate-target",
    "trace[0][1].targets[0]",
  );
  // The same qubit in different steps is fine.
  assert.doesNotThrow(() => validate([1, 2], [[["Mx", [0]]], [["Mx", [0]]]]));
});

test("rejects two operations that need the same linear island", () => {
  // Q0 is above Q2: *-lw on Q0 and *-up on Q2 both use island r0-c0.
  for (const lower of ["My-lw", "Mz-lw", "T-lw"]) {
    for (const upper of ["My-up", "Mz-up", "T-up"]) {
      assertInvalid(
        () =>
          validate(
            [2, 2],
            [
              [
                [lower, [0]],
                [upper, [2]],
              ],
            ],
          ),
        "island-conflict",
        "trace[0][1].targets[0]",
      );
    }
  }
  assert.throws(
    () =>
      validate(
        [3, 1],
        [
          [
            ["Mz-up", [2]],
            ["T-lw", [1]],
          ],
        ],
      ),
    /island-r1-c0/,
  );
  // Islands in other columns or rows do not conflict.
  assert.doesNotThrow(() =>
    validate(
      [3, 2],
      [
        [
          ["Mz-lw", [0]],
          ["Mz-up", [3]],
        ],
        [
          ["Mz-lw", [0]],
          ["Mz-lw", [2]],
        ],
      ],
    ),
  );
});

test("keeps error messages short for very large or cyclic inputs", () => {
  const huge = Array.from({ length: 1_000_000 }, (_, index) => index);
  /** @type {unknown[]} */
  const cyclic = [];
  cyclic.push(cyclic);
  const longString = "x".repeat(1_000_000);
  for (const run of [
    () => validate(huge, [[["Mx", [0]]]]),
    () => validate([1, 1], [[["Mx", huge]]]),
    () => validate([1, 1], [[["Mx", cyclic]]]),
    () => validate([1, 1], [[[longString, [0]]]]),
    () => validateMajoranaInput(huge),
  ]) {
    assert.throws(run, (error) => {
      assert.ok(error instanceof MajoranaValidationError);
      assert.ok(error.message.length < 300, error.message);
      assert.match(error.message, /received /);
      return true;
    });
  }
  assert.throws(
    () => validate([1, 1], [[["Mx", huge]]]),
    /received \[0, 1, 2, .*…$/,
  );
});

test("validates options and presentation options", () => {
  assert.deepEqual(validateMajoranaOptions(), {
    showQubitLabels: true,
    showMzmLabels: false,
    initialView: "Tetrons",
  });
  assertInvalid(
    () => validateMajoranaOptions({ initialView: "Grid" }),
    "invalid-options",
    "options.initialView",
  );
  assertInvalid(
    () => validateMajoranaOptions({ showQubitLabels: "yes" }),
    "invalid-options",
    "options.showQubitLabels",
  );
  assertInvalid(
    () => validateMajoranaPresentationOptions({ initialView: "Qubits" }),
    "invalid-options",
    "options.initialView",
  );
  assertInvalid(
    () => validateMajoranaPresentationOptions(null),
    "invalid-options",
    "options",
  );
});
