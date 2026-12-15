// Copyright (c) Microsoft Corporation.
// Licensed under the MIT License.

import { assert } from "chai";
import * as vscode from "vscode";
import { BlochViewPanelSerializer } from "../../../src/blochPanel";
import { CircuitEditorProvider } from "../../../src/circuitEditor";

const CSP_SOURCE = "https://file+.vscode-resource.vscode-cdn.net";

function extractCspDirectives(html: string): Map<string, string[]> {
  const metaPos = html
    .toLowerCase()
    .indexOf('http-equiv="content-security-policy"');
  assert.isAtLeast(metaPos, 0, "Expected Content-Security-Policy <meta> tag");

  const metaEnd = html.indexOf(">", metaPos);
  const metaSlice = html.slice(metaPos, metaEnd === -1 ? html.length : metaEnd);
  const contentKey = 'content="';
  const contentStart = metaSlice.toLowerCase().indexOf(contentKey);
  assert.isAtLeast(contentStart, 0, "Expected CSP content attribute");

  const valueStart = contentStart + contentKey.length;
  const valueEnd = metaSlice.indexOf('"', valueStart);
  assert.isAtLeast(valueEnd, 0, "Expected closing quote on CSP content");

  const directives = new Map<string, string[]>();
  for (const part of metaSlice.slice(valueStart, valueEnd).split(";")) {
    const tokens = part.trim().split(" ").filter(Boolean);
    if (tokens.length > 0) {
      directives.set(tokens[0].toLowerCase(), tokens.slice(1));
    }
  }
  return directives;
}

function assertExternalScriptsOnly(html: string) {
  const chunks = html.toLowerCase().split("<script").slice(1);
  assert.isAbove(chunks.length, 0, "Expected at least one <script> tag");
  for (const chunk of chunks) {
    const openEnd = chunk.indexOf(">");
    assert.isAtLeast(openEnd, 0, "Expected closing '>' on <script> tag");
    const openTag = chunk.slice(0, openEnd);
    const srcStart = openTag.indexOf('src="');
    assert.isAtLeast(srcStart, 0, "Expected <script> tag to have src");
    const srcEnd = openTag.indexOf('"', srcStart + 5);
    assert.isAbove(srcEnd, srcStart + 5, "Expected non-empty script src");
    const nextTag = chunk.indexOf("<", openEnd + 1);
    const body = chunk.slice(openEnd + 1, nextTag === -1 ? undefined : nextTag);
    assert.equal(body.trim(), "", "Expected no inline script body");
  }
  assert.notInclude(html, "window.resourcesUri");
}

function createMockPanel(initialOptions: vscode.WebviewOptions = {}) {
  const state: {
    optionsAtHtmlAssign?: vscode.WebviewOptions;
    assignedHtml: string;
  } = { assignedHtml: "" };
  let onDispose: (() => void) | undefined;

  const panel = {
    webview: {
      cspSource: CSP_SOURCE,
      asWebviewUri: (uri: vscode.Uri) =>
        vscode.Uri.parse(`${CSP_SOURCE}${uri.path}`),
      options: initialOptions,
      onDidReceiveMessage: () => ({ dispose() {} }),
      postMessage: async () => true,
      set html(value: string) {
        state.optionsAtHtmlAssign = { ...this.options };
        state.assignedHtml = value;
      },
    },
    onDidDispose: (cb: () => void) => {
      onDispose = cb;
      return { dispose() {} };
    },
    dispose: () => onDispose?.(),
  };

  return { panel: panel as unknown as vscode.WebviewPanel, state };
}

function assertStrictWebviewHtml(
  html: string,
  expected: { workerSrc?: string[] },
) {
  const csp = extractCspDirectives(html);
  assert.deepEqual(csp.get("default-src"), ["'none'"]);
  assert.deepEqual(csp.get("script-src"), [CSP_SOURCE]);
  assert.notInclude(csp.get("script-src") ?? [], "'unsafe-inline'");
  assert.notInclude([...csp.values()].flat(), "'unsafe-eval'");
  if (expected.workerSrc) {
    assert.deepEqual(csp.get("worker-src"), expected.workerSrc);
  } else {
    assert.isFalse(csp.has("worker-src"));
  }
  assertExternalScriptsOnly(html);
}

function assertScopedOptions(
  options: vscode.WebviewOptions | undefined,
  expectedOutRoot: vscode.Uri,
) {
  assert.isDefined(options);
  assert.equal(options!.enableScripts, true);
  assert.deepEqual(
    options!.localResourceRoots?.map((u) => u.toString()),
    [expectedOutRoot.toString()],
  );
  assert.notProperty(options!, "enableCommandUris");
}

suite("Webview CSP and resource scoping", () => {
  const extensionUri = vscode.Uri.parse("file:///ext");
  const outRoot = vscode.Uri.joinPath(extensionUri, "out");

  test("Circuit editor sets scoped options before HTML and emits strict CSP with blob worker-src", async () => {
    const { panel, state } = createMockPanel({
      enableCommandUris: true,
      localResourceRoots: [vscode.Uri.parse("file:///workspace")],
    });
    const document = {
      uri: vscode.Uri.parse("file:///test.qsc"),
      fileName: "/test.qsc",
      getText: () => "{}",
    } as unknown as vscode.TextDocument;

    const provider = new CircuitEditorProvider({
      extensionUri,
    } as vscode.ExtensionContext);
    await provider.resolveCustomTextEditor(document, panel);

    assertScopedOptions(state.optionsAtHtmlAssign, outRoot);
    assertStrictWebviewHtml(state.assignedHtml, { workerSrc: ["blob:"] });
    panel.dispose();
  });

  test("Bloch sphere serializer resets persisted options before HTML and emits strict CSP", async () => {
    const { panel, state } = createMockPanel({
      enableCommandUris: true,
      enableScripts: true,
      localResourceRoots: [vscode.Uri.parse("file:///workspace")],
    });

    await new BlochViewPanelSerializer(extensionUri).deserializeWebviewPanel(
      panel,
    );

    assertScopedOptions(state.optionsAtHtmlAssign, outRoot);
    assertStrictWebviewHtml(state.assignedHtml, {});
    panel.dispose();
  });
});
