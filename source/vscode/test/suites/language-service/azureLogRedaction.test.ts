// Copyright (c) Microsoft Corporation.
// Licensed under the MIT License.

import { assert } from "chai";
import {
  redactConnectionString,
  redactHeaders,
  redactJsonBody,
  redactPayload,
  redactUriQuery,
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

  test("redactUriQuery strips SAS query parameters and fails closed on invalid URIs", () => {
    assert.strictEqual(
      redactUriQuery(
        "https://acct.blob.core.windows.net/job-1/outputData?sv=2023-01-03&sp=r&sig=abc%3D%3D",
      ),
      "https://acct.blob.core.windows.net/job-1/outputData?[REDACTED]",
    );
    assert.strictEqual(
      redactUriQuery("https://acct.blob.core.windows.net/job-1/outputData"),
      "https://acct.blob.core.windows.net/job-1/outputData",
    );
    assert.strictEqual(redactUriQuery("not-a-url?sig=SECRET"), "[REDACTED]");
  });

  test("redactPayload and redactJsonBody redact SAS URI fields while keeping non-secret fields", () => {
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
      containerUri: "https://acct.blob.core.windows.net/job-1?[REDACTED]",
      outputDataUri: "https://acct.blob.core.windows.net/job-1/out?[REDACTED]",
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
});
