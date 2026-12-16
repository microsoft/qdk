// Copyright (c) Microsoft Corporation.
// Licensed under the MIT license.

// Majorana routing tests — property checks over every valid operation on grids from 1×1 to 6×6.
// Each operation loop must be a closed, simple, axis-aligned polygon inside the view box that
// passes through exactly the operation's Majorana zero modes and avoids other tetrons' rails. Any
// two operations the scheduler may place in one step (distinct qubits and linear islands) must
// draw loops that do not touch.

// @ts-check

import { test } from "node:test";
import assert from "node:assert/strict";
import { createMajoranaLayout } from "../../dist/ux/majorana/layout.js";
import { projectOperation } from "../../dist/ux/majorana/operations.js";
import {
  JOINT_OPERATIONS,
  SINGLE_OPERATIONS,
} from "../../dist/ux/majorana/types.js";
import { normalizeMajoranaInput } from "../../dist/ux/majorana/input.js";

/** @typedef {{ x: number, y: number }} Point */
/** @typedef {[Point, Point]} Segment */

/**
 * Returns every valid operation on a `rows`×`columns` device, with the Majorana zero modes it
 * targets and the linear island it borrows, if any.
 * @param {number} rows
 * @param {number} columns
 */
function validOperations(rows, columns) {
  /** @type {{ raw: [string, number[]], mzms: [number, number][], island?: string }[]} */
  const operations = [];
  const qubitCount = rows * columns;
  for (let qubit = 0; qubit < qubitCount; qubit++) {
    const row = Math.floor(qubit / columns);
    const column = qubit % columns;
    for (const [name, { mzmIds, islandRoute }] of Object.entries(
      SINGLE_OPERATIONS,
    )) {
      if (
        (islandRoute === "upper" && row === 0) ||
        (islandRoute === "lower" && rows > 1 && row === rows - 1)
      ) {
        continue;
      }
      const islandRow = islandRoute === "upper" ? row - 1 : row;
      operations.push({
        raw: [name, [qubit]],
        mzms: mzmIds.map((mzm) => [qubit, mzm]),
        island: islandRoute === "none" ? undefined : `${islandRow},${column}`,
      });
    }
    for (const [name, { orientation, mzmIds }] of Object.entries(
      JOINT_OPERATIONS,
    )) {
      const other = orientation === "horizontal" ? qubit + 1 : qubit + columns;
      if (
        other >= qubitCount ||
        (orientation === "horizontal" && qubit % columns === columns - 1)
      ) {
        continue;
      }
      operations.push({
        raw: [name, [qubit, other]],
        mzms: [
          ...mzmIds[0].map(
            (mzm) => /** @type {[number, number]} */ ([qubit, mzm]),
          ),
          ...mzmIds[1].map(
            (mzm) => /** @type {[number, number]} */ ([other, mzm]),
          ),
        ],
      });
    }
  }
  return operations;
}

/**
 * Parses an `M x y L x y ... Z` loop path into its polygon vertices, dropping the repeated
 * closing point.
 * @param {string} path
 * @returns {Point[]}
 */
function parseLoop(path) {
  const tokens = path.trim().split(/\s+/);
  assert.equal(tokens[0], "M", path);
  assert.equal(tokens.at(-1), "Z", `loop is not closed: ${path}`);
  /** @type {Point[]} */
  const points = [];
  for (let index = 0; index < tokens.length - 1; index += 3) {
    assert.ok(index === 0 || tokens[index] === "L", path);
    points.push({ x: Number(tokens[index + 1]), y: Number(tokens[index + 2]) });
  }
  const first = points[0];
  const last = points.at(-1);
  assert.ok(last && last.x === first.x && last.y === first.y, path);
  points.pop();
  assert.ok(points.length >= 4, path);
  return points;
}

/** @param {Point[]} points @returns {Segment[]} */
const loopSegments = (points) =>
  points.map((point, index) => [point, points[(index + 1) % points.length]]);

/** @param {Segment} segment */
function range(segment) {
  const [a, b] = segment;
  return {
    minX: Math.min(a.x, b.x),
    maxX: Math.max(a.x, b.x),
    minY: Math.min(a.y, b.y),
    maxY: Math.max(a.y, b.y),
  };
}

/** Axis-aligned segments intersect exactly when their bounding boxes overlap. */
function touches(/** @type {Segment} */ first, /** @type {Segment} */ second) {
  const a = range(first);
  const b = range(second);
  return (
    a.minX <= b.maxX && b.minX <= a.maxX && a.minY <= b.maxY && b.minY <= a.maxY
  );
}

/** Length of the overlap between two segments (0 when they meet at a single point). */
function overlapLength(
  /** @type {Segment} */ first,
  /** @type {Segment} */ second,
) {
  const a = range(first);
  const b = range(second);
  return (
    Math.max(0, Math.min(a.maxX, b.maxX) - Math.max(a.minX, b.minX)) +
    Math.max(0, Math.min(a.maxY, b.maxY) - Math.max(a.minY, b.minY))
  );
}

/** @param {Point} point @param {Segment} segment */
const onSegment = (point, segment) => touches([point, point], segment);

/** @param {import("../../dist/ux/majorana/layout.js").LineGeometry} line @returns {Segment} */
const lineSegment = (line) => [line.start, line.end];

/**
 * @param {number} rows
 * @param {number} columns
 */
function projectAll(rows, columns) {
  const layout = createMajoranaLayout({
    tetronRows: rows,
    tetronColumns: columns,
    qubitCount: rows * columns,
  });
  return validOperations(rows, columns).map((operation) => {
    const [validated] = normalizeMajoranaInput([
      [rows, columns],
      [[operation.raw]],
    ]).trace[0];
    const loopPath = projectOperation(layout, validated).loopPath;
    const points = parseLoop(loopPath);
    return {
      ...operation,
      loopPath,
      points,
      segments: loopSegments(points),
      layout,
    };
  });
}

const GRID_SIZES = Array.from({ length: 6 }, (_, row) =>
  Array.from({ length: 6 }, (_, column) => [row + 1, column + 1]),
).flat();

test("every operation loop is a closed, simple, axis-aligned polygon inside the view box", () => {
  for (const [rows, columns] of GRID_SIZES) {
    for (const { raw, loopPath, points, segments, layout } of projectAll(
      rows,
      columns,
    )) {
      const label = `${rows}×${columns} ${JSON.stringify(raw)}: ${loopPath}`;
      const { viewBox } = layout;
      for (const { x, y } of points) {
        assert.ok(
          x >= viewBox.x &&
            x <= viewBox.x + viewBox.width &&
            y >= viewBox.y &&
            y <= viewBox.y + viewBox.height,
          `outside view box: ${label}`,
        );
      }
      for (const [a, b] of segments) {
        assert.ok(a.x === b.x || a.y === b.y, `diagonal segment: ${label}`);
        assert.ok(a.x !== b.x || a.y !== b.y, `empty segment: ${label}`);
      }
      const count = segments.length;
      for (let i = 0; i < count; i++) {
        for (let j = i + 1; j < count; j++) {
          const adjacent = j === i + 1 || (i === 0 && j === count - 1);
          if (adjacent) {
            assert.equal(
              overlapLength(segments[i], segments[j]),
              0,
              `loop folds back on itself: ${label}`,
            );
          } else {
            assert.ok(
              !touches(segments[i], segments[j]),
              `loop self-intersects: ${label}`,
            );
          }
        }
      }
    }
  }
});

test("every operation loop passes through exactly its Majorana zero modes", () => {
  for (const [rows, columns] of GRID_SIZES) {
    for (const { raw, mzms, loopPath, segments, layout } of projectAll(
      rows,
      columns,
    )) {
      const expected = new Set(mzms.map(([qubit, mzm]) => `${qubit}:${mzm}`));
      /** @type {Set<string>} */
      const actual = new Set();
      for (const tetron of layout.tetrons) {
        for (const [mzm, anchor] of Object.entries(tetron.mzmAnchors)) {
          if (segments.some((segment) => onSegment(anchor, segment))) {
            actual.add(`${tetron.qubitId}:${mzm}`);
          }
        }
      }
      assert.deepEqual(
        [...actual].sort(),
        [...expected].sort(),
        `${rows}×${columns} ${JSON.stringify(raw)}: ${loopPath}`,
      );
    }
  }
});

test("operation loops never touch the rails or bridge of an untargeted tetron", () => {
  for (const [rows, columns] of GRID_SIZES) {
    for (const { raw, mzms, loopPath, segments, layout } of projectAll(
      rows,
      columns,
    )) {
      const targets = new Set(mzms.map(([qubit]) => qubit));
      for (const tetron of layout.tetrons) {
        if (targets.has(tetron.qubitId)) continue;
        for (const line of [
          tetron.upperRail,
          tetron.lowerRail,
          tetron.bridge,
        ]) {
          assert.ok(
            !segments.some((segment) => touches(segment, lineSegment(line))),
            `${rows}×${columns} ${JSON.stringify(raw)} touches ${line.id}: ${loopPath}`,
          );
        }
      }
    }
  }
});

/**
 * The scheduler's contract for operations in one step: no shared qubit and no shared linear
 * island.
 * @param {{ raw: [string, number[]], island?: string }} first
 * @param {{ raw: [string, number[]], island?: string }} second
 */
const canShareStep = (first, second) =>
  !first.raw[1].some((qubit) => second.raw[1].includes(qubit)) &&
  (first.island === undefined || first.island !== second.island);

test("operations the scheduler may run in one step draw loops that never touch", () => {
  let acceptedPairs = 0;
  let rejectedPairs = 0;
  for (const [rows, columns] of GRID_SIZES.filter(
    ([rows, columns]) => rows <= 4 && columns <= 4,
  )) {
    const operations = projectAll(rows, columns);
    for (let i = 0; i < operations.length; i++) {
      for (let j = i + 1; j < operations.length; j++) {
        const first = operations[i];
        const second = operations[j];
        if (!canShareStep(first, second)) {
          rejectedPairs++;
          continue;
        }
        acceptedPairs++;
        const overlap = first.segments.some((a) =>
          second.segments.some((b) => touches(a, b)),
        );
        assert.ok(
          !overlap,
          `${rows}×${columns} ${JSON.stringify(first.raw)} and ${JSON.stringify(second.raw)} overlap:\n${first.loopPath}\n${second.loopPath}`,
        );
      }
    }
  }
  assert.ok(acceptedPairs > 1000, `only ${acceptedPairs} accepted pairs`);
  assert.ok(rejectedPairs > 100, `only ${rejectedPairs} rejected pairs`);
});
