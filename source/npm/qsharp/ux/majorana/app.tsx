// Copyright (c) Microsoft Corporation.
// Licensed under the MIT License.

import type { MajoranaLayout } from "./layout.js";
import type { OperationProjection } from "./operations.js";
import { Qubits } from "./qubits.js";
import { Tetrons } from "./tetrons.js";
import { MajoranaControls, type MajoranaControlsProps } from "./controls.js";
import {
  type MajoranaPresentationOptions,
  type MajoranaTransitionPhase,
} from "./types.js";

export type MajoranaViewProps = {
  layout: MajoranaLayout;
  operations: readonly OperationProjection[];
  presentation: Required<MajoranaPresentationOptions>;
  transitionPhase: MajoranaTransitionPhase;
};

export type MajoranaSceneProps = {
  layout: MajoranaLayout | undefined;
  operations: readonly OperationProjection[];
  zoom: number;
  availableWidth: number | undefined;
  step: number;
  transitionPhase: MajoranaTransitionPhase;
  error: Error | undefined;
  announcement: string;
  controls: MajoranaControlsProps;
};

export function MajoranaScene({
  layout,
  operations,
  zoom,
  availableWidth,
  step,
  transitionPhase,
  error,
  announcement,
  controls,
}: MajoranaSceneProps) {
  if (layout === undefined) {
    return (
      <div class="qs-majorana">{error && <ErrorPanel error={error} />}</div>
    );
  }

  const { view, step: selectedStep, presentation } = controls;
  const DeviceView = view === "Tetrons" ? Tetrons : Qubits;
  const viewProps: MajoranaViewProps = {
    layout,
    operations,
    presentation,
    transitionPhase,
  };
  const { componentWidth, sceneWidth } = computeSceneWidths(
    layout.viewBox.width,
    availableWidth,
    zoom,
  );
  return (
    <div class="qs-majorana" style={{ width: `${componentWidth}px` }}>
      <MajoranaControls {...controls} />
      <div class="qs-majorana-scroller">
        <svg
          class="qs-majorana-scene"
          style={{ width: `${sceneWidth}px` }}
          viewBox={`${layout.viewBox.x} ${layout.viewBox.y} ${layout.viewBox.width} ${layout.viewBox.height}`}
          aria-hidden="true"
          data-step={step}
          data-selected-step={selectedStep}
          data-view={view}
          data-zoom={zoom}
          data-transition={transitionPhase}
        >
          <DeviceView {...viewProps} />
        </svg>
      </div>
      <div class="qs-majorana-visually-hidden" role="status" aria-live="polite">
        {announcement}
      </div>
      {error && <ErrorPanel error={error} />}
    </div>
  );
}

function ErrorPanel({ error }: { error: Error }) {
  return (
    <div class="qs-majorana-error" role="alert">
      <strong>Unable to update the Majorana visualization.</strong>
      <span>{error.message}</span>
    </div>
  );
}

// The card's 1px borders plus its maximum 16px horizontal padding.
const COMPONENT_CHROME_WIDTH = 34;
const MINIMUM_COMPONENT_WIDTH = 1000;

/**
 * Bounds on rendered pixels per viewBox unit before zoom. The minimum keeps
 * qubit and MZM labels readable, so narrow containers scroll instead; the
 * maximum keeps small grids from stretching across wide containers.
 */
export const MAJORANA_SCENE_SCALE = { minimum: 0.75, maximum: 1.25 } as const;

export function computeSceneWidths(
  viewBoxWidth: number,
  availableWidth: number | undefined,
  zoom: number,
): { componentWidth: number; sceneWidth: number } {
  const preferredComponentWidth = Math.max(
    MINIMUM_COMPONENT_WIDTH,
    Math.ceil(viewBoxWidth * MAJORANA_SCENE_SCALE.minimum) +
      COMPONENT_CHROME_WIDTH,
  );
  const fittedComponentWidth =
    availableWidth === undefined
      ? preferredComponentWidth
      : Math.min(preferredComponentWidth, availableWidth);
  const fittedScale =
    (fittedComponentWidth - COMPONENT_CHROME_WIDTH) / viewBoxWidth;
  const scale = Math.min(
    MAJORANA_SCENE_SCALE.maximum,
    Math.max(MAJORANA_SCENE_SCALE.minimum, fittedScale),
  );
  const sceneWidth = viewBoxWidth * scale * zoom;
  const desiredComponentWidth = Math.max(
    fittedComponentWidth,
    sceneWidth + COMPONENT_CHROME_WIDTH,
  );
  return {
    componentWidth:
      availableWidth === undefined
        ? desiredComponentWidth
        : Math.min(desiredComponentWidth, availableWidth),
    sceneWidth,
  };
}
