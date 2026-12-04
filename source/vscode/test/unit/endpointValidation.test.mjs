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
const { isValidQuantumEndpointUri, stripWorkspaceFromEndpoint } = await import(
  `data:text/javascript;base64,${Buffer.from(bundled.outputFiles[0].text).toString("base64")}`
);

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
