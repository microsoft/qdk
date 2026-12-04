// Copyright (c) Microsoft Corporation.
// Licensed under the MIT License.

// @ts-check

import assert from "node:assert/strict";
import { dirname, join } from "node:path";
import { describe, test } from "node:test";
import { fileURLToPath } from "node:url";
import { build as esbuild } from "esbuild";

const thisDir = dirname(fileURLToPath(import.meta.url));
const modulePath = join(
  thisDir,
  "..",
  "..",
  "src",
  "azure",
  "endpointValidation.ts",
);

const bundled = await esbuild({
  entryPoints: [modulePath],
  bundle: true,
  write: false,
  format: "esm",
  platform: "neutral",
  target: ["es2022"],
});

/** @type {typeof import("../../src/azure/endpointValidation.ts")} */
const {
  INVALID_QUANTUM_ENDPOINT_MESSAGE,
  isValidQuantumEndpointUri,
  stripWorkspaceFromEndpoint,
} = await import(
  `data:text/javascript;base64,${Buffer.from(bundled.outputFiles[0].text).toString("base64")}`
);

/**
 * Bundles `workspaceActions.ts` with minimal stubs for `vscode`, `qsharp-lang`,
 * and `../telemetry` so the real `getWorkspaceWithConnectionString` and
 * `queryWorkspace` flows can be tested directly under `node:test`.
 */
async function loadWorkspaceActions() {
  const workspaceActionsPath = join(
    thisDir,
    "..",
    "..",
    "src",
    "azure",
    "workspaceActions.ts",
  );

  /** @type {import("esbuild").Plugin} */
  const stubPlugin = {
    name: "vscode-unit-test-stubs",
    setup(build) {
      build.onResolve({ filter: /^(vscode|qsharp-lang)$/ }, (args) => ({
        path: args.path,
        namespace: "test-stub",
      }));
      build.onResolve({ filter: /^\.\.\/telemetry$/ }, (args) => ({
        path: args.path,
        namespace: "test-stub",
      }));
      build.onLoad({ filter: /.*/, namespace: "test-stub" }, (args) => {
        if (args.path === "vscode") {
          return {
            loader: "js",
            contents: `
              export class TreeItem {}
              export class EventEmitter { event = () => {}; fire() {} }
              export class ThemeIcon {}
              export class MarkdownString {}
              export const TreeItemCollapsibleState = { None: 0, Collapsed: 1, Expanded: 2 };
              export const window = {
                showInputBox: (...a) => globalThis.__vscodeTestHooks.showInputBox(...a),
                showErrorMessage: (...a) => globalThis.__vscodeTestHooks.showErrorMessage(...a),
              };
              export const authentication = {
                getSession: (...a) => globalThis.__vscodeTestHooks.getSession(...a),
              };
              export const workspace = {
                getConfiguration: () => ({ get: () => undefined }),
              };
              export const Uri = { parse: (s) => new URL(s) };
            `,
          };
        }
        if (args.path === "qsharp-lang") {
          return {
            loader: "js",
            contents: `
              export const qsharpLibraryUriScheme = "qsharp-library-source";
              export const log = {
                debug() {},
                info() {},
                warn() {},
                error() {},
                trace() {},
                getLogLevel: () => 0,
              };
            `,
          };
        }
        return {
          loader: "js",
          contents: `
            export const EventType = {
              QueryWorkspaceStart: "Qsharp.QueryWorkspaceStart",
              QueryWorkspaceEnd: "Qsharp.QueryWorkspaceEnd",
              AuthSessionStart: "Qsharp.AuthSessionStart",
              AuthSessionEnd: "Qsharp.AuthSessionEnd",
              AzureRequestFailed: "Qsharp.AzureRequestFailed",
              StorageRequestFailed: "Qsharp.StorageRequestFailed",
              GetJobFilesStart: "Qsharp.GetJobFilesStart",
              GetJobFilesEnd: "Qsharp.GetJobFilesEnd",
              SubmitToAzureStart: "Qsharp.SubmitToAzureStart",
              SubmitToAzureEnd: "Qsharp.SubmitToAzureEnd",
            };
            export const UserFlowStatus = {
              Succeeded: "succeeded",
              Failed: "failed",
              Aborted: "aborted",
            };
            export function sendTelemetryEvent() {}
            export function getUserAgent() { return "test-agent"; }
          `,
        };
      });
    },
  };

  const result = await esbuild({
    entryPoints: [workspaceActionsPath],
    bundle: true,
    write: false,
    format: "esm",
    platform: "node",
    target: ["es2022"],
    plugins: [stubPlugin],
  });

  /** @type {typeof import("../../src/azure/workspaceActions.ts")} */
  return await import(
    `data:text/javascript;base64,${Buffer.from(result.outputFiles[0].text).toString("base64")}`
  );
}

const { getWorkspaceWithConnectionString, queryWorkspace } =
  await loadWorkspaceActions();

describe("isValidQuantumEndpointUri", () => {
  const validEndpoints = [
    "https://westus.quantum.azure.com",
    "https://eastus2-v2.quantum.azure.com",
    "https://westus.quantum.azure.com:443",
    "https://eastus2-v2.quantum.azure.com:443/",
    "https://westus.quantum.azure.com/",
    "https://eastus2-v2.quantum.azure.com/",
    "https://my-workspace.westus.quantum.azure.com",
    "HTTPS://WestUS.Quantum.Azure.Com",
  ];

  for (const endpoint of validEndpoints) {
    test(`accepts valid endpoint: ${endpoint}`, () => {
      assert.equal(isValidQuantumEndpointUri(endpoint), true);
    });
  }

  /** @type {[string, string][]} */
  const invalidEndpoints = [
    ["non-HTTPS scheme", "http://westus.quantum.azure.com"],
    ["javascript scheme", "javascript:alert(1)"],
    ["non-Azure host", "https://evil.com"],
    ["lookalike suffix without dot", "https://evilquantum.azure.com"],
    ["apex quantum.azure.com without region", "https://quantum.azure.com"],
    ["bare leading dot subdomain", "https://.quantum.azure.com"],
    ["empty DNS label", "https://a..quantum.azure.com"],
    ["leading dot before region", "https://.westus.quantum.azure.com"],
    ["leading hyphen in label", "https://-westus.quantum.azure.com"],
    ["trailing hyphen in label", "https://westus-.quantum.azure.com"],
    ["trailing dot on FQDN", "https://westus.quantum.azure.com."],
    [
      "suffix in prefix of attacker host",
      "https://westus.quantum.azure.com.evil.com",
    ],
    ["userinfo host bypass", "https://westus.quantum.azure.com@evil.com"],
    ["credentials on valid host", "https://user:pass@westus.quantum.azure.com"],
    ["empty userinfo at-sign", "https://@westus.quantum.azure.com"],
    ["suffix in path of attacker host", "https://evil.com/.quantum.azure.com"],
    ["extra path segment", "https://westus.quantum.azure.com/api"],
    ["double slash path", "https://westus.quantum.azure.com//"],
    ["query string", "https://westus.quantum.azure.com?foo=bar"],
    ["empty trailing query", "https://westus.quantum.azure.com?"],
    ["hash fragment", "https://westus.quantum.azure.com#section"],
    ["empty trailing hash", "https://westus.quantum.azure.com#"],
    ["non-443 port 8443", "https://westus.quantum.azure.com:8443"],
    ["non-443 port 80", "https://westus.quantum.azure.com:80"],
    ["backslash in endpoint", "https://westus.quantum.azure.com\\"],
    ["embedded newline", "https://westus.\nquantum.azure.com"],
    ["surrounding whitespace", " https://westus.quantum.azure.com "],
    ["empty string", ""],
    ["malformed URL", "not-a-url"],
    ["missing slashes after scheme", "https:westus.quantum.azure.com"],
    ["triple slash after scheme", "https:///westus.quantum.azure.com"],
  ];

  for (const [label, endpoint] of invalidEndpoints) {
    test(`rejects invalid endpoint (${label}): ${JSON.stringify(endpoint)}`, () => {
      assert.equal(isValidQuantumEndpointUri(endpoint), false);
    });
  }
});

describe("stripWorkspaceFromEndpoint", () => {
  test("strips matching workspace subdomain from regional and v2 endpoints", () => {
    assert.equal(
      stripWorkspaceFromEndpoint(
        "https://ws-devtools-prod.westus-v2.quantum.azure.com",
        "ws-devtools-prod",
      ),
      "https://westus-v2.quantum.azure.com",
    );
    assert.equal(
      stripWorkspaceFromEndpoint(
        "https://MyWorkspace.westus.quantum.azure.com/",
        "myworkspace",
      ),
      "https://westus.quantum.azure.com",
    );
  });

  test("normalizes trailing slash and explicit port 443 on valid endpoints", () => {
    assert.equal(
      stripWorkspaceFromEndpoint(
        "https://westus.quantum.azure.com/",
        "myworkspace",
      ),
      "https://westus.quantum.azure.com",
    );
    assert.equal(
      stripWorkspaceFromEndpoint(
        "https://eastus2-v2.quantum.azure.com:443/",
        "myworkspace",
      ),
      "https://eastus2-v2.quantum.azure.com",
    );
  });

  test("preserves region when workspace name matches region", () => {
    assert.equal(
      stripWorkspaceFromEndpoint("https://westus.quantum.azure.com", "westus"),
      "https://westus.quantum.azure.com",
    );
  });

  test("does not sanitize invalid endpoints into valid ones", () => {
    /** @type {[string, string][]} */
    const cases = [
      ["https://myws.westus.quantum.azure.com/extra", "myws"],
      ["https://myws.westus.quantum.azure.com?foo=bar", "myws"],
      ["https://myws.westus.quantum.azure.com:8443", "myws"],
      ["https://myws.evil.com", "myws"],
      ["https://westus.quantum.azure.com@evil.com", "myws"],
      ["https://.westus.quantum.azure.com", ""],
      ["not-a-url", "myws"],
    ];

    for (const [endpoint, workspaceName] of cases) {
      const stripped = stripWorkspaceFromEndpoint(endpoint, workspaceName);
      assert.equal(
        isValidQuantumEndpointUri(stripped),
        false,
        `expected ${JSON.stringify(endpoint)} (workspace ${JSON.stringify(workspaceName)}) to stay invalid`,
      );
    }
  });
});

describe("manual connection string and queryWorkspace endpoint guards", () => {
  const invalidApiKeyConnStr =
    "SubscriptionId=00000000-0000-0000-0000-000000000000;ResourceGroupName=rg;WorkspaceName=ws;ApiKey=secret-key;QuantumEndpoint=https://evil.com";
  const invalidEntraConnStr =
    "SubscriptionId=00000000-0000-0000-0000-000000000000;ResourceGroupName=rg;WorkspaceName=ws;TenantId=11111111-1111-1111-1111-111111111111;QuantumEndpoint=https://westus.quantum.azure.com@evil.com";

  test("getWorkspaceWithConnectionString rejects invalid endpoint before auth/fetch and aborts on cancel", async () => {
    const errorCalls = [];
    let authCalls = 0;
    let fetchCalls = 0;
    const originalFetch = globalThis.fetch;

    /** @type {any} */ (globalThis).__vscodeTestHooks = {
      showInputBox: async () => invalidApiKeyConnStr,
      showErrorMessage: async (...args) => {
        errorCalls.push(args);
        return undefined;
      },
      getSession: async () => {
        authCalls++;
        throw new Error("getSession must not be called for invalid endpoint");
      },
    };
    globalThis.fetch = async () => {
      fetchCalls++;
      throw new Error("fetch must not be called for invalid endpoint");
    };

    try {
      const endEventProperties = {
        associationId: "test-assoc-1",
        reason: "",
        flowStatus: /** @type {any} */ ("succeeded"),
      };
      const result = await getWorkspaceWithConnectionString(endEventProperties);

      assert.equal(result, undefined);
      assert.equal(authCalls, 0);
      assert.equal(fetchCalls, 0);
      assert.equal(errorCalls.length, 1);
      assert.deepEqual(errorCalls[0], [
        INVALID_QUANTUM_ENDPOINT_MESSAGE,
        { modal: true },
        "Retry",
      ]);
      assert.equal(endEventProperties.flowStatus, "aborted");
      assert.equal(
        endEventProperties.reason,
        "invalid workspace endpoint URI entered",
      );
    } finally {
      globalThis.fetch = originalFetch;
      delete (/** @type {any} */ (globalThis).__vscodeTestHooks);
    }
  });

  test("getWorkspaceWithConnectionString retries on invalid endpoint and never calls auth or fetch", async () => {
    const inputs = [invalidEntraConnStr, undefined];
    const errorCalls = [];
    let inputCalls = 0;
    let authCalls = 0;
    let fetchCalls = 0;
    const originalFetch = globalThis.fetch;

    /** @type {any} */ (globalThis).__vscodeTestHooks = {
      showInputBox: async () => inputs[inputCalls++],
      showErrorMessage: async (...args) => {
        errorCalls.push(args);
        return "Retry";
      },
      getSession: async () => {
        authCalls++;
        throw new Error("getSession must not be called for invalid endpoint");
      },
    };
    globalThis.fetch = async () => {
      fetchCalls++;
      throw new Error("fetch must not be called for invalid endpoint");
    };

    try {
      const endEventProperties = {
        associationId: "test-assoc-2",
        reason: "",
        flowStatus: /** @type {any} */ ("succeeded"),
      };
      const result = await getWorkspaceWithConnectionString(endEventProperties);

      assert.equal(result, undefined);
      assert.equal(inputCalls, 2);
      assert.equal(authCalls, 0);
      assert.equal(fetchCalls, 0);
      assert.equal(errorCalls.length, 1);
      assert.deepEqual(errorCalls[0], [
        INVALID_QUANTUM_ENDPOINT_MESSAGE,
        { modal: true },
        "Retry",
      ]);
      assert.equal(endEventProperties.flowStatus, "aborted");
      assert.equal(endEventProperties.reason, "no connection string entered");
    } finally {
      globalThis.fetch = originalFetch;
      delete (/** @type {any} */ (globalThis).__vscodeTestHooks);
    }
  });

  test("queryWorkspace rejects invalid endpoint before acquiring auth token or calling fetch", async () => {
    let authCalls = 0;
    let fetchCalls = 0;
    const originalFetch = globalThis.fetch;

    /** @type {any} */ (globalThis).__vscodeTestHooks = {
      showInputBox: async () => undefined,
      showErrorMessage: async () => undefined,
      getSession: async () => {
        authCalls++;
        throw new Error("getSession must not be called for invalid endpoint");
      },
    };
    globalThis.fetch = async () => {
      fetchCalls++;
      throw new Error("fetch must not be called for invalid endpoint");
    };

    try {
      await assert.rejects(
        () =>
          queryWorkspace({
            id: "/subscriptions/00000000-0000-0000-0000-000000000000/resourceGroups/rg/providers/Microsoft.Quantum/Workspaces/ws",
            name: "ws",
            endpointUri: "https://evil.com",
            tenantId: "11111111-1111-1111-1111-111111111111",
            providers: [],
            jobs: [],
          }),
        { message: INVALID_QUANTUM_ENDPOINT_MESSAGE },
      );
      assert.equal(authCalls, 0);
      assert.equal(fetchCalls, 0);
    } finally {
      globalThis.fetch = originalFetch;
      delete (/** @type {any} */ (globalThis).__vscodeTestHooks);
    }
  });
});
