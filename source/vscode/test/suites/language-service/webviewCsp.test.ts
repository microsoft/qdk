// Copyright (c) Microsoft Corporation.
// Licensed under the MIT License.

import { assert } from "chai";
import * as vscode from "vscode";
import {
  blochPanelOptions,
  BlochViewPanelSerializer,
} from "../../../src/blochPanel";
import { CircuitEditorProvider } from "../../../src/circuitEditor";

const CSP_SOURCE = "https://file+.vscode-resource.vscode-cdn.net";

type ParsedTag = {
  name: string;
  attrs: Map<string, string>;
  body: string;
};

function parseTags(html: string): ParsedTag[] {
  const tags: ParsedTag[] = [];
  let i = 0;
  while (i < html.length) {
    const start = html.indexOf("<", i);
    if (start === -1) break;
    if (
      html[start + 1] === "!" ||
      html[start + 1] === "/" ||
      html[start + 1] === "?"
    ) {
      const end = html.indexOf(">", start + 1);
      i = end === -1 ? html.length : end + 1;
      continue;
    }

    let end = start + 1;
    let quote: string | null = null;
    while (end < html.length) {
      const ch = html[end];
      if (quote) {
        if (ch === quote) quote = null;
      } else if (ch === '"' || ch === "'") {
        quote = ch;
      } else if (ch === ">") {
        break;
      }
      end++;
    }
    if (end >= html.length) break;

    const raw = html.slice(start + 1, end).trim();
    const selfClosing = raw.endsWith("/");
    const content = selfClosing ? raw.slice(0, -1).trim() : raw;
    const nameMatch = content.match(/^([a-zA-Z0-9-]+)/);
    if (!nameMatch) {
      i = end + 1;
      continue;
    }

    const name = nameMatch[1].toLowerCase();
    const attrs = new Map<string, string>();
    const attrText = content.slice(nameMatch[0].length);
    for (const m of attrText.matchAll(
      /([a-zA-Z0-9:-]+)\s*=\s*(?:"([^"]*)"|'([^']*)')/g,
    )) {
      attrs.set(m[1].toLowerCase(), m[2] ?? m[3] ?? "");
    }

    let body = "";
    i = end + 1;
    if (!selfClosing && name === "script") {
      const lower = html.toLowerCase();
      let closePos = lower.indexOf("</script", i);
      while (closePos !== -1) {
        const afterName = closePos + "</script".length;
        const closeEnd = html.indexOf(">", afterName);
        if (closeEnd !== -1 && html.slice(afterName, closeEnd).trim() === "") {
          body = html.slice(i, closePos);
          i = closeEnd + 1;
          break;
        }
        closePos = lower.indexOf("</script", afterName);
      }
    }
    tags.push({ name, attrs, body });
  }
  return tags;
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
  expected: { workerSrc?: string[]; stylesheets: string[]; scriptSrc: string },
) {
  const tags = parseTags(html);
  const cspMeta = tags.find(
    (t) =>
      t.name === "meta" &&
      t.attrs.get("http-equiv")?.toLowerCase() === "content-security-policy",
  );
  const content = cspMeta?.attrs.get("content")?.trim();
  assert.isOk(content, "Expected a non-empty Content-Security-Policy <meta>");

  const csp = Object.fromEntries(
    content!
      .split(";")
      .map((p) => p.trim())
      .filter(Boolean)
      .map((p) => {
        const [name, ...values] = p.split(/\s+/);
        return [name.toLowerCase(), values];
      }),
  );

  assert.deepEqual(csp, {
    "default-src": ["'none'"],
    "img-src": [CSP_SOURCE],
    "style-src": [CSP_SOURCE, "'unsafe-inline'"],
    "font-src": [CSP_SOURCE],
    "script-src": [CSP_SOURCE],
    ...(expected.workerSrc ? { "worker-src": expected.workerSrc } : {}),
  });
  assert.notInclude(csp["script-src"], "'unsafe-inline'");
  assert.notInclude(Object.values(csp).flat(), "'unsafe-eval'");

  const scripts = tags.filter((t) => t.name === "script");
  assert.isAbove(scripts.length, 0, "Expected at least one <script> tag");
  for (const script of scripts) {
    assert.isOk(script.attrs.get("src")?.trim(), "Expected external script");
    assert.equal(script.body.trim(), "", "Expected no inline script body");
  }
  assert.notInclude(html, "window.resourcesUri");

  const stylesheets = tags
    .filter((t) => t.name === "link" && t.attrs.get("rel") === "stylesheet")
    .map((t) => t.attrs.get("href"));
  assert.deepEqual(stylesheets, expected.stylesheets);
  assert.deepEqual(
    scripts.map((t) => t.attrs.get("src")),
    [expected.scriptSrc],
  );
}

function assertScopedOptions(
  options: (vscode.WebviewOptions & vscode.WebviewPanelOptions) | undefined,
  expectedOutRoot: vscode.Uri,
  extra: vscode.WebviewPanelOptions = {},
) {
  assert.isDefined(options);
  assert.equal(options!.enableScripts, true);
  assert.deepEqual(
    options!.localResourceRoots?.map((u) => u.toString()),
    [expectedOutRoot.toString()],
  );
  assert.notProperty(options!, "enableCommandUris");
  for (const [key, value] of Object.entries(extra)) {
    assert.equal((options as Record<string, unknown>)[key], value);
  }
}

suite("Webview CSP and resource scoping", () => {
  const extensionUri = vscode.Uri.parse("file:///ext");
  const outRoot = vscode.Uri.joinPath(extensionUri, "out");
  const outUri = vscode.Uri.parse(`${CSP_SOURCE}${outRoot.path}`).toString();
  const githubCss = `${outUri}/katex/github-markdown-dark.css`;
  const katexCss = `${outUri}/katex/katex.min.css`;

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
    assertStrictWebviewHtml(state.assignedHtml, {
      workerSrc: ["blob:"],
      stylesheets: [githubCss, katexCss, `${outUri}/webview/webview.css`],
      scriptSrc: `${outUri}/webview/editor.js`,
    });
    panel.dispose();
  });

  test("Bloch sphere panel creation restricts localResourceRoots and omits enableCommandUris", () => {
    assertScopedOptions(blochPanelOptions(extensionUri), outRoot, {
      enableFindWidget: true,
      retainContextWhenHidden: true,
    });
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
    assertStrictWebviewHtml(state.assignedHtml, {
      stylesheets: [githubCss, katexCss, `${outUri}/webview/bloch.css`],
      scriptSrc: `${outUri}/webview/bloch.js`,
    });
    panel.dispose();
  });
});
