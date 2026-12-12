// Copyright (c) Microsoft Corporation.
// Licensed under the MIT License.

export const REDACTED = "[REDACTED]";

const SENSITIVE_HEADER_RE =
  /^(authorization|x-ms-quantum-api-key)$|api[-_]?key|token|secret/i;

const SENSITIVE_QUERY_PARAM_RE =
  /^(sig|code|password)$|api[-_]?key|token|secret/i;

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
    let queryChanged = false;
    const params: string[] = [];
    u.searchParams.forEach((v, k) => {
      if (SENSITIVE_QUERY_PARAM_RE.test(k) && v) {
        queryChanged = true;
        params.push(`${encodeURIComponent(k)}=${REDACTED}`);
      } else {
        params.push(`${encodeURIComponent(k)}=${encodeURIComponent(v)}`);
      }
    });
    if (!hasAuth && !queryChanged) return uri;
    const query = params.length > 0 ? `?${params.join("&")}` : "";
    return `${u.origin}${u.pathname}${query}${u.hash}`;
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

export function redactWorkspace<
  T extends { endpointUri: string; apiKey?: string },
>(workspace: T): T {
  return {
    ...workspace,
    endpointUri: redactUriQuery(workspace.endpointUri),
    ...(workspace.apiKey ? { apiKey: REDACTED } : {}),
  };
}
