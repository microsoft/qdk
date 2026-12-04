// Copyright (c) Microsoft Corporation.
// Licensed under the MIT License.

const QUANTUM_ENDPOINT_HOST_SUFFIX = ".quantum.azure.com";
const DNS_LABEL_PATTERN = /^[a-z0-9](?:[a-z0-9-]{0,61}[a-z0-9])?$/;
const MAX_HOSTNAME_LENGTH = 253;

export const INVALID_QUANTUM_ENDPOINT_MESSAGE =
  "The workspace endpoint URI is not valid. It must be an HTTPS URL under *.quantum.azure.com.";

/**
 * Validates that an Azure Quantum workspace endpoint URI is an HTTPS origin
 * pointing to a valid subdomain under `.quantum.azure.com` with no credentials,
 * non-default port, extra path segments, query string, or fragment.
 */
export function isValidQuantumEndpointUri(endpointUri: string): boolean {
  if (
    typeof endpointUri !== "string" ||
    !endpointUri ||
    !/^https:\/\/[^/]/i.test(endpointUri) ||
    /\s/.test(endpointUri) ||
    endpointUri.includes("@") ||
    endpointUri.includes("\\")
  ) {
    return false;
  }

  let endpointUrl: URL;
  try {
    endpointUrl = new URL(endpointUri);
  } catch {
    return false;
  }

  // Require a root HTTPS origin with no credentials, non-443 port, path, query, or hash.
  // Checking `href === origin + "/"` also rejects empty trailing `?` or `#`.
  if (
    endpointUrl.protocol !== "https:" ||
    endpointUrl.username !== "" ||
    endpointUrl.password !== "" ||
    endpointUrl.port !== "" ||
    endpointUrl.pathname !== "/" ||
    endpointUrl.search !== "" ||
    endpointUrl.hash !== "" ||
    endpointUrl.href !== `${endpointUrl.origin}/`
  ) {
    return false;
  }

  const { hostname } = endpointUrl;
  if (
    hostname.length > MAX_HOSTNAME_LENGTH ||
    !hostname.endsWith(QUANTUM_ENDPOINT_HOST_SUFFIX)
  ) {
    return false;
  }

  const subdomain = hostname.slice(0, -QUANTUM_ENDPOINT_HOST_SUFFIX.length);
  if (!subdomain) {
    return false;
  }

  return subdomain.split(".").every((label) => DNS_LABEL_PATTERN.test(label));
}

/**
 * Removes a leading `<workspaceName>.` subdomain from a valid Azure Quantum
 * endpoint URI and normalizes it to a canonical origin without a trailing slash.
 * Invalid endpoint URIs are returned unchanged so callers can reject them.
 */
export function stripWorkspaceFromEndpoint(
  endpointUri: string,
  workspaceName: string,
): string {
  // Sometimes the endpoint URI includes the workspace name as a subdomain, e.g.
  // https://ws-devtools-prod.westus-v2.quantum.azure.com
  // whereas we want to remove it to get the base endpoint for the workspace.
  if (!isValidQuantumEndpointUri(endpointUri)) {
    return endpointUri;
  }

  const endpointUrl = new URL(endpointUri);
  const normalizedWorkspaceName = workspaceName.trim().toLowerCase();
  const workspacePrefix = `${normalizedWorkspaceName}.`;

  if (
    normalizedWorkspaceName &&
    !normalizedWorkspaceName.includes(".") &&
    endpointUrl.hostname.startsWith(workspacePrefix)
  ) {
    const strippedHost = endpointUrl.hostname.slice(workspacePrefix.length);
    const strippedEndpoint = `https://${strippedHost}`;
    if (isValidQuantumEndpointUri(strippedEndpoint)) {
      return strippedEndpoint;
    }
  }

  return endpointUrl.origin;
}
