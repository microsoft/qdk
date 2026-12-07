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

async function importBundled(relPath, stubs = {}) {
  const bundled = await build({
    entryPoints: [resolve(thisDir, relPath)],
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

const {
  getBlochWebviewHtml,
  getBlochWebviewOptions,
  getBlochWebviewPanelOptions,
  getCircuitEditorWebviewHtml,
  getCircuitEditorWebviewOptions,
} = await importBundled("../../src/webviewHtml.ts");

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

describe("Circuit editor webview HTML and options", () => {
  const webviewCss = `${OUT_URI}/webview/webview.css`;
  const scriptUri = `${OUT_URI}/webview/editor.js`;

  it("emits strict CSP with blob worker-src, no inline scripts, and expected assets", () => {
    const html = getCircuitEditorWebviewHtml({
      cspSource: CSP_SOURCE,
      githubCss: GITHUB_CSS,
      katexCss: KATEX_CSS,
      webviewCss,
      scriptUri,
    });
    assertStrictWebviewHtml(html, {
      workerSrc: ["blob:"],
      stylesheets: [GITHUB_CSS, KATEX_CSS, webviewCss],
      scriptSrc: scriptUri,
    });
  });

  it("restricts localResourceRoots to extension out/ and omits enableCommandUris", () => {
    assertScopedOptions(getCircuitEditorWebviewOptions(EXTENSION_OUT_ROOT));
  });
});

describe("Bloch sphere webview HTML and options", () => {
  const blochCss = `${OUT_URI}/webview/bloch.css`;
  const blochJs = `${OUT_URI}/webview/bloch.js`;

  it("emits strict CSP without unnecessary directives, no inline scripts, and expected assets", () => {
    const html = getBlochWebviewHtml({
      cspSource: CSP_SOURCE,
      githubCss: GITHUB_CSS,
      katexCss: KATEX_CSS,
      blochCss,
      blochJs,
    });
    assertStrictWebviewHtml(html, {
      stylesheets: [GITHUB_CSS, KATEX_CSS, blochCss],
      scriptSrc: blochJs,
    });
  });

  it("restricts localResourceRoots and omits enableCommandUris on creation and restoration", () => {
    assertScopedOptions(getBlochWebviewPanelOptions(EXTENSION_OUT_ROOT), {
      enableFindWidget: true,
      retainContextWhenHidden: true,
    });
    assertScopedOptions(getBlochWebviewOptions(EXTENSION_OUT_ROOT));
  });

  it("resets persisted options before assigning HTML during deserializeWebviewPanel", async () => {
    const { BlochViewPanelSerializer, registerBlochCommand } =
      await importBundled("../../src/blochPanel.ts", {
        vscode: `export const Uri = { joinPath: (b, ...s) => ({ path: [b.path, ...s].join("/") }) };
export const ViewColumn = { Active: 1 };
export const window = { registerWebviewPanelSerializer: () => ({ dispose() {} }), createWebviewPanel() { throw new Error("unexpected"); } };
export const commands = { registerCommand: () => ({ dispose() {} }) };`,
        "qsharp-lang": `export const log = { info() {}, error() {} };`,
        "./common": `export const qsharpExtensionId = "qsharp-vscode";`,
      });
    registerBlochCommand({ extensionUri: { path: "/ext" }, subscriptions: [] });

    let optionsAtHtmlAssign, assignedHtml, onDispose;
    const mockPanel = {
      webview: {
        cspSource: CSP_SOURCE,
        asWebviewUri: (uri) => ({ toString: () => `${CSP_SOURCE}${uri.path}` }),
        options: {
          enableCommandUris: true,
          enableScripts: true,
          localResourceRoots: [{ path: "/workspace" }],
        },
        set html(value) {
          optionsAtHtmlAssign = { ...this.options };
          assignedHtml = value;
        },
      },
      onDidDispose: (cb) => (onDispose = cb),
      dispose: () => onDispose?.(),
    };

    await new BlochViewPanelSerializer().deserializeWebviewPanel(mockPanel);
    assertScopedOptions(optionsAtHtmlAssign);
    assertStrictWebviewHtml(assignedHtml, {
      stylesheets: [GITHUB_CSS, KATEX_CSS, blochCss],
      scriptSrc: blochJs,
    });
    mockPanel.dispose();
  });
});
