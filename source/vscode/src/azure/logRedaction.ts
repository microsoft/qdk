// Copyright (c) Microsoft Corporation.
// Licensed under the MIT License.

export const REDACTED = "[REDACTED]";

const SENSITIVE_HEADER_RE =
  /^(authorization|x-ms-quantum-api-key)$|api[-_]?key|token|secret/i;

const SAS_URI_FIELDS = new Set([
  "sasUri",
  "containerUri",
  "inputDataUri",
  "outputDataUri",
]);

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
  return headers.map(([name, value]) => [
    name,
    SENSITIVE_HEADER_RE.test(name.trim()) && value ? REDACTED : value,
  ]);
}

export function redactUriQuery(uri: string): string {
  if (!uri) return uri;
  try {
    const u = new URL(uri);
    const hasAuth = Boolean(u.username || u.password);
    const hasQuery = u.search.length > 1;
    if (!hasAuth && !hasQuery) return uri;
    return `${u.origin}${u.pathname}${hasQuery ? `?${REDACTED}` : ""}`;
  } catch {
    return REDACTED;
  }
}

export function redactPayload(value: unknown, space?: number): string {
  return JSON.stringify(
    value,
    (key, val) =>
      SAS_URI_FIELDS.has(key) && typeof val === "string"
        ? redactUriQuery(val)
        : val,
    space,
  );
}

export function redactJsonBody(body?: string): string | undefined {
  if (!body) return body;
  try {
    return redactPayload(JSON.parse(body));
  } catch {
    return REDACTED;
  }
}

export function redactConnectionString(connStr: string | null): string {
  if (!connStr) return String(connStr);
  return connStr
    .replace(/(api[-_]?key\s*=)[^;]+/gi, `$1${REDACTED}`)
    .replace(
      /(quantumendpoint\s*=)([^;]+)/gi,
      (_m, prefix: string, uri: string) =>
        `${prefix}${redactUriQuery(uri.trim())}`,
    );
}

export function redactWorkspace(workspace: {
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
