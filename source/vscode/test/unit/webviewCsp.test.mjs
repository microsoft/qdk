// Copyright (c) Microsoft Corporation.
// Licensed under the MIT License.

import assert from "node:assert/strict";
import { dirname, resolve } from "node:path";
import { describe, it } from "node:test";
import { fileURLToPath } from "node:url";
import { build } from "esbuild";
import { JSDOM } from "jsdom";

const thisDir = dirname(fileURLToPath(import.meta.url));
const CSP_SOURCE = "https://file+.vscode-resource.vscode-cdn.net";
const EXTENSION_OUT_ROOT = { path: "/ext/out" };
const OUT_URI = `${CSP_SOURCE}/ext/out`;
const GITHUB_CSS = `${OUT_URI}/katex/github-markdown-dark.css`;
const KATEX_CSS = `${OUT_URI}/katex/katex.min.css`;

async function importBundled(relPath, stubs) {
  const bundled = await build({
    stdin: {
      contents: `export * from ${JSON.stringify(resolve(thisDir, relPath))};\nexport * as vscodeStub from "vscode";`,
      resolveDir: thisDir,
      loader: "ts",
    },
    bundle: true,
    write: false,
    format: "esm",
    platform: "neutral",
    target: ["es2022"],
    plugins: [
      {
        name: "unit-stubs",
        setup(api) {
          api.onResolve({ filter: /.*/ }, ({ path }) =>
            path in stubs ? { path, namespace: "stub" } : null,
          );
          api.onLoad({ filter: /.*/, namespace: "stub" }, ({ path }) => ({
            contents: stubs[path],
            loader: "js",
          }));
        },
      },
    ],
  });
  const encoded = Buffer.from(bundled.outputFiles[0].text).toString("base64");
  return import(`data:text/javascript;base64,${encoded}`);
}

function createMockPanel(initialOptions = {}) {
  const state = { optionsAtHtmlAssign: undefined, assignedHtml: "" };
  let onDispose;
  const panel = {
    webview: {
      cspSource: CSP_SOURCE,
      asWebviewUri: (uri) => ({ toString: () => `${CSP_SOURCE}${uri.path}` }),
      options: initialOptions,
      onDidReceiveMessage: () => ({ dispose() {} }),
      postMessage: () => {},
      set html(value) {
        state.optionsAtHtmlAssign = { ...this.options };
        state.assignedHtml = value;
      },
    },
    onDidDispose: (cb) => (onDispose = cb),
    dispose: () => onDispose?.(),
  };
  return { panel, state };
}

function assertStrictWebviewHtml(html, { workerSrc, stylesheets, scriptSrc }) {
  const { document } = new JSDOM(html).window;
  const meta = [...document.querySelectorAll("meta[http-equiv]")].find(
    (el) =>
      el.getAttribute("http-equiv")?.toLowerCase() ===
      "content-security-policy",
  );
  const content = meta?.getAttribute("content")?.trim();
  assert.ok(content, "Expected a non-empty Content-Security-Policy <meta> tag");

  const csp = Object.fromEntries(
    content
      .split(";")
      .map((p) => p.trim())
      .filter(Boolean)
      .map((p) => [p.split(/\s+/)[0].toLowerCase(), p.split(/\s+/).slice(1)]),
  );

  assert.deepEqual(csp, {
    "default-src": ["'none'"],
    "img-src": [CSP_SOURCE],
    "style-src": [CSP_SOURCE, "'unsafe-inline'"],
    "font-src": [CSP_SOURCE],
    "script-src": [CSP_SOURCE],
    ...(workerSrc ? { "worker-src": workerSrc } : {}),
  });
  assert.ok(!csp["script-src"].includes("'unsafe-inline'"));
  assert.ok(!Object.values(csp).flat().includes("'unsafe-eval'"));

  const scripts = [...document.querySelectorAll("script")];
  assert.ok(scripts.length > 0, "Expected at least one external <script> tag");
  for (const script of scripts) {
    assert.ok(script.getAttribute("src")?.trim(), script.outerHTML);
    assert.equal((script.textContent ?? "").trim(), "");
  }
  assert.ok(!html.includes("window.resourcesUri"));

  const hrefs = [...document.querySelectorAll('link[rel="stylesheet"]')].map(
    (el) => el.getAttribute("href"),
  );
  assert.deepEqual(hrefs, stylesheets);
  assert.deepEqual(
    scripts.map((el) => el.getAttribute("src")),
    [scriptSrc],
  );
}

function assertScopedOptions(options, extra = {}) {
  assert.deepEqual(options, {
    enableScripts: true,
    localResourceRoots: [EXTENSION_OUT_ROOT],
    ...extra,
  });
  assert.equal("enableCommandUris" in options, false);
}

describe("Circuit editor webview CSP and options", () => {
  it("sets scoped options before HTML and emits strict CSP with blob worker-src", async () => {
    const { CircuitEditorProvider } = await importBundled(
      "../../src/circuitEditor.ts",
      {
        vscode: `export const Uri = { joinPath: (b, ...s) => ({ path: [b.path, ...s].join("/") }) };
export const workspace = { onDidChangeTextDocument: () => ({ dispose() {} }) };
export const window = { registerCustomEditorProvider: () => ({ dispose() {} }) };
export class WorkspaceEdit {}
export class Range {}`,
        "./run": `export const runProgramInTerminal = () => {};`,
      },
    );

    const { panel, state } = createMockPanel({
      enableCommandUris: true,
      localResourceRoots: [{ path: "/workspace" }],
    });
    const document = {
      uri: { toString: () => "file:///test.qsc" },
      fileName: "/test.qsc",
      getText: () => "{}",
    };

    const provider = new CircuitEditorProvider({
      extensionUri: { path: "/ext" },
    });
    await provider.resolveCustomTextEditor(document, panel);

    assertScopedOptions(state.optionsAtHtmlAssign);
    assertStrictWebviewHtml(state.assignedHtml, {
      workerSrc: ["blob:"],
      stylesheets: [GITHUB_CSS, KATEX_CSS, `${OUT_URI}/webview/webview.css`],
      scriptSrc: `${OUT_URI}/webview/editor.js`,
    });
    panel.dispose();
  });
});

describe("Bloch sphere webview CSP and options", () => {
  const blochAssets = {
    stylesheets: [GITHUB_CSS, KATEX_CSS, `${OUT_URI}/webview/bloch.css`],
    scriptSrc: `${OUT_URI}/webview/bloch.js`,
  };

  async function loadBlochModule() {
    const mod = await importBundled("../../src/blochPanel.ts", {
      vscode: `export const Uri = { joinPath: (b, ...s) => ({ path: [b.path, ...s].join("/") }) };
export const ViewColumn = { Active: 1 };
export const registeredCommands = new Map();
export const createdPanels = [];
export let nextPanel;
export const setNextPanel = (panel) => { nextPanel = panel; };
export const window = {
  registerWebviewPanelSerializer: () => ({ dispose() {} }),
  createWebviewPanel: (_type, _title, _col, options) => {
    createdPanels.push(options);
    return nextPanel;
  },
};
export const commands = {
  registerCommand: (id, cb) => { registeredCommands.set(id, cb); return { dispose() {} }; },
};`,
      "qsharp-lang": `export const log = { info() {}, error() {} };`,
      "./common": `export const qsharpExtensionId = "qsharp-vscode";`,
    });
    mod.registerBlochCommand({
      extensionUri: { path: "/ext" },
      subscriptions: [],
    });
    return mod;
  }

  it("creates Bloch panel with scoped options, strict CSP, and no inline scripts", async () => {
    const { vscodeStub } = await loadBlochModule();
    const { panel, state } = createMockPanel();
    vscodeStub.setNextPanel(panel);

    await vscodeStub.registeredCommands.get("qsharp-vscode.showBloch")();

    assert.equal(vscodeStub.createdPanels.length, 1);
    assertScopedOptions(vscodeStub.createdPanels[0], {
      enableFindWidget: true,
      retainContextWhenHidden: true,
    });
    assertScopedOptions(state.optionsAtHtmlAssign);
    assertStrictWebviewHtml(state.assignedHtml, blochAssets);
    panel.dispose();
  });

  it("resets persisted options before assigning HTML during deserializeWebviewPanel", async () => {
    const { BlochViewPanelSerializer } = await loadBlochModule();
    const { panel, state } = createMockPanel({
      enableCommandUris: true,
      enableScripts: true,
      localResourceRoots: [{ path: "/workspace" }],
    });

    await new BlochViewPanelSerializer().deserializeWebviewPanel(panel);

    assertScopedOptions(state.optionsAtHtmlAssign);
    assertStrictWebviewHtml(state.assignedHtml, blochAssets);
    panel.dispose();
  });
});
