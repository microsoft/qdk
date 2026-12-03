// Copyright (c) Microsoft Corporation.
// Licensed under the MIT License.

// Runs Majorana widget inputs from test_majorana_formal.py through the built
// TypeScript layout and routing code. Usage: node majorana_bridge.mjs <dist>
// with a JSON array of { layout: [rows, cols], trace? } requests on stdin.

import { readFileSync } from "node:fs";
import { join } from "node:path";
import { pathToFileURL } from "node:url";

const dist = process.argv[2];
const load = (name) => import(pathToFileURL(join(dist, `${name}.js`)).href);
const { createMajoranaLayout } = await load("layout");
const { projectTraceStep } = await load("operations");
const { validateMajoranaInput } = await load("validation");

const point = ({ x, y }) => [x, y];
const rectangle = ({ x, y, width, height }) => [x, y, width, height];

function parseLoop(path) {
  const tokens = path.trim().split(/\s+/);
  const points = [];
  for (let i = 0; i + 2 < tokens.length; i += 3) {
    points.push([Number(tokens[i + 1]), Number(tokens[i + 2])]);
  }
  return points;
}

function describe(layout) {
  return {
    viewBox: rectangle(layout.viewBox),
    qubitsViewBox: rectangle(layout.qubitsViewBox ?? layout.viewBox),
    islands: Object.fromEntries(
      [...layout.linearIslands.values()].map((island) => [
        island.id,
        {
          upper: island.upperQubitId,
          lower: island.lowerQubitId ?? null,
          start: point(island.start),
          end: point(island.end),
        },
      ]),
    ),
    edges: Object.fromEntries(
      [...layout.adjacencyEdges.values()].map((edge) => [
        edge.id,
        [point(edge.start), point(edge.end)],
      ]),
    ),
    obstacles: layout.routingObstacles.map((obstacle) => [
      obstacle.id,
      obstacle.kind,
      rectangle(obstacle.bounds),
    ]),
  };
}

function respond({ layout: [tetronRows, tetronColumns], trace }) {
  try {
    if (trace === undefined) {
      return describe(
        createMajoranaLayout({
          tetronRows,
          tetronColumns,
          qubitCount: tetronRows * tetronColumns,
        }),
      );
    }
    const input = validateMajoranaInput([[tetronRows, tetronColumns], trace]);
    const layout = createMajoranaLayout(input.device);
    return {
      ...describe(layout),
      steps: input.trace.map((step) =>
        projectTraceStep(layout, step).map(({ loopPath }) =>
          parseLoop(loopPath),
        ),
      ),
    };
  } catch (error) {
    return { error: String(error?.message ?? error) };
  }
}

const requests = JSON.parse(readFileSync(0, "utf8"));
process.stdout.write(JSON.stringify(requests.map(respond)));
