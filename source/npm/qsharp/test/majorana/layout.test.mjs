// Copyright (c) Microsoft Corporation.
// Licensed under the MIT license.

// Majorana layout invariants for every grid from 1×1 to 6×6. The Python suite
// in source/qdk_package/tests/test_majorana_formal.py proves the same rules
// for every grid size and checks this layout against them.

// @ts-check

import { test } from "node:test";
import assert from "node:assert/strict";
import { createMajoranaLayout } from "../../dist/ux/majorana/layout.js";
import { projectOperation } from "../../dist/ux/majorana/operations.js";
import { validateMajoranaInput } from "../../dist/ux/majorana/validation.js";

const GRIDS = Array.from({ length: 36 }, (_, i) => [
  Math.floor(i / 6) + 1,
  (i % 6) + 1,
]);

/** @param {number} rows @param {number} columns */
const layoutOf = (rows, columns) =>
  createMajoranaLayout({
    tetronRows: rows,
    tetronColumns: columns,
    qubitCount: rows * columns,
  });

/** @param {{ y: number, height: number }} box */
const bottom = (box) => box.y + box.height;

test("single-row devices have an island below every tetron", () => {
  for (const columns of [1, 2, 5]) {
    const layout = layoutOf(1, columns);
    assert.equal(layout.linearIslands.size, columns);
    for (const island of layout.linearIslands.values()) {
      assert.equal(island.lowerQubitId, undefined);
    }
    for (const name of ["Mz-lw", "My-lw", "T-lw"]) {
      const trace = [
        Array.from({ length: columns }, (_, qubit) => [name, [qubit]]),
      ];
      const input = validateMajoranaInput([[1, columns], trace]);
      for (const operation of input.trace[0]) {
        assert.match(projectOperation(layout, operation).loopPath, /Z$/);
      }
    }
  }
});

test("island stack connectors only attach to tetrons that exist", () => {
  for (const [rows, columns] of GRIDS) {
    const layout = layoutOf(rows, columns);
    const ids = layout.routingObstacles.map(({ id }) => id);
    assert.equal(new Set(ids).size, ids.length, `${rows}×${columns} ids`);
    for (const island of layout.linearIslands.values()) {
      const lower = ids.filter(
        (id) => id.startsWith(`${island.id}-`) && id.includes("-lower-"),
      );
      assert.equal(
        lower.length,
        island.lowerQubitId === undefined ? 0 : 2,
        `${rows}×${columns} ${island.id}`,
      );
    }
  }
});

test("each view fits its content with equal margins above and below", () => {
  for (const [rows, columns] of GRIDS) {
    const layout = layoutOf(rows, columns);
    const label = `${rows}×${columns}`;
    const obstacles = layout.routingObstacles.map(({ bounds }) => bounds);
    const top = Math.min(...obstacles.map(({ y }) => y));
    const lowest = Math.max(...obstacles.map(bottom));
    assert.ok(top >= 0, label);
    assert.equal(layout.viewBox.height - lowest, top, `${label} Tetrons`);
    for (const { x, width } of obstacles) {
      assert.ok(x >= 0 && x + width <= layout.viewBox.width, label);
    }

    const boxes = layout.tetrons.map(({ qubitBox }) => qubitBox);
    const boxTop = Math.min(...boxes.map(({ y }) => y));
    const boxBottom = Math.max(...boxes.map(bottom));
    assert.equal(
      layout.qubitsViewBox.height - boxBottom,
      boxTop,
      `${label} Qubits`,
    );
  }
});
