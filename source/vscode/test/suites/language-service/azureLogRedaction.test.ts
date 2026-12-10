// Copyright (c) Microsoft Corporation.
// Licensed under the MIT License.

import { assert } from "chai";
import {
  redactConnectionString,
  redactHeaders,
  redactJsonBody,
  redactPayload,
  redactUriQuery,
  redactWorkspace,
} from "../../../src/azure/logRedaction.js";

suite("Azure Output Channel log redaction", () => {
  test("redactHeaders redacts auth headers without mutating the original array", () => {
    const headers: [string, string][] = [
      ["Content-Type", "application/json"],
      ["x-ms-useragent", "qdk-vscode"],
      ["Authorization", "Bearer secret-token"],
      ["X-MS-Quantum-Api-Key", "api-key=="],
    ];
    assert.deepEqual(redactHeaders(headers), [
      ["Content-Type", "application/json"],
      ["x-ms-useragent", "qdk-vscode"],
      ["Authorization", "[REDACTED]"],
      ["X-MS-Quantum-Api-Key", "[REDACTED]"],
    ]);
    assert.strictEqual(headers[2][1], "Bearer secret-token");
  });

  test("redactUriQuery redacts sensitive query params, keeps non-secret params, and fails closed on invalid URIs", () => {
    assert.strictEqual(
      redactUriQuery(
        "https://acct.blob.core.windows.net/job-1/outputData?sv=2023-01-03&sp=r&sig=abc%3D%3D",
      ),
      "https://acct.blob.core.windows.net/job-1/outputData?sv=2023-01-03&sp=r&sig=[REDACTED]",
    );
    assert.strictEqual(
      redactUriQuery(
        "https://westus.quantum.azure.com/storage/proxy?api-version=2026-01-15-preview",
      ),
      "https://westus.quantum.azure.com/storage/proxy?api-version=2026-01-15-preview",
    );
    assert.strictEqual(
      redactUriQuery("https://acct.blob.core.windows.net/job-1/outputData"),
      "https://acct.blob.core.windows.net/job-1/outputData",
    );
    assert.strictEqual(redactUriQuery("not-a-url?sig=SECRET"), "[REDACTED]");
  });

  test("redactPayload and redactJsonBody redact SAS signatures while keeping non-secret fields", () => {
    const job = {
      id: "job-1",
      target: "ionq.simulator",
      containerUri: "https://acct.blob.core.windows.net/job-1?sv=2023&sig=S1==",
      outputDataUri:
        "https://acct.blob.core.windows.net/job-1/out?sv=2023&sig=S2==",
    };
    assert.deepEqual(JSON.parse(redactPayload(job)), {
      id: "job-1",
      target: "ionq.simulator",
      containerUri:
        "https://acct.blob.core.windows.net/job-1?sv=2023&sig=[REDACTED]",
      outputDataUri:
        "https://acct.blob.core.windows.net/job-1/out?sv=2023&sig=[REDACTED]",
    });
    assert.deepEqual(
      JSON.parse(redactJsonBody(JSON.stringify(job)) ?? ""),
      JSON.parse(redactPayload(job)),
    );
    assert.strictEqual(redactJsonBody("not json"), "[REDACTED]");
  });

  test("redactConnectionString preserves non-secret fields and redacts ApiKey", () => {
    assert.strictEqual(
      redactConnectionString(
        "SubscriptionId=sub-1;ResourceGroupName=rg-1;WorkspaceName=ws-1;ApiKey=AbCd+123/==;QuantumEndpoint=https://westus.quantum.azure.com",
      ),
      "SubscriptionId=sub-1;ResourceGroupName=rg-1;WorkspaceName=ws-1;ApiKey=[REDACTED];QuantumEndpoint=https://westus.quantum.azure.com",
    );
    assert.strictEqual(
      redactConnectionString(
        "SubscriptionId=sub-1;WorkspaceName=fooApiKey=SECRET==;TenantId=t-1",
      ),
      "SubscriptionId=sub-1;WorkspaceName=fooApiKey=[REDACTED];TenantId=t-1",
    );
    assert.strictEqual(redactConnectionString(null), "null");
  });

  test("redactWorkspace redacts apiKey without mutating the workspace", () => {
    const ws = {
      id: "/subscriptions/s/resourceGroups/r/providers/Microsoft.Quantum/Workspaces/w",
      name: "w",
      endpointUri: "https://westus.quantum.azure.com",
      tenantId: "",
      apiKey: "secret-key==",
      providers: [],
      jobs: [],
    };
    assert.deepEqual(redactWorkspace(ws), { ...ws, apiKey: "[REDACTED]" });
    assert.strictEqual(ws.apiKey, "secret-key==");
  });
});
