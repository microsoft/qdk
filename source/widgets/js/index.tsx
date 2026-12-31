// Copyright (c) Microsoft Corporation.
// Licensed under the MIT License.

import { render as prender } from "preact";
import {
  ReTable,
  SpaceChart,
  Histogram,
  CreateSingleEstimateResult,
  EstimatesOverview,
  EstimatesPanel,
  ReData,
  Circuit,
  type CircuitViewProps,
  setRenderer,
  Atoms,
  type ZoneLayout,
  type TraceData,
  Majorana,
  type MajoranaInput,
  type MajoranaOptions,
  type MajoranaPresentationOptions,
  type MajoranaView,
  MoleculeViewer,
  Entanglement,
  type EntanglementProps,
} from "qsharp-lang/ux";
import markdownIt from "markdown-it";
import "./widgets.css";

// eslint-disable-next-line @typescript-eslint/ban-ts-comment
// @ts-ignore - there are no types for this
import mk from "@vscode/markdown-it-katex";

const md = markdownIt();
md.use(mk);
setRenderer((input: string) => md.render(input));

export function mdRenderer(input: string) {
  // Note: Need to ensure this 'fix' is still needed with the latest data JSON.
  // In early testing backslashes were being double-escaped in the results.
  return md.render(input.replace(/\\\\/g, "\\"));
}

// Param types for AnyWidget render functions
import type { AnyModel } from "@anywidget/types";

type RenderArgs = {
  model: AnyModel;
  el: HTMLElement;
};

type CircuitSession = {
  circuitJson?: string;
  viewState?: CircuitViewProps["viewState"];
};

function render(
  { model, el }: RenderArgs,
  session: CircuitSession,
): void | (() => void) {
  const componentType = model.get("comp");

  // There is an existing issue where in VS Code it always shows the widget background as white.
  // (See https://github.com/microsoft/vscode-jupyter/issues/7161)
  // We tried to fix this in CSS by overriding the style, but there is a race condition whereby
  // depending on which style gets injected first (ours or ipywidgets), it may or may not work.

  // The solution here is to force our own override to be last in the style list if not already.
  // It's a bit of a hack, but it works, and I couldn't find something better that wouldn't be fragile.

  if (
    !el.ownerDocument.head.lastChild?.textContent?.includes("widget-css-fix")
  ) {
    const forceStyle = el.ownerDocument.createElement("style");
    forceStyle.textContent = `/* widget-css-fix */ .cell-output-ipywidget-background {background-color: transparent !important;}`;
    el.ownerDocument.head.appendChild(forceStyle);
  }

  switch (componentType) {
    case "SpaceChart":
      renderChart({ model, el });
      break;
    case "EstimatesOverview":
      renderEstimatesOverview({ model, el });
      break;
    case "EstimateDetails":
      renderTable({ model, el });
      break;
    case "Histogram":
      renderHistogram({ model, el });
      break;
    case "EstimatesPanel":
      renderEstimatesPanel({ model, el });
      break;
    case "Circuit":
      return renderCircuit({ model, el }, session);
    case "Atoms":
      renderAtoms({ model, el });
      break;
    case "Majorana":
      return renderMajorana({ model, el });
    case "MoleculeViewer":
      renderMoleculeViewer({ model, el });
      break;
    case "Entanglement":
      renderEntanglement({ model, el });
      break;
    default:
      throw new Error(`Unknown component type ${componentType}`);
  }
}

// AnyWidget calls this factory once per model, even when Jupyter replaces its view.
export default function createWidget() {
  const session: CircuitSession = {};
  return { render: (args: RenderArgs) => render(args, session) };
}

function renderTable({ model, el }: RenderArgs) {
  const onChange = () => {
    const estimates = model.get("estimates");
    const index = model.get("index");
    const singleEstimateResult = CreateSingleEstimateResult(estimates, index);
    prender(
      <ReTable
        estimatesData={singleEstimateResult}
        mdRenderer={mdRenderer}
      ></ReTable>,
      el,
    );
  };

  onChange();
  model.on("change:estimates", onChange);
  model.on("change:index", onChange);
}

function renderChart({ model, el }: RenderArgs) {
  const onChange = () => {
    const estimates = model.get("estimates");
    const index = model.get("index");
    const singleEstimateResult = CreateSingleEstimateResult(estimates, index);
    prender(<SpaceChart estimatesData={singleEstimateResult}></SpaceChart>, el);
  };

  onChange();
  model.on("change:estimates", onChange);
  model.on("change:index", onChange);
}

function renderEstimatesOverview({ model, el }: RenderArgs) {
  const onChange = () => {
    const results = model.get("estimates");
    const colors = model.get("colors");
    const runNames = model.get("runNames");

    let estimates = [];
    if (results[0] == null) {
      estimates.push(results);
    } else {
      for (const estimate of Object.values(results)) {
        estimates.push(estimate);
      }
    }

    const onRowDeleted = createOnRowDeleted(estimates, (newEstimates) => {
      estimates = newEstimates;
      model.set("estimates", estimates);
    });

    prender(
      <EstimatesOverview
        estimatesData={estimates}
        runNames={runNames}
        colors={colors}
        isSimplifiedView={true}
        onRowDeleted={onRowDeleted}
        setEstimate={() => undefined}
        allowSaveImage={true}
      ></EstimatesOverview>,
      el,
    );
  };

  onChange();
  model.on("change:estimates", onChange);
  model.on("change:colors", onChange);
  model.on("change:runNames", onChange);
}

function renderEstimatesPanel({ model, el }: RenderArgs) {
  const onChange = () => {
    const results = model.get("estimates");
    const colors = model.get("colors");
    const runNames = model.get("runNames");

    let estimates: ReData[] = [];
    if (results[0] == null) {
      estimates.push(results);
    } else {
      for (const estimate of Object.values(results)) {
        estimates.push(estimate as ReData);
      }
    }

    const onRowDeleted = createOnRowDeleted(estimates, (newEstimates) => {
      estimates = newEstimates;
      model.set("estimates", estimates);
    });

    prender(
      <EstimatesPanel
        estimatesData={estimates}
        runNames={runNames}
        colors={colors}
        renderer={mdRenderer}
        calculating={false}
        onRowDeleted={onRowDeleted}
        allowSaveImage={true}
      ></EstimatesPanel>,
      el,
    );
  };

  onChange();
  model.on("change:estimates", onChange);
  model.on("change:colors", onChange);
  model.on("change:runNames", onChange);
}

function createOnRowDeleted(
  estimates: ReData[],
  setEstimates: (estimates: ReData[]) => void,
) {
  return (rowId: string) => {
    // Clone estimates into a new object
    const newEstimates = JSON.parse(JSON.stringify(estimates)) as ReData[];

    // Splice out the estimate that was deleted
    const index = newEstimates.findIndex(
      (estimate) => estimate.jobParams.runName === rowId,
    );
    if (index >= 0) {
      newEstimates.splice(index, 1);
    }

    setEstimates(newEstimates);
  };
}

function renderHistogram({ model, el }: RenderArgs) {
  const onChange = () => {
    const buckets = model.get("buckets") as { [key: string]: number };
    const bucketMap = new Map(Object.entries(buckets));
    const shot_count = model.get("shot_count") as number;
    const shot_header = model.get("shot_header") as boolean;
    const labels = model.get("labels") as "raw" | "kets" | "none";
    const items = model.get("items") as "all" | "top-10" | "top-25";
    const sort = model.get("sort") as "a-to-z" | "high-to-low" | "low-to-high";

    prender(
      <Histogram
        data={bucketMap}
        shotCount={shot_count}
        filter={""}
        onFilter={() => undefined}
        shotsHeader={shot_header}
        labels={labels}
        items={items}
        sort={sort}
      ></Histogram>,
      el,
    );
  };

  onChange();
  model.on("change:buckets", onChange);
  model.on("change:shot_count", onChange);
  model.on("change:shot_header", onChange);
  model.on("change:labels", onChange);
  model.on("change:items", onChange);
  model.on("change:sort", onChange);
}

function renderCircuit({ model, el }: RenderArgs, session: CircuitSession) {
  const onChange = () => {
    const circuitJson = model.get("circuit_json") as string;
    if (session.circuitJson !== circuitJson) {
      session.circuitJson = circuitJson;
      session.viewState = undefined;
    }
    let restoring = session.viewState !== undefined;
    prender(
      <Circuit
        circuit={JSON.parse(circuitJson)}
        viewState={session.viewState}
        onRender={(renderer) => {
          // The first draw after a display update is the view we just exported.
          if (restoring) {
            restoring = false;
            return;
          }
          session.viewState = renderer.viewState;
          let svg: string;
          try {
            svg = renderer.exportSvg({ inlineStyles: true }).svg;
          } catch (error) {
            // An unsupported export must not prevent the live widget from rendering.
            console.error(
              "Could not export the circuit for notebook output.",
              error,
            );
            return;
          }
          if (model.get("_svg") !== svg) {
            model.set("_svg", svg);
            model.save_changes();
          }
        }}
        renderLocations={(locations) => {
          return {
            title: locations
              .map((loc) => `${loc.file}:${loc.line}:${loc.column}`)
              .join("\n"),
            href: "#",
          };
        }}
      ></Circuit>,
      el,
    );
  };

  onChange();
  model.on("change:circuit_json", onChange);
  return () => {
    model.off("change:circuit_json", onChange);
    prender(null, el);
  };
}

function renderAtoms({ model, el }: RenderArgs) {
  const onChange = () => {
    const machineLayout = model.get("machine_layout") as ZoneLayout;
    const traceData = model.get("trace_data") as TraceData;

    if (!machineLayout || !traceData) {
      return;
    }

    Atoms(el, machineLayout, traceData);
  };

  onChange();
  model.on("change:machine_layout", onChange);
  model.on("change:trace_data", onChange);
}

function renderMajorana({ model, el }: RenderArgs): () => void {
  const getInput = () =>
    [model.get("device_size"), model.get("trace")] as MajoranaInput;
  const getPresentation = (): MajoranaPresentationOptions => ({
    showQubitLabels: model.get("show_qubit_labels") as boolean,
    showMzmLabels: model.get("show_mzm_labels") as boolean,
  });
  const controller = Majorana(el, getInput(), {
    ...getPresentation(),
    initialView: model.get("initial_view") as MajoranaView,
  } satisfies MajoranaOptions);
  const onInputChange = () => controller.updateInput(getInput());
  const onPresentationChange = () =>
    controller.updatePresentation(getPresentation());

  model.on("change:device_size", onInputChange);
  model.on("change:trace", onInputChange);
  model.on("change:show_qubit_labels", onPresentationChange);
  model.on("change:show_mzm_labels", onPresentationChange);

  return () => {
    model.off("change:device_size", onInputChange);
    model.off("change:trace", onInputChange);
    model.off("change:show_qubit_labels", onPresentationChange);
    model.off("change:show_mzm_labels", onPresentationChange);
    controller.dispose();
  };
}

function renderEntanglement({ model, el }: RenderArgs) {
  /** Read model state and build the full props object for Entanglement. */
  function getWidgetProps(
    extra?: Partial<EntanglementProps>,
  ): EntanglementProps {
    const s1Entropies = model.get("s1_entropies") as number[];
    const mutualInformation = model.get("mutual_information") as number[][];
    const labels = model.get("labels") as string[];
    const selectedIndices = model.get("selected_indices") as number[] | null;
    const groups = model.get("groups") as Record<string, number[]> | null;
    const opts = (model.get("options") || {}) as Record<string, unknown>;
    const camelOpts: Record<string, unknown> = {};
    for (const [k, v] of Object.entries(opts)) {
      camelOpts[k.replace(/_([a-z])/g, (_, c) => c.toUpperCase())] = v;
    }

    return {
      s1Entropies,
      mutualInformation,
      labels,
      selectedIndices: selectedIndices ?? undefined,
      groups: groups ?? undefined,
      ...camelOpts,
      ...extra,
    } as EntanglementProps;
  }

  const onChange = () => {
    prender(<Entanglement {...getWidgetProps()} />, el);
  };

  onChange();
  model.on("change:s1_entropies", onChange);
  model.on("change:mutual_information", onChange);
  model.on("change:labels", onChange);
  model.on("change:selected_indices", onChange);
  model.on("change:groups", onChange);
  model.on("change:options", onChange);
}

function renderMoleculeViewer({ model, el }: RenderArgs) {
  const onChange = () => {
    const moleculeData = model.get("molecule_data") as string;
    const cubeData = model.get("cube_data") as { [key: string]: string };
    const isoval = model.get("isoval") as number;
    prender(
      <MoleculeViewer
        moleculeData={moleculeData}
        cubeData={cubeData || {}}
        isoValue={isoval}
      ></MoleculeViewer>,
      el,
    );
  };
  onChange();
  model.on("change:molecule_data", onChange);
  model.on("change:cube_data", onChange);
  model.on("change:isoval", onChange);
}
