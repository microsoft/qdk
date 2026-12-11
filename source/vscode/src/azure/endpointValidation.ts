// Copyright (c) Microsoft Corporation.
// Licensed under the MIT License.

const QUANTUM_HOST_SUFFIX = ".quantum.azure.com";

export const INVALID_QUANTUM_ENDPOINT_MESSAGE =
  "The workspace endpoint URI is not valid. It must be an HTTPS URL under *.quantum.azure.com.";

/**
 * Validates that an endpoint URI is a root HTTPS origin under `*.quantum.azure.com`
 * with no credentials, non-443 port, path, query, or fragment.
 */
export function isValidQuantumEndpointUri(endpointUri: string): boolean {
  if (typeof endpointUri !== "string") {
    return false;
  }

  let url: URL;
  try {
    url = new URL(endpointUri);
  } catch {
    return false;
  }

  if (
    url.protocol !== "https:" ||
    url.username !== "" ||
    url.password !== "" ||
    url.port !== "" ||
    url.href !== `${url.origin}/` ||
    !url.hostname.endsWith(QUANTUM_HOST_SUFFIX)
  ) {
    return false;
  }

  const subdomain = url.hostname.slice(0, -QUANTUM_HOST_SUFFIX.length);
  return subdomain.length > 0 && subdomain.split(".").every(Boolean);
}

/**
 * Strips a leading `<workspaceName>.` subdomain from a valid Azure Quantum
 * endpoint URI and normalizes it to its canonical origin (no trailing slash).
 * Invalid URIs are returned unchanged so callers reject them.
 */
export function stripWorkspaceFromEndpoint(
  endpointUri: string,
  workspaceName: string,
): string {
  if (!isValidQuantumEndpointUri(endpointUri)) {
    return endpointUri;
  }

  const { hostname, origin } = new URL(endpointUri);
  const name = workspaceName.trim().toLowerCase();
  const prefix = `${name}.`;
  if (name && !name.includes(".") && hostname.startsWith(prefix)) {
    const stripped = `https://${hostname.slice(prefix.length)}`;
    if (isValidQuantumEndpointUri(stripped)) {
      return stripped;
    }
  }

  return origin;
}
