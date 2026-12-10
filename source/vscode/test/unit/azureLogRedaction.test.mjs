// Copyright (c) Microsoft Corporation.
// Licensed under the MIT License.

import assert from "node:assert/strict";
import { test } from "node:test";
import { fileURLToPath } from "node:url";
import { build } from "esbuild";

const extensionRoot = new URL("../../", import.meta.url);
const { outputFiles } = await build({
  entryPoints: [
    fileURLToPath(new URL("src/azure/logRedaction.ts", extensionRoot)),
  ],
  bundle: true,
  format: "esm",
  write: false,
});
const { redactAuthSession, redactHeaders, redactUriQuery, redactWorkspace } =
  await import(
    `data:text/javascript;base64,${Buffer.from(outputFiles[0].contents).toString("base64")}`
  );

test("redactAuthSession returns allowlisted fields without mutating input", () => {
  const session = {
    id: "s1",
    accessToken: "secret-jwt",
    idToken: "secret-id",
    account: { id: "a1", label: "u@contoso.com" },
    scopes: ["https://quantum.microsoft.com/user_impersonation"],
  };
  assert.deepEqual(redactAuthSession(session), {
    id: "s1",
    account: { id: "a1", label: "u@contoso.com" },
    scopes: ["https://quantum.microsoft.com/user_impersonation"],
    accessToken: "[REDACTED]",
  });
  assert.equal(session.accessToken, "secret-jwt");
  assert.equal(redactAuthSession(undefined), undefined);
});

test("redactHeaders redacts sensitive headers case-insensitively and strips x-proxy-to query", () => {
  const headers = [
    ["Content-Type", "application/json"],
    ["AUTHORIZATION", "Bearer secret-token"],
    ["X-MS-Quantum-Api-Key", "api-key=="],
    ["X-Proxy-To", "https://acct.blob.core.windows.net/c/b?sv=2023&sig=SAS=="],
  ];
  assert.deepEqual(redactHeaders(headers), [
    ["Content-Type", "application/json"],
    ["AUTHORIZATION", "[REDACTED]"],
    ["X-MS-Quantum-Api-Key", "[REDACTED]"],
    ["X-Proxy-To", "https://acct.blob.core.windows.net/c/b?[REDACTED]"],
  ]);
  assert.equal(headers[1][1], "Bearer secret-token");
});

test("redactUriQuery strips credentials, query strings, secret hashes, and malformed URLs", () => {
  assert.equal(
    redactUriQuery(
      "https://user:pass@acct.blob.core.windows.net/c/b?sv=2023&sig=SAS==#token=t",
    ),
    "https://[REDACTED]@acct.blob.core.windows.net/c/b?[REDACTED]#[REDACTED]",
  );
  assert.equal(
    redactUriQuery("https://westus.quantum.azure.com"),
    "https://westus.quantum.azure.com",
  );
  assert.equal(redactUriQuery(":::not-a-url?sig=SECRET"), "[REDACTED]");
  assert.equal(redactUriQuery(""), "");
});

test("redactWorkspace returns allowlisted fields and omits apiKey", () => {
  const ws = {
    id: "/subscriptions/s/resourceGroups/r/providers/Microsoft.Quantum/Workspaces/w",
    name: "w",
    endpointUri: "https://user:pass@westus.quantum.azure.com?sig=t",
    tenantId: "t1",
    apiKey: "secret-key==",
    providers: [],
    jobs: [],
  };
  const redacted = redactWorkspace(ws);
  assert.deepEqual(redacted, {
    id: ws.id,
    name: "w",
    endpointUri: "https://[REDACTED]@westus.quantum.azure.com/?[REDACTED]",
    tenantId: "t1",
    hasApiKey: true,
  });
  assert.equal("apiKey" in redacted, false);
  assert.equal(ws.apiKey, "secret-key==");
});
