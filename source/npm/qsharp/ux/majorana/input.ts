// Copyright (c) Microsoft Corporation.
// Licensed under the MIT License.

// The scheduler that produces traces owns their validity, such as adjacency,
// island availability, and conflicts within a step. This module only converts
// its output into the widget's model, throwing a plain Error when the input is
// too malformed to draw. The controller shows any such error in one banner.

import {
  JOINT_OPERATIONS,
  MAJORANA_VIEWS,
  SINGLE_OPERATIONS,
  type MajoranaOptions,
  type ResolvedMajoranaOptions,
  type ValidatedMajoranaInput,
  type MajoranaView,
  type ValidatedMajoranaOperation,
} from "./types.js";

/** Largest device the widget renders interactively. */
const MAX_DIMENSION = 32;
const MAX_QUBITS = 256;

export function normalizeMajoranaInput(input: unknown): ValidatedMajoranaInput {
  const [deviceSize, trace] = expectArray(input, "input", 2);
  const [tetronRows, tetronColumns] = expectArray(deviceSize, "deviceSize", 2);
  const isDimension = (value: unknown): value is number =>
    Number.isInteger(value) &&
    (value as number) >= 1 &&
    (value as number) <= MAX_DIMENSION;
  if (
    !isDimension(tetronRows) ||
    !isDimension(tetronColumns) ||
    tetronRows * tetronColumns > MAX_QUBITS
  ) {
    throw new Error(
      `deviceSize must be [tetronRows, tetronColumns] with at most ${MAX_DIMENSION} per dimension and ${MAX_QUBITS} tetrons`,
    );
  }

  return {
    device: {
      tetronRows,
      tetronColumns,
      qubitCount: tetronRows * tetronColumns,
    },
    trace: expectArray(trace, "trace").map((step, stepIndex) =>
      expectArray(step, `trace[${stepIndex}]`).map((operation, index) =>
        normalizeOperation(operation, `trace[${stepIndex}][${index}]`),
      ),
    ),
  };
}

export function resolveMajoranaOptions(
  options: MajoranaOptions = {},
): ResolvedMajoranaOptions {
  return {
    showQubitLabels: options.showQubitLabels ?? true,
    showMzmLabels: options.showMzmLabels ?? false,
    initialView: resolveMajoranaView(options.initialView),
  };
}

/** Returns `view` when it is a known view, otherwise the default view. */
export function resolveMajoranaView(view: unknown): MajoranaView {
  return MAJORANA_VIEWS.find((known) => known === view) ?? MAJORANA_VIEWS[0];
}

function normalizeOperation(
  value: unknown,
  path: string,
): ValidatedMajoranaOperation {
  const [name, targets] = expectArray(value, path, 2);
  if (typeof name === "string" && Object.hasOwn(SINGLE_OPERATIONS, name)) {
    const metadata = SINGLE_OPERATIONS[name as keyof typeof SINGLE_OPERATIONS];
    const [target] = expectArray(targets, `${path} targets`, 1) as number[];
    return {
      kind: "single",
      name: name as keyof typeof SINGLE_OPERATIONS,
      target,
      pauli: metadata.overlay === "T" ? undefined : metadata.overlay,
      islandRoute: metadata.islandRoute,
      operationType: metadata.overlay === "T" ? "pulse" : "measurement",
    };
  }
  if (typeof name === "string" && Object.hasOwn(JOINT_OPERATIONS, name)) {
    const metadata = JOINT_OPERATIONS[name as keyof typeof JOINT_OPERATIONS];
    const [firstTarget, secondTarget] = expectArray(
      targets,
      `${path} targets`,
      2,
    ) as number[];
    return {
      kind: "joint",
      name: name as keyof typeof JOINT_OPERATIONS,
      firstTarget,
      secondTarget,
      orientation: metadata.orientation,
      firstPauli: metadata.paulis[0],
      secondPauli: metadata.paulis[1],
    };
  }
  throw new Error(`${path}: unknown operation ${String(name).slice(0, 40)}`);
}

function expectArray(
  value: unknown,
  path: string,
  length?: number,
): readonly unknown[] {
  if (
    !Array.isArray(value) ||
    (length !== undefined && value.length !== length)
  ) {
    throw new Error(
      `${path}: expected ${length === undefined ? "an array" : `${length} items`}`,
    );
  }
  return value;
}
