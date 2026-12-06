// Copyright (c) Microsoft Corporation.
// Licensed under the MIT License.

import type {
  MajoranaView,
  ValidatedMajoranaOperation,
  ValidatedMajoranaTraceStep,
} from "./types.js";

export const MAJORANA_ZOOM_LIMITS = { minimum: 0.25, maximum: 8 } as const;
const ZOOM_FACTOR = 1.15;

export const PLAYBACK_SPEEDS = [0.25, 0.5, 1, 2, 3, 5] as const;
export type PlaybackSpeed = (typeof PLAYBACK_SPEEDS)[number];

export function clampZoom(zoom: number): number {
  return Math.min(
    MAJORANA_ZOOM_LIMITS.maximum,
    Math.max(MAJORANA_ZOOM_LIMITS.minimum, zoom),
  );
}

export function zoomBy(zoom: number, direction: -1 | 1): number {
  return clampZoom(direction === 1 ? zoom * ZOOM_FACTOR : zoom / ZOOM_FACTOR);
}

export function adjustPlaybackSpeed(
  speed: PlaybackSpeed,
  direction: -1 | 1,
): PlaybackSpeed {
  const index = PLAYBACK_SPEEDS.indexOf(speed) + direction;
  return PLAYBACK_SPEEDS[
    Math.min(PLAYBACK_SPEEDS.length - 1, Math.max(0, index))
  ];
}

export function playbackDelay(speed: PlaybackSpeed): number {
  return 1000 / speed;
}

/** Summarizes the selected step for the widget's live region. */
export function describeMajoranaStep(
  view: MajoranaView,
  step: number,
  maximumStep: number,
  operations: ValidatedMajoranaTraceStep,
): string {
  const activity =
    operations.length === 0
      ? "idle"
      : operations.map(describeOperation).join("; ");
  return `${view} view, step ${step} of ${maximumStep}: ${activity}`;
}

function describeOperation(operation: ValidatedMajoranaOperation): string {
  return operation.kind === "single"
    ? `${operation.name} on Q${operation.target}`
    : `${operation.name} on Q${operation.firstTarget} and Q${operation.secondTarget}`;
}
