// Copyright (c) Microsoft Corporation.
// Licensed under the MIT License.

export const REDACTED = "[REDACTED]";

const SENSITIVE_HEADER_NAMES = new Set([
  "authorization",
  "proxy-authorization",
  "x-ms-quantum-api-key",
  "api-key",
  "x-api-key",
  "ocp-apim-subscription-key",
  "cookie",
  "set-cookie",
]);

const SENSITIVE_HEADER_PATTERN =
  /token|secret|password|credential|apikey|api-key/i;

const SAFE_ERROR_CODE_PATTERN = /^[A-Za-z0-9_.-]{1,64}$/;

function isSensitiveHeaderName(name: string): boolean {
  const lower = name.trim().toLowerCase();
  return (
    SENSITIVE_HEADER_NAMES.has(lower) || SENSITIVE_HEADER_PATTERN.test(lower)
  );
}

function redactHeaderValue(name: string, value: string): string {
  const lower = name.trim().toLowerCase();
  if (lower === "x-proxy-to") {
    return redactUriQuery(value);
  }
  if (isSensitiveHeaderName(lower)) {
    return value.length > 0 ? REDACTED : value;
  }
  return value;
}

export type AuthSessionSummary = {
  id: string;
  account: unknown;
  scopes: readonly string[];
  accessToken: string;
};

export function redactAuthSession(session: {
  id: string;
  account: unknown;
  scopes: readonly string[];
  accessToken?: string;
}): AuthSessionSummary;
export function redactAuthSession(
  session:
    | {
        id: string;
        account: unknown;
        scopes: readonly string[];
        accessToken?: string;
      }
    | null
    | undefined,
): AuthSessionSummary | null | undefined;
export function redactAuthSession(
  session:
    | {
        id: string;
        account: unknown;
        scopes: readonly string[];
        accessToken?: string;
      }
    | null
    | undefined,
): AuthSessionSummary | null | undefined {
  if (!session || typeof session !== "object") {
    return session;
  }
  return {
    id: session.id,
    account: session.account,
    scopes: [...session.scopes],
    accessToken: session.accessToken ? REDACTED : "",
  };
}

export function redactHeaders(
  headers: ReadonlyArray<readonly [string, string]>,
): [string, string][];
export function redactHeaders(
  headers: Record<string, string>,
): Record<string, string>;
export function redactHeaders(headers: Headers): [string, string][];
export function redactHeaders(
  headers:
    | ReadonlyArray<readonly [string, string]>
    | Record<string, string>
    | Headers
    | null
    | undefined,
): [string, string][] | Record<string, string> | null | undefined;
export function redactHeaders(
  headers:
    | ReadonlyArray<readonly [string, string]>
    | Record<string, string>
    | Headers
    | null
    | undefined,
): [string, string][] | Record<string, string> | null | undefined {
  if (!headers) {
    return headers;
  }
  if (Array.isArray(headers)) {
    return headers.map(([name, value]) => [
      name,
      redactHeaderValue(name, value),
    ]);
  }
  if (typeof Headers !== "undefined" && headers instanceof Headers) {
    const out: [string, string][] = [];
    headers.forEach((value, name) => {
      out.push([name, redactHeaderValue(name, value)]);
    });
    return out;
  }
  const out: Record<string, string> = {};
  for (const [name, value] of Object.entries(headers)) {
    out[name] = redactHeaderValue(name, value);
  }
  return out;
}

export function redactUriQuery(uri: string | null | undefined): string {
  if (uri === null || uri === undefined) {
    return String(uri);
  }
  if (uri === "") {
    return "";
  }

  try {
    const url = new URL(uri);
    const hasCredentials = url.username !== "" || url.password !== "";
    const hasQuery = url.search.length > 1;
    const hasSensitiveHash = url.hash.length > 1 && url.hash.includes("=");
    if (!hasCredentials && !hasQuery && !hasSensitiveHash) {
      return uri;
    }
    const auth = hasCredentials ? `${REDACTED}@` : "";
    const base = url.host
      ? `${url.protocol}//${auth}${url.host}${url.pathname}`
      : `${url.protocol}${url.pathname}`;
    const query = hasQuery ? `?${REDACTED}` : "";
    const hash = hasSensitiveHash ? `#${REDACTED}` : url.hash;
    return `${base}${query}${hash}`;
  } catch {
    let sanitized = uri;
    const schemeIdx = sanitized.indexOf("://");
    if (schemeIdx !== -1) {
      const authorityStart = schemeIdx + 3;
      const slashIdx = sanitized.indexOf("/", authorityStart);
      const queryIdx = sanitized.indexOf("?", authorityStart);
      const authorityEnd =
        slashIdx === -1
          ? queryIdx === -1
            ? sanitized.length
            : queryIdx
          : queryIdx === -1
            ? slashIdx
            : Math.min(slashIdx, queryIdx);
      const authority = sanitized.slice(authorityStart, authorityEnd);
      const atIdx = authority.lastIndexOf("@");
      if (atIdx !== -1) {
        sanitized =
          sanitized.slice(0, authorityStart) +
          REDACTED +
          authority.slice(atIdx) +
          sanitized.slice(authorityEnd);
      }
    }

    const qIdx = sanitized.indexOf("?");
    if (qIdx === -1) {
      return sanitized;
    }
    const hIdx = sanitized.indexOf("#", qIdx);
    const queryPart = sanitized.slice(qIdx + 1, hIdx === -1 ? undefined : hIdx);
    const prefix = sanitized.slice(0, qIdx);
    const suffix = hIdx === -1 ? "" : sanitized.slice(hIdx);
    const redactedQuery = queryPart.length > 0 ? `?${REDACTED}` : "";
    return `${prefix}${redactedQuery}${suffix}`;
  }
}

export function formatSafeError(error: unknown): string {
  if (error instanceof Error) {
    const parts: string[] = [error.name || "Error"];
    const errObj = error as { status?: unknown; code?: unknown };
    if (typeof errObj.status === "number" && Number.isFinite(errObj.status)) {
      parts.push(`status=${errObj.status}`);
    }
    if (
      typeof errObj.code === "string" &&
      SAFE_ERROR_CODE_PATTERN.test(errObj.code)
    ) {
      parts.push(`code=${errObj.code}`);
    }
    return parts.join(" ");
  }
  return `NonError(${typeof error})`;
}

export type WorkspaceSummary = {
  id: string;
  name: string;
  endpointUri: string;
  tenantId: string;
  hasApiKey: boolean;
};

export function summarizeWorkspace(workspace: {
  id: string;
  name: string;
  endpointUri: string;
  tenantId: string;
  apiKey?: string;
}): WorkspaceSummary;
export function summarizeWorkspace(
  workspace:
    | {
        id: string;
        name: string;
        endpointUri: string;
        tenantId: string;
        apiKey?: string;
      }
    | null
    | undefined,
): WorkspaceSummary | null | undefined;
export function summarizeWorkspace(
  workspace:
    | {
        id: string;
        name: string;
        endpointUri: string;
        tenantId: string;
        apiKey?: string;
      }
    | null
    | undefined,
): WorkspaceSummary | null | undefined {
  if (!workspace || typeof workspace !== "object") {
    return workspace;
  }
  return {
    id: workspace.id,
    name: workspace.name,
    endpointUri: redactUriQuery(workspace.endpointUri),
    tenantId: workspace.tenantId,
    hasApiKey: Boolean(workspace.apiKey),
  };
}

export function summarizeWorkspaces(
  workspaces: ReadonlyArray<{
    id: string;
    name: string;
    endpointUri: string;
    tenantId: string;
    apiKey?: string;
  }>,
): WorkspaceSummary[] {
  if (!Array.isArray(workspaces)) {
    return [];
  }
  return workspaces.map((ws) => summarizeWorkspace(ws));
}

export function summarizeResponse(
  response:
    | { status?: number; statusText?: string; url?: string }
    | null
    | undefined,
): { status?: number; statusText?: string; url?: string } | null | undefined {
  if (!response || typeof response !== "object") {
    return response;
  }
  return {
    status: response.status,
    statusText: response.statusText,
    url: typeof response.url === "string" ? redactUriQuery(response.url) : "",
  };
}

export function summarizeResponseBody(
  result: unknown,
): Record<string, unknown> {
  if (Array.isArray(result)) {
    return { type: "array", itemCount: result.length };
  }
  if (result && typeof result === "object") {
    const obj = result as Record<string, unknown>;
    const summary: Record<string, unknown> = { keys: Object.keys(obj) };
    if (Array.isArray(obj.value)) {
      summary.itemCount = obj.value.length;
    }
    return summary;
  }
  return { type: typeof result };
}

export function summarizeJobs(
  jobs: ReadonlyArray<{
    id: string;
    name: string;
    target: string;
    status: string;
    creationTime: string;
  }>,
) {
  if (!Array.isArray(jobs)) {
    return { count: 0, jobs: [] };
  }
  return {
    count: jobs.length,
    jobs: jobs.map((job) => ({
      id: job.id,
      name: job.name,
      target: job.target,
      status: job.status,
      creationTime: job.creationTime,
    })),
  };
}
