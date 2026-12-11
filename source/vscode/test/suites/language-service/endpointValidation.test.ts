// Copyright (c) Microsoft Corporation.
// Licensed under the MIT License.

import { assert } from "chai";
import {
  isValidQuantumEndpointUri,
  stripWorkspaceFromEndpoint,
} from "../../../src/azure/endpointValidation.js";

const west = "https://westus.quantum.azure.com";
const eastV2 = "https://eastus2-v2.quantum.azure.com";

suite("Azure Quantum endpoint validation", () => {
  test("isValidQuantumEndpointUri accepts valid Azure Quantum endpoints", () => {
    for (const uri of [
      west,
      `${eastV2}:443/`,
      "https://my-workspace.westus.quantum.azure.com",
      "HTTPS://WestUS.Quantum.Azure.Com/",
    ]) {
      assert.isTrue(isValidQuantumEndpointUri(uri), uri);
    }
  });

  test("isValidQuantumEndpointUri rejects invalid and bypass endpoints", () => {
    for (const uri of [
      "http://westus.quantum.azure.com",
      "https://evil.com",
      "https://evilquantum.azure.com",
      "https://quantum.azure.com",
      "https://.quantum.azure.com",
      "https://a..quantum.azure.com",
      `${west}.evil.com`,
      `${west}@evil.com`,
      "https://user:pass@westus.quantum.azure.com",
      "https://evil.com/.quantum.azure.com",
      `${west}/api`,
      `${west}?foo=bar`,
      `${west}#frag`,
      `${west}:8443`,
      "not-a-url",
    ]) {
      assert.isFalse(isValidQuantumEndpointUri(uri), uri);
    }
  });

  test("stripWorkspaceFromEndpoint normalizes valid URIs and leaves invalid URIs invalid", () => {
    for (const [uri, ws, expected] of [
      ["https://ws-dev.eastus2-v2.quantum.azure.com", "ws-dev", eastV2],
      ["https://MyWorkspace.westus.quantum.azure.com/", "myworkspace", west],
      [`${eastV2}:443/`, "other", eastV2],
      [west, "westus", west],
    ]) {
      assert.strictEqual(stripWorkspaceFromEndpoint(uri, ws), expected);
    }

    for (const [uri, ws] of [
      ["https://myws.westus.quantum.azure.com/extra", "myws"],
      ["https://myws.evil.com", "myws"],
      ["https://.westus.quantum.azure.com", ""],
    ]) {
      assert.isFalse(
        isValidQuantumEndpointUri(stripWorkspaceFromEndpoint(uri, ws)),
        uri,
      );
    }
  });
});
