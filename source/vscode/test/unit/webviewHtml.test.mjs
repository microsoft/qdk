// Copyright (c) Microsoft Corporation.
// Licensed under the MIT License.

import assert from "node:assert/strict";
import { dirname, resolve } from "node:path";
import { describe, it } from "node:test";
import { fileURLToPath } from "node:url";
import { build } from "esbuild";
import { JSDOM } from "jsdom";

const thisDir = dirname(fileURLToPath(import.meta.url));
const webviewHtmlPath = resolve(thisDir, "../../src/webviewHtml.ts");

const bundled = await build({
  entryPoints: [webviewHtmlPath],
  bundle: true,
  write: false,
  format: "esm",
  platform: "neutral",
  target: ["es2022"],
});

const moduleUrl = `data:text/javascript;base64,${Buffer.from(bundled.outputFiles[0].text).toString("base64")}`;

const {
  getBlochWebviewHtml,
  getBlochWebviewOptions,
  getBlochWebviewPanelOptions,
  getCircuitEditorWebviewHtml,
  getCircuitEditorWebviewOptions,
} = await import(moduleUrl);

const CSP_SOURCE = "https://file+.vscode-resource.vscode-cdn.net";
const EXTENSION_OUT_ROOT = { path: "/ext/out" };

/**
 * Extract the Content-Security-Policy meta tag content and parse it into a
 * directive -> tokens map.
 */
function parseCspDirectives(html) {
  const { document } = new JSDOM(html).window;
  const meta = [...document.querySelectorAll("meta[http-equiv]")].find(
    (el) =>
      el.getAttribute("http-equiv")?.toLowerCase() ===
      "content-security-policy",
  );
  assert.ok(meta, "Expected a Content-Security-Policy <meta> tag");

  const content = meta.getAttribute("content")?.trim();
  assert.ok(content, "Expected non-empty CSP content attribute");

  const directives = new Map();
  for (const rawPart of content.split(";")) {
    const part = rawPart.trim();
    if (!part) continue;
    const [name, ...values] = part.split(/\s+/);
    directives.set(name.toLowerCase(), values);
  }
  return directives;
}

/**
 * Assert that every <script> tag in the HTML loads an external script via src
 * and contains no inline code.
 */
function assertNoInlineScripts(html) {
  const { document } = new JSDOM(html).window;
  const scripts = [...document.querySelectorAll("script")];
  assert.ok(scripts.length > 0, "Expected at least one external <script> tag");
  for (const script of scripts) {
    const src = script.getAttribute("src")?.trim();
    assert.ok(
      src,
      `Expected <script> tag to have a non-empty src attribute, got: ${script.outerHTML}`,
    );
    assert.equal(
      (script.textContent ?? "").trim(),
      "",
      `Expected no inline script body, got: ${(script.textContent ?? "").trim()}`,
    );
  }
  assert.ok(
    !html.includes("window.resourcesUri"),
    "Expected unused window.resourcesUri inline assignment to be removed",
  );
}

describe("Circuit editor webview HTML and options", () => {
  const html = getCircuitEditorWebviewHtml({
    cspSource: CSP_SOURCE,
    githubCss: `${CSP_SOURCE}/out/katex/github-markdown-dark.css`,
    katexCss: `${CSP_SOURCE}/out/katex/katex.min.css`,
    webviewCss: `${CSP_SOURCE}/out/webview/webview.css`,
    scriptUri: `${CSP_SOURCE}/out/webview/editor.js`,
  });

  it("includes a strict CSP meta tag allowing blob workers for state visualization", () => {
    const csp = parseCspDirectives(html);

    assert.deepEqual(csp.get("default-src"), ["'none'"]);
    assert.deepEqual(csp.get("img-src"), [CSP_SOURCE]);
    assert.deepEqual(csp.get("style-src"), [CSP_SOURCE, "'unsafe-inline'"]);
    assert.deepEqual(csp.get("font-src"), [CSP_SOURCE]);
    assert.deepEqual(csp.get("script-src"), [CSP_SOURCE]);
    assert.deepEqual(csp.get("worker-src"), ["blob:"]);
    assert.equal(csp.has("connect-src"), false);

    assert.ok(!csp.get("script-src").includes("'unsafe-inline'"));
    for (const [directive, values] of csp.entries()) {
      assert.ok(
        !values.includes("'unsafe-eval'"),
        `Directive ${directive} must not allow 'unsafe-eval'`,
      );
    }
  });

  it("contains no inline scripts", () => {
    assertNoInlineScripts(html);
  });

  it("includes expected stylesheet and script links", () => {
    assert.ok(
      html.includes(`href="${CSP_SOURCE}/out/katex/github-markdown-dark.css"`),
    );
    assert.ok(html.includes(`href="${CSP_SOURCE}/out/katex/katex.min.css"`));
    assert.ok(html.includes(`href="${CSP_SOURCE}/out/webview/webview.css"`));
    assert.ok(html.includes(`src="${CSP_SOURCE}/out/webview/editor.js"`));
  });

  it("restricts localResourceRoots to extension out/ and does not enable command URIs", () => {
    const options = getCircuitEditorWebviewOptions(EXTENSION_OUT_ROOT);
    assert.equal(options.enableScripts, true);
    assert.deepEqual(options.localResourceRoots, [EXTENSION_OUT_ROOT]);
    assert.equal(
      Object.prototype.hasOwnProperty.call(options, "enableCommandUris"),
      false,
    );
  });
});

describe("Bloch sphere webview HTML and options", () => {
  const html = getBlochWebviewHtml({
    cspSource: CSP_SOURCE,
    githubCss: `${CSP_SOURCE}/out/katex/github-markdown-dark.css`,
    katexCss: `${CSP_SOURCE}/out/katex/katex.min.css`,
    blochCss: `${CSP_SOURCE}/out/webview/bloch.css`,
    blochJs: `${CSP_SOURCE}/out/webview/bloch.js`,
  });

  it("includes a strict CSP meta tag without unnecessary directives", () => {
    const csp = parseCspDirectives(html);

    assert.deepEqual(csp.get("default-src"), ["'none'"]);
    assert.deepEqual(csp.get("img-src"), [CSP_SOURCE]);
    assert.deepEqual(csp.get("style-src"), [CSP_SOURCE, "'unsafe-inline'"]);
    assert.deepEqual(csp.get("font-src"), [CSP_SOURCE]);
    assert.deepEqual(csp.get("script-src"), [CSP_SOURCE]);
    assert.equal(csp.has("worker-src"), false);
    assert.equal(csp.has("connect-src"), false);

    assert.ok(!csp.get("script-src").includes("'unsafe-inline'"));
    for (const [directive, values] of csp.entries()) {
      assert.ok(
        !values.includes("'unsafe-eval'"),
        `Directive ${directive} must not allow 'unsafe-eval'`,
      );
    }
  });

  it("contains no inline scripts", () => {
    assertNoInlineScripts(html);
  });

  it("includes expected stylesheet and script links", () => {
    assert.ok(
      html.includes(`href="${CSP_SOURCE}/out/katex/github-markdown-dark.css"`),
    );
    assert.ok(html.includes(`href="${CSP_SOURCE}/out/katex/katex.min.css"`));
    assert.ok(html.includes(`href="${CSP_SOURCE}/out/webview/bloch.css"`));
    assert.ok(html.includes(`src="${CSP_SOURCE}/out/webview/bloch.js"`));
  });

  it("restricts localResourceRoots and does not enable command URIs on panel creation", () => {
    const options = getBlochWebviewPanelOptions(EXTENSION_OUT_ROOT);
    assert.notEqual(options.enableCommandUris, true);
    assert.equal(
      Object.prototype.hasOwnProperty.call(options, "enableCommandUris"),
      false,
    );
    assert.equal(options.enableScripts, true);
    assert.equal(options.enableFindWidget, true);
    assert.equal(options.retainContextWhenHidden, true);
    assert.deepEqual(options.localResourceRoots, [EXTENSION_OUT_ROOT]);
  });

  it("resets webview options on panel initialization and serializer restoration", () => {
    const options = getBlochWebviewOptions(EXTENSION_OUT_ROOT);
    assert.equal(options.enableScripts, true);
    assert.deepEqual(options.localResourceRoots, [EXTENSION_OUT_ROOT]);
    assert.equal(
      Object.prototype.hasOwnProperty.call(options, "enableCommandUris"),
      false,
    );
    assert.equal(
      Object.prototype.hasOwnProperty.call(options, "enableFindWidget"),
      false,
    );
    assert.equal(
      Object.prototype.hasOwnProperty.call(options, "retainContextWhenHidden"),
      false,
    );
  });

  it("resets persisted options before assigning HTML during deserializeWebviewPanel", async () => {
    const blochPanelPath = resolve(thisDir, "../../src/blochPanel.ts");
    const blochBundle = await build({
      entryPoints: [blochPanelPath],
      bundle: true,
      write: false,
      format: "esm",
      platform: "neutral",
      target: ["es2022"],
      plugins: [
        {
          name: "stub-vscode-and-qsharp-lang",
          setup(buildApi) {
            buildApi.onResolve({ filter: /^vscode$/ }, () => ({
              path: "vscode",
              namespace: "stub",
            }));
            buildApi.onResolve({ filter: /^qsharp-lang$/ }, () => ({
              path: "qsharp-lang",
              namespace: "stub",
            }));
            buildApi.onResolve({ filter: /^\.\/common$/ }, () => ({
              path: "./common",
              namespace: "stub",
            }));
            buildApi.onLoad({ filter: /^vscode$/, namespace: "stub" }, () => ({
              contents: `
                export const Uri = {
                  joinPath(base, ...segments) {
                    return { path: [base.path, ...segments].join("/") };
                  },
                };
                export const ViewColumn = { Active: 1 };
                export const registeredSerializers = [];
                export const window = {
                  registerWebviewPanelSerializer(viewType, serializer) {
                    registeredSerializers.push({ viewType, serializer });
                    return { dispose() {} };
                  },
                  createWebviewPanel() {
                    throw new Error("unexpected createWebviewPanel call");
                  },
                };
                export const commands = {
                  registerCommand() {
                    return { dispose() {} };
                  },
                };
              `,
              loader: "js",
            }));
            buildApi.onLoad(
              { filter: /^qsharp-lang$/, namespace: "stub" },
              () => ({
                contents: `
                  export const log = { info() {}, error() {} };
                `,
                loader: "js",
              }),
            );
            buildApi.onLoad(
              { filter: /^\.\/common$/, namespace: "stub" },
              () => ({
                contents: `
                  export const qsharpExtensionId = "qsharp-vscode";
                `,
                loader: "js",
              }),
            );
          },
        },
      ],
    });

    const blochModuleUrl = `data:text/javascript;base64,${Buffer.from(blochBundle.outputFiles[0].text).toString("base64")}`;
    const { BlochViewPanelSerializer, registerBlochCommand } = await import(
      blochModuleUrl
    );

    registerBlochCommand({
      extensionUri: { path: "/ext" },
      subscriptions: [],
    });

    let currentOptions = {
      enableCommandUris: true,
      enableScripts: true,
      localResourceRoots: [{ path: "/workspace" }],
    };
    let optionsAtHtmlAssign;
    let assignedHtml = "";
    let disposeHandler;

    const mockPanel = {
      webview: {
        cspSource: CSP_SOURCE,
        asWebviewUri(uri) {
          return {
            toString() {
              return `${CSP_SOURCE}${uri.path}`;
            },
          };
        },
        get options() {
          return currentOptions;
        },
        set options(next) {
          currentOptions = next;
        },
        get html() {
          return assignedHtml;
        },
        set html(value) {
          optionsAtHtmlAssign = { ...currentOptions };
          assignedHtml = value;
        },
      },
      onDidDispose(cb) {
        disposeHandler = cb;
      },
      dispose() {
        disposeHandler?.();
      },
    };

    const serializer = new BlochViewPanelSerializer();
    await serializer.deserializeWebviewPanel(mockPanel);

    assert.ok(optionsAtHtmlAssign, "Expected panel.webview.html to be set");
    assert.equal(optionsAtHtmlAssign.enableScripts, true);
    assert.deepEqual(optionsAtHtmlAssign.localResourceRoots, [
      { path: "/ext/out" },
    ]);
    assert.notEqual(optionsAtHtmlAssign.enableCommandUris, true);
    assert.equal(
      Object.prototype.hasOwnProperty.call(
        optionsAtHtmlAssign,
        "enableCommandUris",
      ),
      false,
    );
    assert.deepEqual(parseCspDirectives(assignedHtml).get("default-src"), [
      "'none'",
    ]);
    assertNoInlineScripts(assignedHtml);

    mockPanel.dispose();
  });
});
