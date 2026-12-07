// Copyright (c) Microsoft Corporation.
// Licensed under the MIT License.

import assert from "node:assert/strict";
import { dirname, join } from "node:path";
import { describe, test, beforeEach, afterEach } from "node:test";
import { fileURLToPath } from "node:url";
import { build } from "esbuild";

const azureDir = join(
  dirname(fileURLToPath(import.meta.url)),
  "..",
  "..",
  "src",
  "azure",
);
const HOOK = "__azureLogRedactionTestHooks";
const Q = "https://westus.quantum.azure.com";
const B = "https://acct.blob.core.windows.net/c";

async function loadTs(file, stubHost = false) {
  const { outputFiles } = await build({
    entryPoints: [join(azureDir, file)],
    bundle: true,
    write: false,
    format: "esm",
    platform: "neutral",
    target: ["es2022"],
    mainFields: ["module", "main"],
    plugins: stubHost ? [stubsPlugin()] : [],
  });
  const b64 = Buffer.from(outputFiles[0].text, "utf8").toString("base64");
  return import(`data:text/javascript;base64,${b64}`);
}

function stubsPlugin() {
  const h = `globalThis[${JSON.stringify(HOOK)}]`;
  const stubs = {
    vscode: `
      const d = () => ({ dispose() {} }), ok = async () => {};
      export class EventEmitter { event = d; fire() {} }
      export class TreeItem { constructor(l, c) { this.label = l; this.collapsibleState = c; } }
      export const TreeItemCollapsibleState = { None: 0, Collapsed: 1, Expanded: 2 };
      export class ThemeIcon {}
      export class MarkdownString {}
      export const Uri = { parse(s) { const u = new URL(s); return { scheme: u.protocol.slice(0, -1), authority: u.host, path: u.pathname, query: u.search.slice(1) }; } };
      export const authentication = { getSession: (...a) => ${h}.getSession(...a) };
      export const window = { createTreeView: () => ({ onDidChangeSelection: d, reveal() {} }), showErrorMessage: ok, showInformationMessage: (...a) => ${h}.showInfo(...a), showWarningMessage: ok, showQuickPick: ok, showInputBox: ok, showTextDocument: ok };
      export const workspace = { onDidChangeConfiguration: d, getConfiguration: () => ({ get: (_k, v) => v }), openTextDocument: async () => ({}) };
      export const commands = { executeCommand: ok, registerCommand: d };
      export const env = { clipboard: { writeText: ok }, openExternal: async () => true };
    `,
    "qsharp-lang": `
      export class QdkDiagnostics extends Error {}
      export const log = { getLogLevel: () => 5, error: (...a) => ${h}.log(a), warn: (...a) => ${h}.log(a), info: (...a) => ${h}.log(a), debug: (...a) => ${h}.log(a), trace: (...a) => ${h}.log(a) };
    `,
    telemetry: `
      export const EventType = new Proxy({}, { get: (_t, p) => String(p) });
      export const UserFlowStatus = { Succeeded: "Succeeded", Failed: "Failed", Aborted: "Aborted" };
      export const UserTaskInvocationType = { Command: "Command" };
      export const sendTelemetryEvent = () => {}, getUserAgent = () => "qdk-test", getActiveDocumentType = () => "qsharp";
    `,
    noop: `
      export const qsharpExtensionId = "qsharp-vscode", getRandomGuid = () => "00000000-0000-0000-0000-000000000001";
      export class QirGenerationError extends Error {}
      export const getCircuitOrErrorWithTimeout = async () => ({ result: "error", errors: [] });
      export const getConfig = () => ({}), getTargetJobParams = () => ({}), getUploadSupplementalData = () => false;
      export const getActiveProgram = async () => ({ success: false, errorMsg: "stub" }), getQirForProgram = async () => "", sendMessageToPanel = () => {};
    `,
  };
  return {
    name: "azure-stubs",
    setup(api) {
      api.onResolve({ filter: /^(vscode|qsharp-lang)$/ }, (a) => ({
        path: a.path,
        namespace: "s",
      }));
      api.onResolve({ filter: /^\.\.\/telemetry$/ }, () => ({
        path: "telemetry",
        namespace: "s",
      }));
      api.onResolve(
        {
          filter:
            /^\.\.\/(common|utils|circuit|config|programConfig|qirGeneration|webviewPanel)$/,
        },
        () => ({ path: "noop", namespace: "s" }),
      );
      api.onLoad({ filter: /.*/, namespace: "s" }, (a) => ({
        contents: stubs[a.path],
        loader: "js",
      }));
    },
  };
}

const mkRes = (body, extra = {}) => ({
  ok: true,
  status: 200,
  url: Q,
  json: async () => body,
  text: async () => "{}",
  ...extra,
});
const mkWs = (name, apiKey, endpointUri = Q) => ({
  id: `/subscriptions/s/resourceGroups/r/providers/Microsoft.Quantum/Workspaces/${name}`,
  name,
  endpointUri,
  tenantId: "",
  apiKey,
  providers: [],
  jobs: [],
});
const logText = () =>
  globalThis[HOOK].logs
    .map((a) =>
      a.map((x) => (typeof x === "string" ? x : JSON.stringify(x))).join(" "),
    )
    .join("\n");
const assertNoSecrets = (secrets) => {
  const out = logText();
  for (const s of secrets) assert.ok(!out.includes(s), `Leaked ${s}:\n${out}`);
  return out;
};

describe("logRedaction helpers", () => {
  let mod;
  beforeEach(async () => {
    mod = await loadTs("logRedaction.ts");
  });

  test("redactAuthSession returns allowlisted fields without mutating input", () => {
    const s = {
      id: "s1",
      accessToken: "jwt",
      idToken: "id",
      account: { id: "a" },
      scopes: ["sc"],
    };
    assert.deepEqual(mod.redactAuthSession(s), {
      id: "s1",
      account: { id: "a" },
      scopes: ["sc"],
      accessToken: "[REDACTED]",
    });
    assert.equal(s.accessToken, "jwt");
    assert.equal(mod.redactAuthSession(undefined), undefined);
  });

  test("redactHeaders redacts sensitive headers and strips x-proxy-to query", () => {
    const h = [
      ["Content-Type", "application/json"],
      ["AUTHORIZATION", "Bearer tok"],
      ["X-MS-Quantum-Api-Key", "k=="],
      ["X-Proxy-To", `${B}/b?sig=SAS==`],
    ];
    assert.deepEqual(mod.redactHeaders(h), [
      ["Content-Type", "application/json"],
      ["AUTHORIZATION", "[REDACTED]"],
      ["X-MS-Quantum-Api-Key", "[REDACTED]"],
      ["X-Proxy-To", `${B}/b?[REDACTED]`],
    ]);
    assert.equal(h[1][1], "Bearer tok");
  });

  test("redactUriQuery strips credentials, query, sensitive hash, and malformed URLs", () => {
    assert.equal(
      mod.redactUriQuery(
        "https://u:p@acct.blob.core.windows.net/c?sig=S#token=t",
      ),
      "https://[REDACTED]@acct.blob.core.windows.net/c?[REDACTED]#[REDACTED]",
    );
    assert.equal(mod.redactUriQuery(Q), Q);
    assert.equal(mod.redactUriQuery(":::bad?sig=S"), "[REDACTED]");
    assert.equal(mod.redactUriQuery(""), "");
  });

  test("formatSafeError returns only allowlisted name, status, and safe code", () => {
    const e = Object.assign(new Error("x-ms-quantum-api-key: SECRET"), {
      status: 403,
      code: "InvalidSasUri",
    });
    assert.equal(mod.formatSafeError(e), "Error status=403 code=InvalidSasUri");
    const bad = Object.assign(new TypeError("secret"), {
      code: "bad secret=1",
    });
    assert.equal(mod.formatSafeError(bad), "TypeError");
    assert.equal(mod.formatSafeError("secret"), "NonError(string)");
  });

  test("summarizeWorkspace returns allowlisted fields with redacted endpointUri", () => {
    const w = mkWs("w", "key==", "https://u:p@westus.quantum.azure.com?sig=t");
    assert.deepEqual(mod.summarizeWorkspace(w), {
      id: w.id,
      name: "w",
      endpointUri: "https://[REDACTED]@westus.quantum.azure.com/?[REDACTED]",
      tenantId: "",
      hasApiKey: true,
    });
    assert.equal(w.apiKey, "key==");
  });
});

describe("Azure Output Channel log redaction regressions", () => {
  let origFetch;
  beforeEach(() => {
    origFetch = globalThis.fetch;
    globalThis[HOOK] = {
      logs: [],
      log(a) {
        this.logs.push(a);
      },
      getSession: async () => undefined,
      showInfo: async () => undefined,
    };
  });
  afterEach(() => {
    globalThis.fetch = origFetch;
    delete globalThis[HOOK];
  });

  test("auth.ts redacts accessToken", async () => {
    globalThis[HOOK].getSession = async () => ({
      id: "s1",
      accessToken: "AAD_SECRET",
      account: { id: "a1", label: "u@contoso.com" },
      scopes: ["s"],
    });
    const auth = await loadTs("auth.ts", true);
    assert.equal(
      (await auth.getAuthSession(["s"], "a")).accessToken,
      "AAD_SECRET",
    );
    assert.ok(assertNoSecrets(["AAD_SECRET"]).includes("[REDACTED]"));
  });

  test("networkRequests.ts redacts headers, body, SAS URIs, statusText, and error bodies", async () => {
    const net = await loadTs("networkRequests.ts", true);
    globalThis.fetch = async () => mkRes({ sasUri: `${B}?sig=RESP_SIG==` });
    await net.azureRequest(
      `${Q}/jobs?api-version=1`,
      "BEARER_TOK",
      "a",
      "PUT",
      JSON.stringify({ k: "BODY_SEC" }),
    );
    await net.azureRequest(`${Q}/sas`, "apiKey=API_KEY==");
    await net.storageRequest(
      `${B}/b?sig=PROXY_SIG==`,
      "GET",
      "apiKey=API_KEY==",
      `${Q}/proxy`,
    );

    globalThis.fetch = async () =>
      mkRes(
        {
          error: {
            code: "InvalidSasUri",
            message: `x-ms-quantum-api-key: COLON_SEC ${B}?sig=ERR_SIG==`,
          },
        },
        {
          ok: false,
          status: 403,
          statusText: "Forbidden STATUS_SEC",
          url: `${B}/b?sig=DIRECT_SIG==`,
          headers: new Headers(),
        },
      );
    await assert.rejects(
      () => net.azureRequest(`${Q}/jobs`, "BEARER_TOK"),
      (e) => e instanceof net.AzureError && e.status === 403,
    );
    await assert.rejects(() =>
      net.storageRequest(`${B}/b?sig=DIRECT_SIG==`, "GET"),
    );

    globalThis.fetch = async () => {
      throw new TypeError(`Failed ${B}/b?sig=THROW_SIG==`);
    };
    await assert.rejects(() =>
      net.storageRequest(`${B}/b?sig=THROW_SIG==`, "GET"),
    );

    const out = assertNoSecrets([
      "BEARER_TOK",
      "API_KEY==",
      "BODY_SEC",
      "RESP_SIG==",
      "PROXY_SIG==",
      "DIRECT_SIG==",
      "ERR_SIG==",
      "COLON_SEC",
      "STATUS_SEC",
      "THROW_SIG==",
    ]);
    assert.ok(
      out.includes("status=403 code=InvalidSasUri") &&
        out.includes("bodyLength"),
    );
  });

  test("workspaceActions.ts redacts SAS URIs in getJobFiles and queryWorkspace", async () => {
    const actions = await loadTs("workspaceActions.ts", true);
    const net = await loadTs("networkRequests.ts", true);
    globalThis.fetch = async (url) => {
      const u = String(url);
      if (u.includes("/storage/sasUri"))
        return mkRes({ sasUri: `${B}/out?sig=FILE_SIG==` });
      if (u.includes("/jobs")) {
        return mkRes({
          nextLink: null,
          value: [
            {
              id: "j1",
              name: "J",
              target: "t",
              containerUri: `${B}?sig=JOB_SIG==`,
              inputDataUri: B,
              outputDataUri: `${B}/out?sig=JOB_SIG==`,
              inputParams: {},
              status: "Failed",
              creationTime: "2026-01-01T00:00:00Z",
              errorData: { code: "E", message: `${B}?sig=PROSE_SIG==` },
            },
          ],
        });
      }
      return mkRes({ value: [] });
    };
    const w = mkWs("w", "WS_KEY==");
    await actions.getJobFiles(
      "j",
      "out",
      "apiKey=WS_KEY==",
      new net.QuantumUris(Q, w.id),
    );
    await actions.queryWorkspace(w);
    assertNoSecrets(["FILE_SIG==", "JOB_SIG==", "PROSE_SIG==", "WS_KEY=="]);
  });

  test("commands.ts logs allowlisted workspace summaries and never echoes malformed deep links", async () => {
    const store = new Map([
      ["qsharp-vscode.workspaces", JSON.stringify([mkWs("w1", "SAVED_KEY==")])],
    ]);
    globalThis.fetch = async () => mkRes({ nextLink: null, value: [] });
    const commands = await loadTs("commands.ts", true);
    const { connectWorkspaceUriHandler: handle } =
      await commands.initAzureWorkspaces({
        extensionUri: {},
        subscriptions: [],
        secrets: {
          get: async (k) => store.get(k),
          store: async (k, v) => store.set(k, v),
        },
      });

    await handle(new URLSearchParams("UNLABELED_SEC=="));
    await handle(
      new URLSearchParams({
        connectionString: `SubscriptionId=s;ResourceGroupName=r;WorkspaceName=fooApiKey=EMBED_SEC==;TenantId=t;QuantumEndpoint=${Q}`,
      }),
    );
    await handle(
      new URLSearchParams({
        connectionString:
          "SubscriptionId=s;ResourceGroupName=r;WorkspaceName=w;ApiKey=BAD_EP==;QuantumEndpoint=https://evil.example",
      }),
    );

    globalThis[HOOK].showInfo = async () => "Add Workspace";
    await handle(
      new URLSearchParams({
        connectionString: `SubscriptionId=s2;ResourceGroupName=r2;WorkspaceName=w2;ApiKey=VALID_KEY==;QuantumEndpoint=${Q}`,
      }),
    );
    await new Promise((r) => setTimeout(r, 10));

    assert.equal(
      JSON.parse(store.get("qsharp-vscode.workspaces")).find(
        (w) => w.name === "w2",
      )?.apiKey,
      "VALID_KEY==",
    );
    const out = assertNoSecrets([
      "SAVED_KEY==",
      "UNLABELED_SEC==",
      "EMBED_SEC==",
      "BAD_EP==",
      "VALID_KEY==",
    ]);
    assert.ok(out.includes('"hasApiKey":true') && !out.includes('"apiKey"'));
  });
});
