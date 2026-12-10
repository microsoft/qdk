// Copyright (c) Microsoft Corporation.
// Licensed under the MIT License.

// @ts-check

import assert from "node:assert/strict";
import { test } from "node:test";
import { fileURLToPath } from "node:url";
import { build } from "esbuild";

const entry = fileURLToPath(
  new URL("../src/azure/endpointValidation.ts", import.meta.url),
);
const { outputFiles } = await build({
  entryPoints: [entry],
  bundle: true,
  format: "esm",
  write: false,
});

/** @type {typeof import("../src/azure/endpointValidation.ts")} */
const { isValidQuantumEndpointUri, stripWorkspaceFromEndpoint } = await import(
  `data:text/javascript;base64,${Buffer.from(outputFiles[0].contents).toString("base64")}`
);

const west = "https://westus.quantum.azure.com";
const eastV2 = "https://eastus2-v2.quantum.azure.com";

test("isValidQuantumEndpointUri accepts valid Azure Quantum endpoints", () => {
  for (const uri of [
    west,
    `${eastV2}:443/`,
    "https://my-workspace.westus.quantum.azure.com",
    "HTTPS://WestUS.Quantum.Azure.Com/",
  ]) {
    assert.equal(isValidQuantumEndpointUri(uri), true, uri);
  }
});

test("isValidQuantumEndpointUri rejects invalid and bypass endpoints", () => {
  for (const uri of [
    "http://westus.quantum.azure.com",
    "https://evil.com",
    "https://evilquantum.azure.com",
    "https://quantum.azure.com",
    "https://.quantum.azure.com",
    "https://-westus.quantum.azure.com",
    `${west}.evil.com`,
    `${west}@evil.com`,
    "https://user:pass@westus.quantum.azure.com",
    "https://evil.com/.quantum.azure.com",
    `${west}/api`,
    `${west}?foo=bar`,
    `${west}#frag`,
    `${west}:8443`,
    "https:westus.quantum.azure.com",
    "not-a-url",
  ]) {
    assert.equal(isValidQuantumEndpointUri(uri), false, uri);
  }
});

test("stripWorkspaceFromEndpoint normalizes valid URIs and leaves invalid URIs invalid", () => {
  for (const [uri, ws, expected] of [
    ["https://ws-dev.eastus2-v2.quantum.azure.com", "ws-dev", eastV2],
    ["https://MyWorkspace.westus.quantum.azure.com/", "myworkspace", west],
    [`${eastV2}:443/`, "other", eastV2],
    [west, "westus", west],
  ]) {
    assert.equal(stripWorkspaceFromEndpoint(uri, ws), expected);
  }

  for (const [uri, ws] of [
    ["https://myws.westus.quantum.azure.com/extra", "myws"],
    ["https://myws.evil.com", "myws"],
    ["https://.westus.quantum.azure.com", ""],
  ]) {
    assert.equal(
      isValidQuantumEndpointUri(stripWorkspaceFromEndpoint(uri, ws)),
      false,
      uri,
    );
  }
});
