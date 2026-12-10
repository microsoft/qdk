// Copyright (c) Microsoft Corporation.
// Licensed under the MIT License.

import { assert } from "chai";
import {
  redactAuthSession,
  redactHeaders,
  redactUriQuery,
  redactWorkspace,
} from "../../../src/azure/logRedaction.js";

suite("Azure Output Channel log redaction", () => {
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
    assert.strictEqual(session.accessToken, "secret-jwt");
    assert.isUndefined(redactAuthSession(undefined));
  });

  test("redactHeaders redacts sensitive headers case-insensitively and strips x-proxy-to query", () => {
    const headers: [string, string][] = [
      ["Content-Type", "application/json"],
      ["AUTHORIZATION", "Bearer secret-token"],
      ["X-MS-Quantum-Api-Key", "api-key=="],
      [
        "X-Proxy-To",
        "https://acct.blob.core.windows.net/c/b?sv=2023&sig=SAS==",
      ],
    ];
    assert.deepEqual(redactHeaders(headers), [
      ["Content-Type", "application/json"],
      ["AUTHORIZATION", "[REDACTED]"],
      ["X-MS-Quantum-Api-Key", "[REDACTED]"],
      ["X-Proxy-To", "https://acct.blob.core.windows.net/c/b?[REDACTED]"],
    ]);
    assert.strictEqual(headers[1][1], "Bearer secret-token");
  });

  test("redactUriQuery strips credentials, query strings, secret hashes, and malformed URLs", () => {
    assert.strictEqual(
      redactUriQuery(
        "https://user:pass@acct.blob.core.windows.net/c/b?sv=2023&sig=SAS==#token=t",
      ),
      "https://[REDACTED]@acct.blob.core.windows.net/c/b?[REDACTED]#[REDACTED]",
    );
    assert.strictEqual(
      redactUriQuery("https://westus.quantum.azure.com"),
      "https://westus.quantum.azure.com",
    );
    assert.strictEqual(redactUriQuery(":::not-a-url?sig=SECRET"), "[REDACTED]");
    assert.strictEqual(redactUriQuery(""), "");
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
    assert.isFalse("apiKey" in redacted);
    assert.strictEqual(ws.apiKey, "secret-key==");
  });
});
