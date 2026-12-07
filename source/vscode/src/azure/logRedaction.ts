// Copyright (c) Microsoft Corporation.
// Licensed under the MIT License.

export const REDACTED = "[REDACTED]";

const SENSITIVE_HEADERS = new Set([
  "authorization",
  "proxy-authorization",
  "x-ms-quantum-api-key",
  "api-key",
  "x-api-key",
  "ocp-apim-subscription-key",
  "cookie",
  "set-cookie",
]);
const SENSITIVE_HEADER_RE = /token|secret|password|credential|apikey|api-key/i;
const SAFE_ERROR_CODE_RE = /^[A-Za-z0-9_.-]{1,64}$/;

export function redactAuthSession(
  session?: {
    id: string;
    account: unknown;
    scopes: readonly string[];
    accessToken?: string;
  } | null,
) {
  if (!session) return session;
  return {
    id: session.id,
    account: session.account,
    scopes: [...session.scopes],
    accessToken: session.accessToken ? REDACTED : "",
  };
}

export function redactHeaders(
  headers: ReadonlyArray<readonly [string, string]>,
): [string, string][] {
  return headers.map(([name, value]) => {
    const lower = name.trim().toLowerCase();
    if (lower === "x-proxy-to") return [name, redactUriQuery(value)];
    if (SENSITIVE_HEADERS.has(lower) || SENSITIVE_HEADER_RE.test(lower)) {
      return [name, value ? REDACTED : value];
    }
    return [name, value];
  });
}

export function redactUriQuery(uri: string | null | undefined): string {
  if (!uri) return uri ?? String(uri);
  try {
    const u = new URL(uri);
    const hasAuth = Boolean(u.username || u.password);
    const hasQuery = u.search.length > 1;
    const hasSecretHash = u.hash.length > 1 && u.hash.includes("=");
    if (!hasAuth && !hasQuery && !hasSecretHash) return uri;
    const base = u.host
      ? `${u.protocol}//${hasAuth ? `${REDACTED}@` : ""}${u.host}${u.pathname}`
      : `${u.protocol}${u.pathname}`;
    return `${base}${hasQuery ? `?${REDACTED}` : ""}${hasSecretHash ? `#${REDACTED}` : u.hash}`;
  } catch {
    return REDACTED;
  }
}

export function formatSafeError(error: unknown): string {
  if (!(error instanceof Error)) return `NonError(${typeof error})`;
  const parts = [error.name || "Error"];
  const { status, code } = error as { status?: unknown; code?: unknown };
  if (typeof status === "number" && Number.isFinite(status)) {
    parts.push(`status=${status}`);
  }
  if (typeof code === "string" && SAFE_ERROR_CODE_RE.test(code)) {
    parts.push(`code=${code}`);
  }
  return parts.join(" ");
}

export function summarizeWorkspace(workspace: {
  id: string;
  name: string;
  endpointUri: string;
  tenantId: string;
  apiKey?: string;
}) {
  return {
    id: workspace.id,
    name: workspace.name,
    endpointUri: redactUriQuery(workspace.endpointUri),
    tenantId: workspace.tenantId,
    hasApiKey: Boolean(workspace.apiKey),
  };
}
