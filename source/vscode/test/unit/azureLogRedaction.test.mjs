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

  test("redactAuthSession preserves metadata and redacts tokens without mutating input", () => {
    const session = {
      id: "session-123",
      accessToken: "eyJhbGciOiJSUzI1NiIsInR5cCI6IkpXVCJ9.super-secret-jwt",
      idToken: "secret-id-token",
      refreshToken: "secret-refresh-token",
      account: { id: "acct-1", label: "user@contoso.com" },
      scopes: ["https://quantum.microsoft.com/user_impersonation"],
    };

    const redacted = mod.redactAuthSession(session);
    assert.equal(redacted.id, "session-123");
    assert.deepEqual(redacted.account, {
      id: "acct-1",
      label: "user@contoso.com",
    });
    assert.deepEqual(redacted.scopes, [
      "https://quantum.microsoft.com/user_impersonation",
    ]);
    assert.equal(redacted.accessToken, "[REDACTED]");
    assert.equal(redacted.idToken, "[REDACTED]");
    assert.equal(redacted.refreshToken, "[REDACTED]");
    // Original object must not be mutated
    assert.equal(
      session.accessToken,
      "eyJhbGciOiJSUzI1NiIsInR5cCI6IkpXVCJ9.super-secret-jwt",
    );
    assert.equal(mod.redactAuthSession(undefined), undefined);
    assert.equal(mod.redactAuthSession(null), null);
  });

  test("redactHeaders handles tuple arrays, objects, and case-insensitive header names", () => {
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
    // Original array must not be mutated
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

  test("redactWorkspace, redactWorkspaces, and redactWorkspacesJson redact apiKey and handle malformed JSON", () => {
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
      endpointUri: "https://eastus.quantum.azure.com",
      tenantId: "tenant-guid",
      providers: [],
      jobs: [],
    };

    const redacted = mod.redactWorkspaces([wsWithKey, wsEntra]);
    assert.equal(redacted[0].name, "ws-1");
    assert.equal(redacted[0].apiKey, "[REDACTED]");
    assert.equal("apiKey" in redacted[1], false);
    assert.equal(redacted[1].tenantId, "tenant-guid");
    assert.equal(wsWithKey.apiKey, "secret-api-key==");

    const jsonRedacted = mod.redactWorkspacesJson(
      JSON.stringify([wsWithKey, wsEntra]),
    );
    assert.ok(!jsonRedacted.includes("secret-api-key=="));
    assert.ok(jsonRedacted.includes("[REDACTED]"));
    assert.ok(jsonRedacted.includes("ws-1"));

    const malformed = '[{"name":"ws-1","apiKey":"leaked-raw-secret==';
    const malformedRedacted = mod.redactWorkspacesJson(malformed);
    assert.ok(!malformedRedacted.includes("leaked-raw-secret=="));
    assert.ok(malformedRedacted.includes("[REDACTED"));

    assert.equal(mod.redactWorkspace(undefined), undefined);
  });

  test("redactConnectionString preserves safe fields and redacts ApiKey with base64 padding, case variations, and malformed inputs", () => {
    const valid =
      "SubscriptionId=sub-1;ResourceGroupName=rg-1;WorkspaceName=ws-1;ApiKey=AbCdEf123456+789/0==;QuantumEndpoint=https://westus.quantum.azure.com";
    assert.equal(
      mod.redactConnectionString(valid),
      "SubscriptionId=sub-1;ResourceGroupName=rg-1;WorkspaceName=ws-1;ApiKey=[REDACTED];QuantumEndpoint=https://westus.quantum.azure.com",
    );

    const lowerCaseEmbeddedEq =
      "subscriptionid=sub-1;apikey=part1=part2==;workspacename=ws-1";
    assert.equal(
      mod.redactConnectionString(lowerCaseEmbeddedEq),
      "subscriptionid=sub-1;apikey=[REDACTED];workspacename=ws-1",
    );

    const emptyApiKey = "SubscriptionId=sub-1;ApiKey=;WorkspaceName=ws-1";
    assert.equal(
      mod.redactConnectionString(emptyApiKey),
      "SubscriptionId=sub-1;ApiKey=;WorkspaceName=ws-1",
    );

    const badEndpoint =
      "SubscriptionId=sub-1;ApiKey=secret==;QuantumEndpoint=https://user:pass@evil.example/p?sig=tok";
    const redactedBadEndpoint = mod.redactConnectionString(badEndpoint);
    assert.ok(!redactedBadEndpoint.includes("secret=="));
    assert.ok(!redactedBadEndpoint.includes("pass"));
    assert.ok(!redactedBadEndpoint.includes("tok"));
    assert.ok(redactedBadEndpoint.includes("SubscriptionId=sub-1"));

    const bareSecret = "RawSecretKeyWithNoKeyValueStructure==";
    assert.equal(mod.redactConnectionString(bareSecret), "[REDACTED]");

    const unknownKey = "SubscriptionId=sub-1;CustomKey=top-secret-val";
    assert.equal(
      mod.redactConnectionString(unknownKey),
      "SubscriptionId=sub-1;CustomKey=[REDACTED]",
    );

    assert.equal(mod.redactConnectionString(null), "null");
    assert.equal(mod.redactConnectionString(undefined), "undefined");
    assert.equal(mod.redactConnectionString(""), "");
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

  test("redactSearchParams preserves parameter names and empty values while redacting non-empty values", () => {
    const params = new URLSearchParams(
      "connectionString=&ConnectionString=SubscriptionId%3Dsub%3BApiKey%3Dsecret%3D%3D&apiKey=rawkey",
    );
    const redacted = mod.redactSearchParams(params);
    assert.equal(
      redacted,
      "connectionString=&ConnectionString=[REDACTED]&apiKey=[REDACTED]",
    );
    assert.ok(!redacted.includes("secret"));
    assert.ok(!redacted.includes("rawkey"));
  });

  test("redactRequestBody and redactSensitiveData redact nested SAS URIs and keys", () => {
    const payload = JSON.stringify({
      id: "job-1",
      containerUri:
        "https://acct.blob.core.windows.net/job-1?sv=2023&sig=CONTAINER_SIG==",
      inputDataUri: "https://acct.blob.core.windows.net/job-1/inputData",
    });
    const redactedBody = mod.redactRequestBody(payload);
    assert.ok(!redactedBody.includes("CONTAINER_SIG=="));
    assert.ok(
      redactedBody.includes(
        "https://acct.blob.core.windows.net/job-1?[REDACTED]",
      ),
    );
    assert.ok(redactedBody.includes("job-1"));

    const sasResp = mod.redactSensitiveData({
      sasUri:
        "https://acct.blob.core.windows.net/job-1/outputData?sv=2023&sig=RESP_SIG==",
    });
    assert.deepEqual(sasResp, {
      sasUri: "https://acct.blob.core.windows.net/job-1/outputData?[REDACTED]",
    });

    const keysResp = mod.redactSensitiveData({
      primaryKey: "pk-secret==",
      secondaryConnectionString: "SubscriptionId=s;ApiKey=sk-secret==",
    });
    assert.equal(keysResp.primaryKey, "[REDACTED]");
    assert.equal(
      keysResp.secondaryConnectionString,
      "SubscriptionId=s;ApiKey=[REDACTED]",
    );

    const circular = { name: "node", apiKey: "circ-secret" };
    circular.self = circular;
    const redactedCircular = mod.redactSensitiveData(circular);
    assert.equal(redactedCircular.apiKey, "[REDACTED]");
    assert.equal(redactedCircular.self, "[Circular]");

    const plainBody =
      "uploading to https://acct.blob.core.windows.net/c/b?sv=2023&sig=PLAIN_SIG==";
    const redactedPlainBody = mod.redactRequestBody(plainBody);
    assert.ok(!redactedPlainBody.includes("PLAIN_SIG=="));
    assert.ok(
      redactedPlainBody.includes(
        "https://acct.blob.core.windows.net/c/b?[REDACTED]",
      ),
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
      !output.includes(responseSasSig),
      `Leaked response SAS sig:\n${output}`,
    );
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

  test("commands.ts redacts savedWorkspaces and connectWorkspace connection strings across debug and error logs", async () => {
    const savedKey = "SAVED_WORKSPACE_API_KEY==";
    const validDeepLinkKey = "VALID_DEEPLINK_API_KEY+123/45==";
    const missingParamKey = "WRONG_CASE_PARAM_API_KEY==";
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

    // 1. Missing/empty connectionString param (with secret in wrong-cased param)
    await connectWorkspaceUriHandler(
      new URLSearchParams(
        `ConnectionString=SubscriptionId=sub;ApiKey=${missingParamKey}`,
      ),
    );

    // 2. Invalid connection string (missing QuantumEndpoint, still contains ApiKey)
    await connectWorkspaceUriHandler(
      new URLSearchParams({
        connectionString: `SubscriptionId=sub;ResourceGroupName=rg;WorkspaceName=ws;ApiKey=${invalidConnStrKey}`,
      }),
    );

    // 3. Invalid endpoint URI (contains ApiKey)
    await connectWorkspaceUriHandler(
      new URLSearchParams({
        connectionString: `SubscriptionId=sub;ResourceGroupName=rg;WorkspaceName=ws;ApiKey=${badEndpointKey};QuantumEndpoint=https://evil.example.com`,
      }),
    );

    // 4. Valid connection string -> saves workspace to secret storage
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
    assert.ok(output.includes("[REDACTED]"));
  });
});
