// Copyright (c) Microsoft Corporation.
// Licensed under the MIT License.

import { h, render } from "preact";
import { MajoranaScene, type MajoranaSceneProps } from "./app.js";
import { createMajoranaLayout, type MajoranaLayout } from "./layout.js";
import {
  normalizeMajoranaInput,
  resolveMajoranaOptions,
  resolveMajoranaView,
} from "./input.js";
import { projectTraceStep, type OperationProjection } from "./operations.js";
import {
  MAJORANA_VIEWS,
  type MajoranaController,
  type MajoranaInput,
  type MajoranaOptions,
  type MajoranaPresentationOptions,
  type MajoranaTransitionPhase,
  type MajoranaView,
  type ResolvedMajoranaOptions,
  type ValidatedMajoranaInput,
} from "./types.js";
import {
  MAJORANA_ZOOM_LIMITS,
  adjustPlaybackSpeed,
  describeMajoranaStep,
  playbackDelay,
  zoomBy,
  type PlaybackSpeed,
} from "./state.js";

let nextInstanceId = 0;

type MajoranaSceneModel = {
  validatedInput: ValidatedMajoranaInput;
  layout: MajoranaLayout;
  projectedSteps: readonly (readonly OperationProjection[])[];
};

// Projecting every step up front surfaces any input the widget cannot draw
// as one error, before anything is rendered.
function createSceneModel(input: MajoranaInput): MajoranaSceneModel {
  const validatedInput = normalizeMajoranaInput(input);
  const layout = createMajoranaLayout(validatedInput.device);
  return {
    validatedInput,
    layout,
    projectedSteps: validatedInput.trace.map((step) =>
      projectTraceStep(layout, step),
    ),
  };
}

export function Majorana(
  container: HTMLElement,
  input: MajoranaInput,
  options?: MajoranaOptions,
): MajoranaController {
  const transitionDuration = 75;
  const helpPanelId = `qs-majorana-help-${nextInstanceId++}`;
  const resolvedOptions = resolveMajoranaOptions(options);
  let disposed = false;
  let scene: MajoranaSceneModel | undefined;
  let view = resolvedOptions.initialView;
  let selectedStep = 0;
  let renderedStep = 0;
  let transitionPhase: MajoranaTransitionPhase = "stable";
  let playing = false;
  let speed: PlaybackSpeed = 1;
  let zoom = 1;
  let helpOpen = false;
  let availableWidth = getAvailableWidth(container);
  let error: Error | undefined;
  let presentation = presentationFromOptions(resolvedOptions);
  let playbackTimer: ReturnType<typeof setTimeout> | undefined;
  let fadeOutTimer: ReturnType<typeof setTimeout> | undefined;
  let fadeInTimer: ReturnType<typeof setTimeout> | undefined;
  const motionQuery = window.matchMedia?.("(prefers-reduced-motion: reduce)");
  let reducedMotion = motionQuery?.matches ?? false;

  try {
    scene = createSceneModel(input);
  } catch (caught) {
    error = asError(caught);
  }

  const root = document.createElement("div");
  root.className = "qs-majorana-root";
  root.tabIndex = 0;
  root.addEventListener("keydown", handleKeyDown);
  container.appendChild(root);

  function getMaximumStep(): number {
    return scene?.validatedInput.trace.length ?? 0;
  }

  function traceStep(step: number) {
    return scene === undefined || step === 0
      ? []
      : scene.validatedInput.trace[step - 1];
  }

  function renderScene(): void {
    const operations =
      scene === undefined || renderedStep === 0
        ? []
        : scene.projectedSteps[renderedStep - 1];
    const maximumStep = getMaximumStep();
    const props: MajoranaSceneProps = {
      layout: scene?.layout,
      operations,
      zoom,
      availableWidth,
      step: renderedStep,
      transitionPhase,
      error,
      announcement: describeMajoranaStep(
        view,
        selectedStep,
        maximumStep,
        traceStep(selectedStep),
      ),
      controls: {
        view,
        step: selectedStep,
        presentation,
        maximumStep,
        playing,
        canZoomIn: zoom < MAJORANA_ZOOM_LIMITS.maximum,
        canZoomOut: zoom > MAJORANA_ZOOM_LIMITS.minimum,
        helpOpen,
        helpPanelId,
        onViewChange: setView,
        onStepChange: setStep,
        onPlayPause: togglePlayback,
        onZoomIn: zoomIn,
        onZoomOut: zoomOut,
        onHelpToggle: () => setHelpOpen(!helpOpen),
        onShowQubitLabelsChange: (show) =>
          updatePresentation({ showQubitLabels: show }),
        onShowMzmLabelsChange: (show) =>
          updatePresentation({ showMzmLabels: show }),
      },
    };
    render(h(MajoranaScene, props), root);
  }

  function assertActive(): void {
    if (disposed) {
      throw new Error("Majorana controller has been disposed");
    }
  }

  function clearPlaybackTimer(): void {
    if (playbackTimer !== undefined) {
      clearTimeout(playbackTimer);
      playbackTimer = undefined;
    }
  }

  function cancelTransition(settle: boolean): void {
    if (fadeOutTimer !== undefined) {
      clearTimeout(fadeOutTimer);
      fadeOutTimer = undefined;
    }
    if (fadeInTimer !== undefined) {
      clearTimeout(fadeInTimer);
      fadeInTimer = undefined;
    }
    if (settle) {
      renderedStep = selectedStep;
    }
    transitionPhase = "stable";
  }

  function stopPlayback(): void {
    clearPlaybackTimer();
    playing = false;
  }

  function transitionTo(
    nextStep: number,
    source: "manual" | "automatic",
  ): void {
    cancelTransition(false);
    selectedStep = nextStep;
    const skipFade = reducedMotion || (source === "automatic" && speed >= 2);
    if (renderedStep === nextStep || skipFade) {
      renderedStep = nextStep;
      transitionPhase = "stable";
      renderScene();
      return;
    }

    transitionPhase = "out";
    renderScene();
    fadeOutTimer = setTimeout(() => {
      fadeOutTimer = undefined;
      renderedStep = selectedStep;
      transitionPhase = "in";
      renderScene();
      fadeInTimer = setTimeout(() => {
        fadeInTimer = undefined;
        transitionPhase = "stable";
        renderScene();
      }, transitionDuration);
    }, transitionDuration);
  }

  function setStep(nextStep: number): void {
    assertActive();
    const maximumStep = getMaximumStep();
    if (!Number.isInteger(nextStep) || nextStep < 0 || nextStep > maximumStep) {
      throw new RangeError(
        `Majorana visualization step must be an integer from 0 through ${maximumStep}`,
      );
    }
    stopPlayback();
    transitionTo(nextStep, "manual");
  }

  function setView(nextView: MajoranaView): void {
    assertActive();
    view = resolveMajoranaView(nextView);
    renderScene();
  }

  function updatePresentation(nextOptions: MajoranaPresentationOptions): void {
    assertActive();
    presentation = {
      showQubitLabels:
        nextOptions.showQubitLabels ?? presentation.showQubitLabels,
      showMzmLabels: nextOptions.showMzmLabels ?? presentation.showMzmLabels,
    };
    renderScene();
  }

  function schedulePlayback(): void {
    clearPlaybackTimer();
    playbackTimer = setTimeout(() => {
      playbackTimer = undefined;
      const maximumStep = getMaximumStep();
      const nextStep = Math.min(selectedStep + 1, maximumStep);
      transitionTo(nextStep, "automatic");
      if (nextStep >= maximumStep) {
        playing = false;
        renderScene();
      } else {
        schedulePlayback();
      }
    }, playbackDelay(speed));
  }

  function togglePlayback(): void {
    assertActive();
    if (playing) {
      stopPlayback();
      renderScene();
      return;
    }

    const maximumStep = getMaximumStep();
    if (maximumStep === 0) {
      return;
    }
    if (selectedStep === maximumStep) {
      transitionTo(0, "automatic");
    }
    playing = true;
    schedulePlayback();
    renderScene();
  }

  function adjustSpeed(direction: -1 | 1): void {
    const nextSpeed = adjustPlaybackSpeed(speed, direction);
    if (nextSpeed !== speed) {
      speed = nextSpeed;
      if (playing) {
        schedulePlayback();
      }
    }
  }

  function setZoom(nextZoom: number): void {
    if (scene === undefined || nextZoom === zoom) {
      return;
    }
    zoom = nextZoom;
    renderScene();
  }

  function zoomIn(): void {
    assertActive();
    setZoom(zoomBy(zoom, 1));
  }

  function zoomOut(): void {
    assertActive();
    setZoom(zoomBy(zoom, -1));
  }

  function setHelpOpen(open: boolean): void {
    assertActive();
    if (helpOpen !== open) {
      helpOpen = open;
      renderScene();
    }
  }

  function handleKeyDown(event: KeyboardEvent): void {
    // Leave browser and host chords such as Cmd+S or Ctrl+F alone.
    if (event.ctrlKey || event.metaKey || event.altKey) {
      return;
    }
    const key = event.key.length === 1 ? event.key.toLowerCase() : event.key;
    if (key.startsWith("Arrow") && isRangeInput(event.target)) {
      // The step slider handles its own arrow keys natively.
      event.stopPropagation();
      return;
    }
    const maximumStep = getMaximumStep();
    switch (key) {
      case "ArrowRight":
        if (selectedStep < maximumStep) {
          setStep(selectedStep + 1);
        }
        break;
      case "ArrowLeft":
        if (selectedStep > 0) {
          setStep(selectedStep - 1);
        }
        break;
      case "ArrowUp":
        zoomIn();
        break;
      case "ArrowDown":
        zoomOut();
        break;
      case "Escape":
        if (!helpOpen) {
          return;
        }
        setHelpOpen(false);
        break;
      case "p":
        togglePlayback();
        break;
      case "f":
        adjustSpeed(1);
        break;
      case "s":
        adjustSpeed(-1);
        break;
      case "t":
        cycleView();
        break;
      default:
        return;
    }
    event.preventDefault();
    event.stopPropagation();
  }

  function cycleView(): void {
    const currentIndex = MAJORANA_VIEWS.indexOf(view);
    setView(MAJORANA_VIEWS[(currentIndex + 1) % MAJORANA_VIEWS.length]);
  }

  function handleMotionChange(event: MediaQueryListEvent): void {
    reducedMotion = event.matches;
    if (reducedMotion && transitionPhase !== "stable") {
      cancelTransition(true);
      renderScene();
    }
  }

  const resizeObserver =
    typeof ResizeObserver === "undefined"
      ? undefined
      : new ResizeObserver((entries) => {
          const nextWidth = entries[0]?.contentRect.width;
          if (
            nextWidth !== undefined &&
            nextWidth > 0 &&
            nextWidth !== availableWidth
          ) {
            availableWidth = nextWidth;
            renderScene();
          }
        });
  resizeObserver?.observe(container);
  motionQuery?.addEventListener("change", handleMotionChange);
  renderScene();

  return {
    updateInput(nextInput): void {
      assertActive();
      stopPlayback();
      cancelTransition(true);
      try {
        const previousScene = scene;
        scene = createSceneModel(nextInput);
        selectedStep =
          previousScene === undefined
            ? 0
            : Math.min(selectedStep, scene.validatedInput.trace.length);
        renderedStep = selectedStep;
        error = undefined;
      } catch (caught) {
        scene = undefined;
        selectedStep = 0;
        renderedStep = 0;
        error = asError(caught);
      }
      renderScene();
    },
    updatePresentation,
    setView,
    setStep,
    dispose(): void {
      assertActive();
      stopPlayback();
      cancelTransition(false);
      resizeObserver?.disconnect();
      motionQuery?.removeEventListener("change", handleMotionChange);
      root.removeEventListener("keydown", handleKeyDown);
      disposed = true;
      render(null, root);
      root.remove();
    },
  };
}

function isRangeInput(target: EventTarget | null): boolean {
  return (
    typeof HTMLInputElement !== "undefined" &&
    target instanceof HTMLInputElement &&
    target.type === "range"
  );
}

function asError(caught: unknown): Error {
  return caught instanceof Error ? caught : new Error(String(caught));
}

function getAvailableWidth(container: HTMLElement): number | undefined {
  return container.clientWidth > 0 ? container.clientWidth : undefined;
}

function presentationFromOptions(
  options: ResolvedMajoranaOptions,
): Required<MajoranaPresentationOptions> {
  return {
    showQubitLabels: options.showQubitLabels,
    showMzmLabels: options.showMzmLabels,
  };
}

export type {
  JointQubitOperation,
  JointQubitOperationName,
  MajoranaController,
  MajoranaDeviceSize,
  MajoranaInput,
  MajoranaOperation,
  MajoranaOperationName,
  MajoranaOptions,
  MajoranaPresentationOptions,
  MajoranaTrace,
  MajoranaTraceStep,
  MajoranaView,
  ResolvedMajoranaOptions,
  SingleQubitOperation,
  SingleQubitOperationName,
} from "./types.js";
