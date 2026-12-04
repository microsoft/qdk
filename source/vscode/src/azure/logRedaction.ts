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

const SENSITIVE_OBJECT_KEYS = new Set([
  "apikey",
  "api_key",
  "api-key",
  "accesstoken",
  "access_token",
  "idtoken",
  "id_token",
  "refreshtoken",
  "refresh_token",
  "sastoken",
  "sas_token",
  "primarykey",
  "secondarykey",
  "token",
  "secret",
  "password",
  "authorization",
  "x-ms-quantum-api-key",
  "clientsecret",
  "client_secret",
]);

const SAFE_CONNECTION_STRING_KEYS = new Set([
  "subscriptionid",
  "resourcegroupname",
  "workspacename",
  "tenantid",
  "location",
]);

const URI_CONNECTION_STRING_KEYS = new Set(["quantumendpoint", "endpoint"]);

const KNOWN_SENSITIVE_CONNECTION_STRING_KEYS = new Set([
  "apikey",
  "api_key",
  "api-key",
  "sharedaccesskey",
  "accountkey",
  "sharedaccesssignature",
  "secret",
  "token",
  "password",
  "pwd",
]);

function isKnownConnectionStringKey(key: string): boolean {
  return (
    SAFE_CONNECTION_STRING_KEYS.has(key) ||
    URI_CONNECTION_STRING_KEYS.has(key) ||
    KNOWN_SENSITIVE_CONNECTION_STRING_KEYS.has(key)
  );
}

const INLINE_URL_WITH_QUERY_PATTERN = /https?:\/\/[^\s"'<>]+\?[^\s"'<>]+/g;

function hasNonEmptyValue(value: unknown): boolean {
  if (typeof value === "string") {
    return value.length > 0;
  }
  return value !== undefined && value !== null;
}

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

export function redactAuthSession<T extends object>(session: T): T;
export function redactAuthSession<T extends object>(
  session: T | null | undefined,
): T | null | undefined;
export function redactAuthSession(session: unknown): unknown {
  if (!session || typeof session !== "object") {
    return session;
  }
  const result: Record<string, unknown> = {};
  for (const [key, value] of Object.entries(
    session as Record<string, unknown>,
  )) {
    if (
      SENSITIVE_OBJECT_KEYS.has(key.toLowerCase()) &&
      hasNonEmptyValue(value)
    ) {
      result[key] = REDACTED;
    } else {
      result[key] = value;
    }
  }
  return result;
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
    // Fallback for malformed URIs: strip any userinfo and redact query string.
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

export function redactSearchParams(
  params: URLSearchParams | string | null | undefined,
): string {
  if (params === null || params === undefined) {
    return String(params);
  }
  const searchParams =
    typeof params === "string"
      ? new URLSearchParams(params.startsWith("?") ? params.slice(1) : params)
      : params;
  const parts: string[] = [];
  searchParams.forEach((value, key) => {
    parts.push(value.length > 0 ? `${key}=${REDACTED}` : `${key}=`);
  });
  return parts.join("&");
}

export function redactConnectionString(
  connStr: string | null | undefined,
): string {
  if (connStr === null || connStr === undefined) {
    return String(connStr);
  }
  if (connStr === "") {
    return "";
  }

  const segments = connStr.split(";");
  let hasRecognizedKey = false;

  const redactedSegments = segments.map((segment) => {
    const eqIdx = segment.indexOf("=");
    if (eqIdx === -1) {
      return segment.trim().length > 0 ? REDACTED : segment;
    }
    const rawKey = segment.slice(0, eqIdx);
    const rawValue = segment.slice(eqIdx + 1);
    const key = rawKey.trim().toLowerCase();
    const isKnown = isKnownConnectionStringKey(key);
    if (isKnown) {
      hasRecognizedKey = true;
    }

    // A bare base64 secret ending in "=" or "==" has "=" only as padding, not a key=value separator.
    if (!isKnown && /^=*$/.test(rawValue.trim())) {
      return REDACTED;
    }
    if (rawValue.trim().length === 0) {
      return `${rawKey}=${rawValue}`;
    }
    if (SAFE_CONNECTION_STRING_KEYS.has(key)) {
      return segment;
    }
    if (URI_CONNECTION_STRING_KEYS.has(key)) {
      return `${rawKey}=${redactUriQuery(rawValue.trim())}`;
    }
    return `${rawKey}=${REDACTED}`;
  });

  if (!hasRecognizedKey) {
    return REDACTED;
  }

  return redactedSegments.join(";");
}

export function redactWorkspace<T extends { apiKey?: string }>(workspace: T): T;
export function redactWorkspace<T extends { apiKey?: string }>(
  workspace: T | null | undefined,
): T | null | undefined;
export function redactWorkspace<T extends { apiKey?: string }>(
  workspace: T | null | undefined,
): T | null | undefined {
  if (!workspace || typeof workspace !== "object") {
    return workspace;
  }
  const cloned = { ...workspace } as T & {
    endpointUri?: string;
    jobs?: Array<{ outputDataUri?: string }>;
  };
  if (hasNonEmptyValue(cloned.apiKey)) {
    cloned.apiKey = REDACTED;
  }
  if (typeof cloned.endpointUri === "string" && cloned.endpointUri.length > 0) {
    cloned.endpointUri = redactUriQuery(cloned.endpointUri);
  }
  if (Array.isArray(cloned.jobs)) {
    cloned.jobs = cloned.jobs.map((job) =>
      job && typeof job === "object" && typeof job.outputDataUri === "string"
        ? { ...job, outputDataUri: redactUriQuery(job.outputDataUri) }
        : job,
    );
  }
  return cloned;
}

export function redactWorkspaces<T extends { apiKey?: string }>(
  workspaces: readonly T[],
): T[] {
  if (!Array.isArray(workspaces)) {
    return [];
  }
  return workspaces.map((ws) => redactWorkspace(ws));
}

export function redactWorkspacesJson(rawJson: string): string {
  try {
    const parsed: unknown = JSON.parse(rawJson);
    if (Array.isArray(parsed)) {
      return JSON.stringify(redactWorkspaces(parsed));
    }
    if (parsed && typeof parsed === "object") {
      return JSON.stringify(redactSensitiveData(parsed));
    }
    return JSON.stringify(parsed);
  } catch {
    return "[REDACTED: invalid workspaces JSON]";
  }
}

export function redactResponse(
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

export function redactSensitiveData(
  value: unknown,
  seen: WeakSet<object> = new WeakSet(),
): unknown {
  if (typeof value === "string") {
    if (
      (value.startsWith("http://") || value.startsWith("https://")) &&
      value.includes("?")
    ) {
      return redactUriQuery(value);
    }
    return value;
  }
  if (!value || typeof value !== "object") {
    return value;
  }
  if (seen.has(value)) {
    return "[Circular]";
  }
  seen.add(value);

  if (Array.isArray(value)) {
    return value.map((item) => redactSensitiveData(item, seen));
  }

  const out: Record<string, unknown> = {};
  for (const [key, val] of Object.entries(value as Record<string, unknown>)) {
    const lower = key.toLowerCase();
    if (SENSITIVE_OBJECT_KEYS.has(lower) && hasNonEmptyValue(val)) {
      out[key] = REDACTED;
    } else if (lower.includes("connectionstring") && typeof val === "string") {
      out[key] = redactConnectionString(val);
    } else if (
      (lower.endsWith("uri") ||
        lower.endsWith("url") ||
        lower === "nextlink") &&
      typeof val === "string"
    ) {
      out[key] = redactUriQuery(val);
    } else {
      out[key] = redactSensitiveData(val, seen);
    }
  }
  return out;
}

export function redactRequestBody(
  body: string | undefined,
): string | undefined {
  if (body === undefined || body === "") {
    return body;
  }
  try {
    const parsed: unknown = JSON.parse(body);
    return JSON.stringify(redactSensitiveData(parsed));
  } catch {
    return body.replace(INLINE_URL_WITH_QUERY_PATTERN, (match) =>
      redactUriQuery(match),
    );
  }
}
