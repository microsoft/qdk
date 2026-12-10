// Copyright (c) Microsoft Corporation.
// Licensed under the MIT License.

import { assert } from "chai";
import {
  redactHeaders,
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
});
