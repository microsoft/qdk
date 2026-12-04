// Copyright (c) Microsoft Corporation.
// Licensed under the MIT License.

// Projects scheduled Majorana traces from test_majorana.py through the built
// TypeScript widget. Usage: node majorana_bridge.mjs <dist> with a JSON array
// of { layout: [rows, cols], trace } requests on stdin.

import { existsSync, readFileSync } from "node:fs";
import { join } from "node:path";
import { pathToFileURL } from "node:url";

const dist = process.argv[2];
const load = (name) => import(pathToFileURL(join(dist, `${name}.js`)).href);
const { createMajoranaLayout } = await load("layout");
const { projectTraceStep } = await load("operations");
const parseInput = existsSync(join(dist, "input.js"))
  ? (await load("input")).normalizeMajoranaInput
  : (await load("validation")).validateMajoranaInput;

function parseLoop(path) {
  const tokens = path.trim().split(/\s+/);
  const points = [];
  for (let i = 0; i + 2 < tokens.length; i += 3) {
    points.push([Number(tokens[i + 1]), Number(tokens[i + 2])]);
  }
  return points;
}

function respond({ layout: [tetronRows, tetronColumns], trace }) {
  try {
    const input = parseInput([[tetronRows, tetronColumns], trace]);
    const layout = createMajoranaLayout(input.device);
    const { x, y, width, height } = layout.viewBox;
    return {
      viewBox: [x, y, width, height],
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
