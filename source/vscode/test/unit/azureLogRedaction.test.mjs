// Copyright (c) Microsoft Corporation.
// Licensed under the MIT License.

import assert from "node:assert/strict";
import { dirname, join } from "node:path";
import { describe, test, beforeEach, afterEach } from "node:test";
import { fileURLToPath } from "node:url";
import { build } from "esbuild";

const thisDir = dirname(fileURLToPath(import.meta.url));
const azureDir = join(thisDir, "..", "..", "src", "azure");

/**
 * Bundles a TypeScript source file in memory and imports it as an ESM module.
 * Optional plugins can replace VS Code host dependencies with test doubles.
 */
async function loadTsModule(entryPath, plugins = []) {
  const result = await build({
    entryPoints: [entryPath],
    bundle: true,
    write: false,
    format: "esm",
    platform: "neutral",
    target: ["es2022"],
    mainFields: ["module", "main"],
    plugins,
  });
  const code = result.outputFiles[0].text;
  const dataUrl = `data:text/javascript;base64,${Buffer.from(code, "utf8").toString("base64")}`;
  return import(dataUrl);
}

/**
 * Creates an esbuild plugin that stubs VS Code and non-Azure extension modules
 * so the real Azure source modules can execute in plain Node under node:test.
 */
function createAzureTestStubsPlugin(hookKey) {
  const stubModules = {
    vscode: `
      const h = () => globalThis[${JSON.stringify(hookKey)}];
      export class EventEmitter {
        constructor() { this.event = () => ({ dispose() {} }); }
        fire() {}
      }
      export class TreeItem {
        constructor(label, collapsibleState) {
          this.label = label;
          this.collapsibleState = collapsibleState;
        }
      }
      export const TreeItemCollapsibleState = { None: 0, Collapsed: 1, Expanded: 2 };
      export class ThemeIcon { constructor(id) { this.id = id; } }
      export class MarkdownString { constructor(value) { this.value = value; } }
      export const Uri = {
        parse(str) {
          const u = new URL(str);
          return {
            scheme: u.protocol.replace(/:$/, ""),
            authority: u.host,
            path: u.pathname,
            query: u.search.replace(/^\\?/, ""),
            toString: () => str,
          };
        },
      };
      export const authentication = {
        getSession: (...args) => h().getSession(...args),
      };
      export const window = {
        createTreeView: () => ({
          onDidChangeSelection: () => ({ dispose() {} }),
          reveal: () => {},
        }),
        showErrorMessage: (...args) => h().showErrorMessage(...args),
        showInformationMessage: (...args) => h().showInformationMessage(...args),
        showWarningMessage: (...args) => h().showWarningMessage(...args),
        showQuickPick: async () => undefined,
        showInputBox: async () => undefined,
        showTextDocument: async () => undefined,
      };
      export const workspace = {
        onDidChangeConfiguration: () => ({ dispose() {} }),
        getConfiguration: () => ({ get: (_k, def) => def }),
        openTextDocument: async () => ({}),
      };
      export const commands = {
        executeCommand: async () => undefined,
        registerCommand: (id, cb) => {
          h().commands.set(id, cb);
          return { dispose() {} };
        },
      };
      export const env = {
        clipboard: { writeText: async () => undefined },
        openExternal: async () => true,
      };
    `,
    "qsharp-lang": `
      const h = () => globalThis[${JSON.stringify(hookKey)}];
      export class QdkDiagnostics extends Error {}
      export const log = {
        getLogLevel: () => 5,
        error: (...args) => h().recordLog("error", args),
        warn: (...args) => h().recordLog("warn", args),
        info: (...args) => h().recordLog("info", args),
        debug: (...args) => h().recordLog("debug", args),
        trace: (...args) => h().recordLog("trace", args),
      };
    `,
    telemetry: `
      export const EventType = new Proxy({}, { get: (_t, prop) => String(prop) });
      export const UserFlowStatus = { Succeeded: "Succeeded", Failed: "Failed", Aborted: "Aborted" };
      export const UserTaskInvocationType = { Command: "Command" };
      export function sendTelemetryEvent() {}
      export function getUserAgent() { return "qdk-test-agent"; }
      export function getActiveDocumentType() { return "qsharp"; }
    `,
    utils: `
      export function getRandomGuid() { return "00000000-0000-0000-0000-000000000001"; }
    `,
    common: `
      export const qsharpExtensionId = "qsharp-vscode";
    `,
    noop: `
      export class QirGenerationError extends Error {}
      export async function getCircuitOrErrorWithTimeout() { return { result: "error", errors: [] }; }
      export function getConfig() { return {}; }
      export function getTargetJobParams() { return {}; }
      export function getUploadSupplementalData() { return false; }
      export async function getActiveProgram() { return { success: false, errorMsg: "stub" }; }
      export async function getQirForProgram() { return ""; }
      export function sendMessageToPanel() {}
    `,
  };

  return {
    name: "azure-test-stubs",
    setup(buildApi) {
      buildApi.onResolve({ filter: /^vscode$/ }, () => ({
        path: "vscode",
        namespace: "stub",
      }));
      buildApi.onResolve({ filter: /^qsharp-lang$/ }, () => ({
        path: "qsharp-lang",
        namespace: "stub",
      }));
      buildApi.onResolve({ filter: /^\.\.\/telemetry$/ }, () => ({
        path: "telemetry",
        namespace: "stub",
      }));
      buildApi.onResolve({ filter: /^\.\.\/utils$/ }, () => ({
        path: "utils",
        namespace: "stub",
      }));
      buildApi.onResolve({ filter: /^\.\.\/common$/ }, () => ({
        path: "common",
        namespace: "stub",
      }));
      buildApi.onResolve(
        {
          filter:
            /^\.\.\/(circuit|config|programConfig|qirGeneration|webviewPanel)$/,
        },
        () => ({
          path: "noop",
          namespace: "stub",
        }),
      );
      buildApi.onLoad({ filter: /.*/, namespace: "stub" }, (args) => ({
        contents: stubModules[args.path],
        loader: "js",
      }));
    },
  };
}

function serializeLogs(entries) {
  return entries
    .map((entry) =>
      entry.args
        .map((arg) => {
          if (typeof arg === "string") return arg;
          try {
            return JSON.stringify(arg);
          } catch {
            return String(arg);
          }
        })
        .join(" "),
    )
    .join("\n");
}

function createHooks() {
  const logs = [];
  const commands = new Map();
  return {
    logs,
    commands,
    recordLog(level, args) {
      logs.push({ level, args });
    },
    getSession: async () => undefined,
    showErrorMessage: async () => undefined,
    showInformationMessage: async () => undefined,
    showWarningMessage: async () => undefined,
  };
}

describe("logRedaction helpers", () => {
  let mod;

  beforeEach(async () => {
    mod = await loadTsModule(join(azureDir, "logRedaction.ts"));
  });

  test("redactAuthSession returns only allowlisted metadata and redacts accessToken without mutating input", () => {
    const session = {
      id: "session-123",
      accessToken: "eyJhbGciOiJSUzI1NiIsInR5cCI6IkpXVCJ9.super-secret-jwt",
      idToken: "secret-id-token",
      refreshToken: "secret-refresh-token",
      account: { id: "acct-1", label: "user@contoso.com" },
      scopes: ["https://quantum.microsoft.com/user_impersonation"],
    };

    const redacted = mod.redactAuthSession(session);
    assert.deepEqual(redacted, {
      id: "session-123",
      account: { id: "acct-1", label: "user@contoso.com" },
      scopes: ["https://quantum.microsoft.com/user_impersonation"],
      accessToken: "[REDACTED]",
    });
    assert.equal("idToken" in redacted, false);
    assert.equal("refreshToken" in redacted, false);
    assert.equal(
      session.accessToken,
      "eyJhbGciOiJSUzI1NiIsInR5cCI6IkpXVCJ9.super-secret-jwt",
    );
    assert.equal(mod.redactAuthSession(undefined), undefined);
    assert.equal(mod.redactAuthSession(null), null);
  });

  test("redactHeaders handles tuple arrays, objects, Headers, and case-insensitive header names", () => {
    const tuples = [
      ["Content-Type", "application/json"],
      ["x-ms-useragent", "qdk/1.0"],
      ["AUTHORIZATION", "Bearer super-secret-token"],
      ["X-MS-Quantum-Api-Key", "api-key-secret=="],
      ["Api-Key", "another-key"],
      ["Cookie", "session=secret"],
      [
        "X-Proxy-To",
        "https://acct.blob.core.windows.net/c/b?sv=2023-01-03&sig=SAS_SECRET%3D%3D",
      ],
    ];

    const redactedTuples = mod.redactHeaders(tuples);
    assert.deepEqual(redactedTuples, [
      ["Content-Type", "application/json"],
      ["x-ms-useragent", "qdk/1.0"],
      ["AUTHORIZATION", "[REDACTED]"],
      ["X-MS-Quantum-Api-Key", "[REDACTED]"],
      ["Api-Key", "[REDACTED]"],
      ["Cookie", "[REDACTED]"],
      ["X-Proxy-To", "https://acct.blob.core.windows.net/c/b?[REDACTED]"],
    ]);
    assert.equal(tuples[2][1], "Bearer super-secret-token");

    const record = {
      "Content-Type": "application/json",
      authorization: "Bearer abc",
      "x-ms-quantum-api-key": "xyz==",
    };
    const redactedRecord = mod.redactHeaders(record);
    assert.deepEqual(redactedRecord, {
      "Content-Type": "application/json",
      authorization: "[REDACTED]",
      "x-ms-quantum-api-key": "[REDACTED]",
    });
    assert.equal(record.authorization, "Bearer abc");

    const fetchHeaders = new Headers([
      ["Content-Type", "application/json"],
      ["Authorization", "Bearer fetch-header-secret"],
      ["X-MS-Quantum-Api-Key", "fetch-api-key=="],
    ]);
    const redactedFetchHeaders = mod.redactHeaders(fetchHeaders);
    assert.deepEqual(redactedFetchHeaders, [
      ["authorization", "[REDACTED]"],
      ["content-type", "application/json"],
      ["x-ms-quantum-api-key", "[REDACTED]"],
    ]);
  });

  test("redactUriQuery redacts query strings and credentials, including malformed URLs", () => {
    const sas =
      "https://acct.blob.core.windows.net/job-1/outputData?sv=2023-01-03&se=2026-01-01T00:00:00Z&sp=r&sig=AbCdEf%2F123%3D%3D";
    assert.equal(
      mod.redactUriQuery(sas),
      "https://acct.blob.core.windows.net/job-1/outputData?[REDACTED]",
    );

    const noQuery = "https://acct.blob.core.windows.net/job-1/outputData";
    assert.equal(mod.redactUriQuery(noQuery), noQuery);

    const withCreds =
      "https://user:secretpass@acct.blob.core.windows.net/c/b?sig=secret";
    const redactedCreds = mod.redactUriQuery(withCreds);
    assert.ok(!redactedCreds.includes("secretpass"));
    assert.ok(!redactedCreds.includes("secret"));
    assert.equal(
      redactedCreds,
      "https://[REDACTED]@acct.blob.core.windows.net/c/b?[REDACTED]",
    );

    const malformed = ":::not-a-valid-url/container/blob?sv=2023&sig=MY_SIG==";
    const redactedMalformed = mod.redactUriQuery(malformed);
    assert.ok(!redactedMalformed.includes("MY_SIG=="));
    assert.equal(
      redactedMalformed,
      ":::not-a-valid-url/container/blob?[REDACTED]",
    );

    assert.equal(mod.redactUriQuery(""), "");
    assert.equal(mod.redactUriQuery(undefined), "undefined");
  });

  test("formatSafeError returns only allowlisted error metadata and never echoes arbitrary message text", () => {
    const err = new Error(
      "Failed with x-ms-quantum-api-key: COLON_SECRET and https://acct.blob.core.windows.net/job-1/out?sv=2023&sig=ERR_SIG==",
    );
    err.status = 403;
    err.code = "InvalidSasUri";
    err.headers = { Authorization: "Bearer HIDDEN_PROP_SECRET" };

    const formatted = mod.formatSafeError(err);
    assert.equal(formatted, "Error status=403 code=InvalidSasUri");
    assert.ok(!formatted.includes("COLON_SECRET"));
    assert.ok(!formatted.includes("ERR_SIG=="));
    assert.ok(!formatted.includes("HIDDEN_PROP_SECRET"));

    const unsafeCodeErr = new TypeError("secret message");
    unsafeCodeErr.code = "bad code with secret=123";
    assert.equal(mod.formatSafeError(unsafeCodeErr), "TypeError");

    assert.equal(mod.formatSafeError("raw secret string"), "NonError(string)");
  });

  test("summarizeWorkspace, summarizeWorkspaces, summarizeResponseBody, and summarizeJobs return only allowlisted non-secret fields", () => {
    const wsWithKey = {
      id: "/subscriptions/sub-1/resourceGroups/rg-1/providers/Microsoft.Quantum/Workspaces/ws-1",
      name: "ws-1",
      endpointUri: "https://westus.quantum.azure.com",
      tenantId: "",
      apiKey: "secret-api-key==",
      providers: [],
      jobs: [],
    };
    const wsEntra = {
      id: "/subscriptions/sub-2/resourceGroups/rg-2/providers/Microsoft.Quantum/Workspaces/ws-2",
      name: "ws-2",
      endpointUri: "https://user:pass@eastus.quantum.azure.com?sig=tok",
      tenantId: "tenant-guid",
      providers: [],
      jobs: [],
    };

    const summaries = mod.summarizeWorkspaces([wsWithKey, wsEntra]);
    assert.deepEqual(summaries, [
      {
        id: wsWithKey.id,
        name: "ws-1",
        endpointUri: "https://westus.quantum.azure.com",
        tenantId: "",
        hasApiKey: true,
      },
      {
        id: wsEntra.id,
        name: "ws-2",
        endpointUri: "https://[REDACTED]@eastus.quantum.azure.com/?[REDACTED]",
        tenantId: "tenant-guid",
        hasApiKey: false,
      },
    ]);
    assert.equal("apiKey" in summaries[0], false);
    assert.equal(wsWithKey.apiKey, "secret-api-key==");
    assert.equal(mod.summarizeWorkspace(undefined), undefined);

    assert.deepEqual(
      mod.summarizeResponseBody({
        sasUri: "https://acct.blob.core.windows.net/c?sig=SECRET",
      }),
      { keys: ["sasUri"] },
    );
    assert.deepEqual(mod.summarizeResponseBody({ value: [{ id: "1" }] }), {
      keys: ["value"],
      itemCount: 1,
    });

    assert.deepEqual(
      mod.summarizeJobs([
        {
          id: "job-1",
          name: "Test Job",
          target: "ionq.simulator",
          status: "Failed",
          creationTime: "2026-01-01T00:00:00Z",
          containerUri: "https://acct.blob.core.windows.net/job-1?sig=SECRET",
          errorData: {
            code: "BlobError",
            message:
              "Failed at https://acct.blob.core.windows.net/job-1?sig=PROSE_SIG==",
          },
        },
      ]),
      {
        count: 1,
        jobs: [
          {
            id: "job-1",
            name: "Test Job",
            target: "ionq.simulator",
            status: "Failed",
            creationTime: "2026-01-01T00:00:00Z",
          },
        ],
      },
    );
  });
});

describe("Azure Output Channel log redaction regression tests", () => {
  const hookKey = "__azureLogRedactionTestHooks";
  let originalFetch;

  beforeEach(() => {
    originalFetch = globalThis.fetch;
    globalThis[hookKey] = createHooks();
  });

  afterEach(() => {
    globalThis.fetch = originalFetch;
    delete globalThis[hookKey];
  });

  test("auth.ts getAuthSession does not log accessToken", async () => {
    const secretToken = "eyJ.TEST_AAD_ACCESS_TOKEN_SECRET.sig";
    globalThis[hookKey].getSession = async () => ({
      id: "sess-42",
      accessToken: secretToken,
      account: { id: "acct-42", label: "dev@contoso.com" },
      scopes: ["https://management.azure.com/user_impersonation"],
    });

    const authMod = await loadTsModule(join(azureDir, "auth.ts"), [
      createAzureTestStubsPlugin(hookKey),
    ]);
    const session = await authMod.getAuthSession(
      ["https://management.azure.com/user_impersonation"],
      "assoc-1",
    );

    assert.equal(session.accessToken, secretToken);
    const output = serializeLogs(globalThis[hookKey].logs);
    assert.ok(
      !output.includes(secretToken),
      `Leaked token in logs:\n${output}`,
    );
    assert.ok(output.includes("sess-42"));
    assert.ok(output.includes("[REDACTED]"));
  });

  test("networkRequests.ts azureRequest redacts Authorization, API key, request body SAS URI, and response SAS URI", async () => {
    const bearerSecret = "BEARER_SECRET_TOKEN_VALUE";
    const apiKeySecret = "API_KEY_SECRET_BASE64==";
    const bodySasSig = "BODY_SAS_SIGNATURE_SECRET==";
    const bodyJsonSecret = "CUSTOM_JSON_BODY_SECRET==";
    const responseSasSig = "RESPONSE_SAS_SIGNATURE_SECRET==";

    globalThis.fetch = async () => ({
      ok: true,
      status: 200,
      statusText: "OK",
      url: "https://westus.quantum.azure.com/storage/sasUri?api-version=2026-01-15-preview",
      json: async () => ({
        sasUri: `https://acct.blob.core.windows.net/job-1?sv=2023&sig=${responseSasSig}`,
      }),
    });

    const netMod = await loadTsModule(join(azureDir, "networkRequests.ts"), [
      createAzureTestStubsPlugin(hookKey),
    ]);

    await netMod.azureRequest(
      "https://westus.quantum.azure.com/jobs/1?api-version=2026-01-15-preview",
      bearerSecret,
      "assoc-1",
      "PUT",
      JSON.stringify({
        id: "job-1",
        containerUri: `https://acct.blob.core.windows.net/job-1?sv=2023&sig=${bodySasSig}`,
        inputParams: { customCredential: bodyJsonSecret },
      }),
    );

    await netMod.azureRequest(
      "https://westus.quantum.azure.com/storage/sasUri?api-version=2026-01-15-preview",
      `apiKey=${apiKeySecret}`,
      "assoc-2",
      "POST",
      JSON.stringify({ containerName: "job-1" }),
    );

    const output = serializeLogs(globalThis[hookKey].logs);
    assert.ok(
      !output.includes(bearerSecret),
      `Leaked bearer token:\n${output}`,
    );
    assert.ok(!output.includes(apiKeySecret), `Leaked API key:\n${output}`);
    assert.ok(!output.includes(bodySasSig), `Leaked body SAS sig:\n${output}`);
    assert.ok(
      !output.includes(bodyJsonSecret),
      `Leaked body JSON secret:\n${output}`,
    );
    assert.ok(
      !output.includes(responseSasSig),
      `Leaked response SAS sig:\n${output}`,
    );
    assert.ok(output.includes("bodyLength"));
    assert.ok(output.includes("[REDACTED]"));
  });

  test("networkRequests.ts storageRequest redacts SAS URI with and without proxy, including failure logs", async () => {
    const sasSigProxy = "PROXY_SAS_SIG_SECRET==";
    const sasSigDirect = "DIRECT_SAS_SIG_SECRET==";
    const sasUriWithProxy = `https://acct.blob.core.windows.net/job-1/out?sv=2023&sig=${sasSigProxy}`;
    const sasUriDirect = `https://acct.blob.core.windows.net/job-1/out?sv=2023&sig=${sasSigDirect}`;

    const netMod = await loadTsModule(join(azureDir, "networkRequests.ts"), [
      createAzureTestStubsPlugin(hookKey),
    ]);

    globalThis.fetch = async () => ({
      ok: true,
      status: 200,
      statusText: "OK",
      url: "https://westus.quantum.azure.com/storage/proxy",
    });
    await netMod.storageRequest(
      sasUriWithProxy,
      "GET",
      "apiKey=STORAGE_API_KEY==",
      "https://westus.quantum.azure.com/storage/proxy?api-version=2026-01-15-preview",
    );

    globalThis.fetch = async () => ({
      ok: false,
      status: 403,
      statusText: "Forbidden",
      url: sasUriDirect,
    });
    await assert.rejects(() => netMod.storageRequest(sasUriDirect, "GET"));

    const output = serializeLogs(globalThis[hookKey].logs);
    assert.ok(
      !output.includes(sasSigProxy),
      `Leaked proxied SAS sig:\n${output}`,
    );
    assert.ok(
      !output.includes(sasSigDirect),
      `Leaked direct SAS sig:\n${output}`,
    );
    assert.ok(
      !output.includes("STORAGE_API_KEY=="),
      `Leaked storage API key:\n${output}`,
    );
    assert.ok(
      output.includes(
        "https://acct.blob.core.windows.net/job-1/out?[REDACTED]",
      ),
    );
  });

  test("networkRequests.ts error catch blocks redact SAS URIs quoted in rejected fetch errors and 403 error bodies", async () => {
    const fetchRejectSig = "FETCH_REJECT_SAS_SIG==";
    const errorBodySig = "ERROR_BODY_SAS_SIG==";
    const colonHeaderSecret = "COLON_DELIMITED_KEY_SECRET==";
    const statusTextSecret = "STATUS_TEXT_SECRET_TOKEN==";
    const storageRejectSig = "STORAGE_REJECT_SAS_SIG==";

    const netMod = await loadTsModule(join(azureDir, "networkRequests.ts"), [
      createAzureTestStubsPlugin(hookKey),
    ]);

    // 1. azureRequest: fetch throws an Error whose message quotes a SAS URI
    globalThis.fetch = async () => {
      throw new TypeError(
        `Network failure contacting https://acct.blob.core.windows.net/job-1/out?sv=2023&sig=${fetchRejectSig}`,
      );
    };
    await assert.rejects(() =>
      netMod.azureRequest(
        "https://westus.quantum.azure.com/jobs/1?api-version=2026-01-15-preview",
        "token-1",
      ),
    );

    // 2. azureRequest: 403 JSON error response quotes a rejected SAS URI, colon-delimited key, and sensitive statusText
    globalThis.fetch = async () => ({
      ok: false,
      status: 403,
      statusText: `Forbidden: ${statusTextSecret}`,
      url: "https://westus.quantum.azure.com/jobs/1?api-version=2026-01-15-preview",
      headers: new Headers({ "x-ms-request-id": "req-403" }),
      json: async () => ({
        error: {
          code: "InvalidSasUri",
          message: `Denied access for x-ms-quantum-api-key: ${colonHeaderSecret} at https://acct.blob.core.windows.net/job-1?sv=2023&sig=${errorBodySig}`,
        },
      }),
    });
    await assert.rejects(
      () =>
        netMod.azureRequest(
          "https://westus.quantum.azure.com/jobs/1?api-version=2026-01-15-preview",
          "token-2",
        ),
      (err) => err instanceof netMod.AzureError && err.status === 403,
    );

    // 3. storageRequest: fetch rejects with an Error quoting the direct SAS URI
    globalThis.fetch = async () => {
      throw new Error(
        `Fetch aborted for https://acct.blob.core.windows.net/job-1/out?sv=2023&sig=${storageRejectSig}`,
      );
    };
    await assert.rejects(() =>
      netMod.storageRequest(
        `https://acct.blob.core.windows.net/job-1/out?sv=2023&sig=${storageRejectSig}`,
        "GET",
      ),
    );

    const errorLogs = serializeLogs(
      globalThis[hookKey].logs.filter((entry) => entry.level === "error"),
    );
    assert.ok(
      !errorLogs.includes(fetchRejectSig),
      `Leaked fetch-reject SAS sig at error level:\n${errorLogs}`,
    );
    assert.ok(
      !errorLogs.includes(errorBodySig),
      `Leaked 403 body SAS sig at error level:\n${errorLogs}`,
    );
    assert.ok(
      !errorLogs.includes(colonHeaderSecret),
      `Leaked colon-delimited secret at error level:\n${errorLogs}`,
    );
    assert.ok(
      !errorLogs.includes(statusTextSecret),
      `Leaked statusText secret at error level:\n${errorLogs}`,
    );
    assert.ok(
      !errorLogs.includes(storageRejectSig),
      `Leaked storage-reject SAS sig at error level:\n${errorLogs}`,
    );
    assert.ok(errorLogs.includes("status=403"));
    assert.ok(errorLogs.includes("code=InvalidSasUri"));
  });

  test("workspaceActions.ts getJobFiles and queryWorkspace redact SAS URIs in trace logs", async () => {
    const fileSasSig = "GET_JOB_FILES_SAS_SIG==";
    const jobOutputSasSig = "JOB_OUTPUT_SAS_SIG==";
    const wsApiKey = "WORKSPACE_QUERY_API_KEY==";

    const actionsMod = await loadTsModule(
      join(azureDir, "workspaceActions.ts"),
      [createAzureTestStubsPlugin(hookKey)],
    );
    const netMod = await loadTsModule(join(azureDir, "networkRequests.ts"), [
      createAzureTestStubsPlugin(hookKey),
    ]);

    globalThis.fetch = async (url) => {
      if (String(url).includes("/storage/sasUri")) {
        return {
          ok: true,
          status: 200,
          statusText: "OK",
          url,
          json: async () => ({
            sasUri: `https://acct.blob.core.windows.net/job-1/outputData?sv=2023&sig=${fileSasSig}`,
          }),
        };
      }
      if (String(url).includes("/storage/proxy")) {
        return {
          ok: true,
          status: 200,
          statusText: "OK",
          url,
          text: async () => '{"Histogram":[]}',
        };
      }
      if (String(url).includes("/providerStatus")) {
        return {
          ok: true,
          status: 200,
          statusText: "OK",
          url,
          json: async () => ({ value: [] }),
        };
      }
      if (String(url).includes("/jobs")) {
        return {
          ok: true,
          status: 200,
          statusText: "OK",
          url,
          json: async () => ({
            nextLink: null,
            value: [
              {
                id: "job-1",
                name: "Test Job",
                target: "ionq.simulator",
                containerUri: `https://acct.blob.core.windows.net/job-1?sv=2023&sig=${jobOutputSasSig}`,
                inputDataUri:
                  "https://acct.blob.core.windows.net/job-1/inputData",
                outputDataUri: `https://acct.blob.core.windows.net/job-1/outputData?sv=2023&sig=${jobOutputSasSig}`,
                inputDataFormat: "qir.v1",
                outputDataFormat: "microsoft.quantum-results.v2",
                inputParams: { shots: 100 },
                status: "Succeeded",
                creationTime: "2026-01-01T00:00:00Z",
                beginExecutionTime: "2026-01-01T00:00:01Z",
                endExecutionTime: "2026-01-01T00:00:02Z",
                errorData: {
                  code: "StorageError",
                  message: `Could not read https://acct.blob.core.windows.net/job-1/err?sv=2023&sig=${jobOutputSasSig}`,
                },
              },
            ],
          }),
        };
      }
      throw new Error(`Unexpected fetch URL: ${url}`);
    };

    const quantumUris = new netMod.QuantumUris(
      "https://westus.quantum.azure.com",
      "/subscriptions/sub-1/resourceGroups/rg-1/providers/Microsoft.Quantum/Workspaces/ws-1",
    );
    await actionsMod.getJobFiles(
      "job-1",
      "outputData",
      `apiKey=${wsApiKey}`,
      quantumUris,
    );

    await actionsMod.queryWorkspace({
      id: "/subscriptions/sub-1/resourceGroups/rg-1/providers/Microsoft.Quantum/Workspaces/ws-1",
      name: "ws-1",
      endpointUri: "https://westus.quantum.azure.com",
      tenantId: "",
      apiKey: wsApiKey,
      providers: [],
      jobs: [],
    });

    const output = serializeLogs(globalThis[hookKey].logs);
    assert.ok(!output.includes(fileSasSig), `Leaked file SAS sig:\n${output}`);
    assert.ok(
      !output.includes(jobOutputSasSig),
      `Leaked job output SAS sig:\n${output}`,
    );
    assert.ok(
      !output.includes(wsApiKey),
      `Leaked workspace API key:\n${output}`,
    );
  });

  test("commands.ts logs only allowlisted workspace summaries and never echoes raw/malformed deep links", async () => {
    const savedKey = "SAVED_WORKSPACE_API_KEY==";
    const validDeepLinkKey = "VALID_DEEPLINK_API_KEY+123/45==";
    const missingParamKey = "WRONG_CASE_PARAM_API_KEY==";
    const unlabeledParamSecret = "UNLABELED_SECRET_AS_PARAM_NAME==";
    const missingSemicolonSecret = "MISSING_SEMICOLON_API_KEY==";
    const embeddedInWorkspaceNameSecret = "EMBEDDED_IN_WORKSPACE_NAME_SECRET==";
    const invalidConnStrKey = "INVALID_CONNSTR_API_KEY==";
    const badEndpointKey = "BAD_ENDPOINT_API_KEY==";

    const secretStore = new Map();
    secretStore.set(
      "qsharp-vscode.workspaces",
      JSON.stringify([
        {
          id: "/subscriptions/sub-saved/resourceGroups/rg/providers/Microsoft.Quantum/Workspaces/ws-saved",
          name: "ws-saved",
          endpointUri: "https://westus.quantum.azure.com",
          tenantId: "",
          apiKey: savedKey,
          providers: [],
          jobs: [],
        },
      ]),
    );

    globalThis.fetch = async (url) => {
      if (String(url).includes("/providerStatus")) {
        return {
          ok: true,
          status: 200,
          statusText: "OK",
          url,
          json: async () => ({ value: [] }),
        };
      }
      if (String(url).includes("/jobs")) {
        return {
          ok: true,
          status: 200,
          statusText: "OK",
          url,
          json: async () => ({ nextLink: null, value: [] }),
        };
      }
      throw new Error(`Unexpected fetch URL: ${url}`);
    };

    globalThis[hookKey].showInformationMessage = async () => "Add Workspace";

    const commandsMod = await loadTsModule(join(azureDir, "commands.ts"), [
      createAzureTestStubsPlugin(hookKey),
    ]);

    const context = {
      extensionUri: { toString: () => "file:///ext" },
      subscriptions: [],
      secrets: {
        get: async (k) => secretStore.get(k),
        store: async (k, v) => {
          secretStore.set(k, v);
        },
      },
    };

    const { connectWorkspaceUriHandler } =
      await commandsMod.initAzureWorkspaces(context);

    // 1. Missing/empty connectionString param (with secret in wrong-cased param or unlabeled query param name)
    await connectWorkspaceUriHandler(
      new URLSearchParams(
        `ConnectionString=SubscriptionId=sub;ApiKey=${missingParamKey}`,
      ),
    );
    await connectWorkspaceUriHandler(new URLSearchParams(unlabeledParamSecret));

    // 2. Invalid connection string (missing QuantumEndpoint, or missing semicolon before ApiKey)
    await connectWorkspaceUriHandler(
      new URLSearchParams({
        connectionString: `SubscriptionId=sub;ResourceGroupName=rg;WorkspaceName=ws;ApiKey=${invalidConnStrKey}`,
      }),
    );
    await connectWorkspaceUriHandler(
      new URLSearchParams({
        connectionString: `SubscriptionId=sub;WorkspaceName=fooApiKey=${missingSemicolonSecret}`,
      }),
    );

    // 3. Invalid endpoint URI (contains ApiKey)
    await connectWorkspaceUriHandler(
      new URLSearchParams({
        connectionString: `SubscriptionId=sub;ResourceGroupName=rg;WorkspaceName=ws;ApiKey=${badEndpointKey};QuantumEndpoint=https://evil.example.com`,
      }),
    );

    // 3b. Unconfirmed deep link missing ";" before ApiKey= while TenantId is present
    // (parseConnectionString succeeds with the secret embedded inside workspace.name)
    globalThis[hookKey].showInformationMessage = async () => undefined;
    await connectWorkspaceUriHandler(
      new URLSearchParams({
        connectionString: `SubscriptionId=sub;ResourceGroupName=rg;WorkspaceName=fooApiKey=${embeddedInWorkspaceNameSecret};TenantId=tenant-1;QuantumEndpoint=https://westus.quantum.azure.com`,
      }),
    );

    // 4. Valid connection string -> saves workspace to secret storage
    globalThis[hookKey].showInformationMessage = async () => "Add Workspace";
    await connectWorkspaceUriHandler(
      new URLSearchParams({
        connectionString: `SubscriptionId=sub-new;ResourceGroupName=rg-new;WorkspaceName=ws-new;ApiKey=${validDeepLinkKey};QuantumEndpoint=https://westus.quantum.azure.com`,
      }),
    );

    // Allow the fire-and-forget startRefreshCycle query to finish before teardown
    await new Promise((resolve) => setTimeout(resolve, 10));

    // Verify real API key was still persisted intact in secret storage
    const persisted = JSON.parse(secretStore.get("qsharp-vscode.workspaces"));
    const added = persisted.find((w) => w.name === "ws-new");
    assert.ok(added, "Expected ws-new to be persisted");
    assert.equal(added.apiKey, validDeepLinkKey);

    const output = serializeLogs(globalThis[hookKey].logs);
    for (const secret of [
      savedKey,
      validDeepLinkKey,
      missingParamKey,
      unlabeledParamSecret,
      missingSemicolonSecret,
      embeddedInWorkspaceNameSecret,
      invalidConnStrKey,
      badEndpointKey,
    ]) {
      assert.ok(
        !output.includes(secret),
        `Leaked secret "${secret}" in logs:\n${output}`,
      );
    }
    assert.ok(output.includes("ws-saved"));
    assert.ok(output.includes("ws-new"));
    assert.ok(output.includes('"hasApiKey":true'));
    assert.ok(!output.includes('"apiKey"'));
  });
});
