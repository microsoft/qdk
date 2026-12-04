// Copyright (c) Microsoft Corporation.
// Licensed under the MIT License.

import * as vscode from "vscode";
import { log } from "qsharp-lang";
import {
  azureRequest,
  AzureError,
  AzureUris,
  QuantumUris,
  ResponseTypes,
  storageRequest,
  StorageUris,
} from "./networkRequests";
import {
  getSubscriptionFromWorkspace,
  Job,
  WorkspaceConnection,
} from "./treeView";
import {
  shouldExcludeProvider,
  shouldExcludeTarget,
} from "./providerProperties";
import { getRandomGuid } from "../utils";
import { EventType, sendTelemetryEvent, UserFlowStatus } from "../telemetry";
import { getTenantIdAndToken, getTokenForWorkspace } from "./auth";
import {
  formatSafeError,
  redactUriQuery,
  summarizeJobs,
  summarizeWorkspace,
} from "./logRedaction";

function getQuantumOsRoot(): string {
  return (
    vscode.workspace
      .getConfiguration("Q#")
      .get<string>("azure.quantumOsRoot") ??
    "https://manage.quantum.microsoft.com"
  );
}

export async function getQuantumOsJobLink(
  workspace: WorkspaceConnection,
  jobId: string,
) {
  // Quantum OS job page format:
  // <quantumOsRoot>/jobs/<job-id>#<workspace-fragment>
  const fragment = await buildQuantumOsFragment(workspace);
  return `${getQuantumOsRoot()}/jobs/${jobId}#${fragment}`;
}

async function buildQuantumOsFragment(
  workspace: WorkspaceConnection,
): Promise<string> {
  const subscriptionId = getSubscriptionFromWorkspace(workspace);

  // The QuantumOS requires the offeringId to be present in the fragment for the link to work correctly.
  // For now, it's always just the first (only) provider in the list, but this may need to be updated if we allow multiple providers.
  const offeringId = workspace.providers[0]?.providerId;
  if (!offeringId) {
    throw Error(
      `No providers found for Workspace ${workspace.name}. Cannot determine QuantumOS link offeringId.`,
    );
  }

  // The tenantId is required for QuantumOS links. If this workspace was added with API key auth
  // then the tenantId may not be present, so derive it from the subscriptionId.
  const tenantId =
    workspace.tenantId || (await getTenantIdForSubscription(subscriptionId));

  return (
    `tenantId=${tenantId}` +
    `&subscriptionId=${subscriptionId}` +
    `&role=Researcher` +
    `&offeringId=${offeringId}` +
    `&workspaceId=${workspace.id}`
  );
}

export async function getWorkspacePortalLink(workspace: WorkspaceConnection) {
  const { isV2Workspace } = QuantumUris.parseEndpointUri(workspace.endpointUri);

  if (isV2Workspace) {
    // Quantum OS link format:
    // https://manage.quantum.microsoft.com/workspaces/<workspace-name>
    //   #tenantId=<tenant-id>&subscriptionId=<sub-id>&role=Researcher&offeringId=<provider-id>&workspaceId=<workspace-id>
    //
    // workspace.id starts with '/' (e.g. "/subscriptions/.../Workspaces/<name>"),
    // so it is appended directly to produce a clean path with literal slashes.
    const fragment = await buildQuantumOsFragment(workspace);
    return `${getQuantumOsRoot()}/workspaces/${workspace.name}#${fragment}`;
  }

  // Azure Portal link format:
  // https://portal.azure.com/#resource/subscriptions/<sub guid>/resourceGroups/<group>/providers/Microsoft.Quantum/Workspaces/<name>/overview
  return `https://portal.azure.com/#resource${workspace.id}/overview`;
}

export type EndEventProperties = {
  associationId: string;
  reason: string;
  flowStatus: UserFlowStatus;
};

/**
 * Discovers the tenant ID for an Azure subscription using an ARM
 * unauthenticated challenge. An unauthenticated request to the ARM
 * subscription endpoint always returns a 401 with a WWW-Authenticate header
 * containing the tenant ID, e.g.:
 *   Bearer authorization_uri="https://login.microsoftonline.com/<tenantId>", ...
 */
export async function getTenantIdForSubscription(
  subscriptionId: string,
): Promise<string> {
  log.debug(
    `Attempting to get the tenantId for subscription ${subscriptionId}`,
  );

  const url = `${AzureUris.mgmtEndpoint}/subscriptions/${subscriptionId}?api-version=${AzureUris.mgmtApiVersion}`;
  try {
    const response = await fetch(url);
    const wwwAuth = response.headers.get("WWW-Authenticate");
    if (!wwwAuth)
      throw Error(
        "Azure ARM subscriptions endpoint did not return the WWW-Authenticate header as expected.",
      );

    const match = wwwAuth.match(
      /authorization_uri="https:\/\/(?:login\.microsoftonline\.com|login\.windows\.net)\/([^"]+)"/,
    );
    const tenantId = match?.[1];
    if (!tenantId) {
      throw Error(
        `Failed to extract the tenantId from WWW-Authenticate header value: ${wwwAuth}`,
      );
    }
    return tenantId;
  } catch (e) {
    log.error(
      "Failed to discover tenant ID for subscription",
      subscriptionId,
      formatSafeError(e),
    );
    throw Error(
      `Unable to discover Entra tenant for subscription "${subscriptionId}"`,
      { cause: e },
    );
  }
}

export async function queryWorkspaces(): Promise<
  WorkspaceConnection | undefined
> {
  log.debug("Querying for account workspaces");

  // Show a quick-pick to ask if they want to connect via AzureAD or a connection string
  const choice = await vscode.window.showQuickPick(
    [
      { label: "Azure account", type: "aad" },
      { label: "Connection string", type: "connStr" },
    ],
    { canPickMany: false, title: "Select an authentication method" },
  );
  if (!choice?.type) return;

  const start = performance.now();
  const associationId = getRandomGuid();
  const endEventProperties: EndEventProperties = {
    associationId,
    reason: "",
    flowStatus: UserFlowStatus.Succeeded,
  };

  sendTelemetryEvent(EventType.QueryWorkspaceStart, { associationId }, {});
  try {
    switch (choice?.type) {
      case "connStr":
        endEventProperties.reason = "Queried via connection string";
        return await getWorkspaceWithConnectionString(endEventProperties);
      case "aad":
        endEventProperties.reason = "Queried via AzureAD";
        return await getWorkspaceWithAzureAD(endEventProperties);
      default:
        throw Error("Unexpected connection type");
    }
  } catch (e: unknown) {
    // Handle exceptions in Azure requests, etc.
    endEventProperties.reason = formatSafeError(e);
    endEventProperties.flowStatus = UserFlowStatus.Failed;
  } finally {
    sendTelemetryEvent(EventType.QueryWorkspaceEnd, endEventProperties, {
      timeToCompleteMs: performance.now() - start,
    });
  }
}

export function getPythonCodeForWorkspace(
  id: string,
  endpointUri: string,
  name: string,
) {
  // id starts with the pattern: "/subscriptions/<sub guid>/resourceGroups/<group>>/providers/Microsoft.Quantum/Workspaces/<name>"
  // endpointUri format: "https:/westus2.quantum.azure.com"

  // Regular expression to extract subscriptionId and resourceGroup from the id
  const idRegex =
    /\/subscriptions\/(?<subscriptionId>[^/]+)\/resourceGroups\/(?<resourceGroup>[^/]+)/;

  const idMatch = id.match(idRegex);

  const subscriptionId = idMatch?.groups?.subscriptionId;
  const resourceGroup = idMatch?.groups?.resourceGroup;
  const { location } = QuantumUris.parseEndpointUri(endpointUri);

  // TODO: Mention how to fetch/use connection strings

  const pythonCode = `# If developing locally, on first run this will open a browser to authenticate the
# connection with Azure. In remote scenarios, such as SSH or Codespaces, it may
# be necessary to install the Azure CLI and run 'az login --use-device-code' to
# authenticate. For unattended scenarios, such as batch jobs, a service principal
# should be configured and used for authentication. For more information, see
# https://learn.microsoft.com/en-us/azure/developer/python/sdk/authentication-overview

from qdk.azure import Workspace

# If using an access key, replace the below with: Workspace.from_connection_string(connection_string)
# Or set the "AZURE_QUANTUM_CONNECTION_STRING" environment variable and just use: Workspace()
# See https://learn.microsoft.com/en-us/azure/quantum/how-to-connect-workspace for more details.

workspace = Workspace(
    subscription_id = "${subscriptionId || "MY_SUBSCRIPTION_ID"}",
    resource_group = "${resourceGroup || "MY_RESOURCE_GROUP"}",
    name = "${name || "MY_WORKSPACE_NAME"}",
    location = "${location || "MY_WORKSPACE_LOCATION"}",
)
`;

  return pythonCode;
}

/**
 * Parses a connection string into a WorkspaceConnection, or returns undefined
 * if any required fields are missing.
 * Does not validate the connection against the service — call
 * getTokenForWorkspace / azureRequest to validate.
 *
 * Required fields: SubscriptionId, ResourceGroupName, WorkspaceName, QuantumEndpoint
 * Authentication: at least one of ApiKey or TenantId must be present, otherwise
 * this returns undefined.
 *   - ApiKey:   if present, API key authentication is used; otherwise Entra ID
 *               (AAD) authentication is used and VS Code will prompt the user to
 *               sign in interactively if not already authenticated.
 *   - TenantId: scopes Entra ID auth and is used for portal deep links. When an
 *               ApiKey is supplied the TenantId may be omitted; in that case it
 *               is left blank here and lazily derived from the SubscriptionId
 *               only when a portal deep link is built (see buildQuantumOsFragment).
 *
 * API key format:
 *   SubscriptionId=<guid>;ResourceGroupName=<name>;WorkspaceName=<name>;ApiKey=<secret>;QuantumEndpoint=<https://...>
 *
 * Entra ID format:
 *   SubscriptionId=<guid>;ResourceGroupName=<name>;WorkspaceName=<name>;TenantId=<tenant-guid>;QuantumEndpoint=<https://...>
 */
export function parseConnectionString(
  connStr: string,
): WorkspaceConnection | undefined {
  const partsMap = new Map<string, string>();
  connStr.split(";").forEach((part) => {
    const eq = part.indexOf("=");
    if (eq === -1) return;
    const value = part.substring(eq + 1).trim();
    // Skip keys with empty values so that `partsMap.has(...)` reliably means
    // "present and non-empty" (e.g. "ApiKey=" should not count as an API key).
    if (!value) return;
    partsMap.set(part.substring(0, eq).trim().toLowerCase(), value);
  });

  // The core fields are always required. In addition, an authentication method
  // must be present: either an ApiKey or a TenantId (Entra ID). Auth uses the
  // ApiKey if present, otherwise Entra ID (see getTokenForWorkspace).
  const hasRequiredFields =
    partsMap.has("subscriptionid") &&
    partsMap.has("resourcegroupname") &&
    partsMap.has("workspacename") &&
    partsMap.has("quantumendpoint");

  if (!hasRequiredFields) {
    return undefined;
  }

  // At least one of ApiKey or TenantId must be specified
  if (!partsMap.has("apikey") && !partsMap.has("tenantid")) {
    return undefined;
  }

  // The endpoint may be prefixed with the workspace name. Remove it if so.
  const fixedEndpoint = stripWorkspaceFromEndpoint(
    partsMap.get("quantumendpoint")!,
    partsMap.get("workspacename")!,
  );

  const workspaceId =
    `/subscriptions/${partsMap.get("subscriptionid")}` +
    `/resourceGroups/${partsMap.get("resourcegroupname")}` +
    `/providers/Microsoft.Quantum/Workspaces/${partsMap.get("workspacename")}`;

  return {
    id: workspaceId,
    name: partsMap.get("workspacename")!,
    endpointUri: fixedEndpoint,
    tenantId: partsMap.get("tenantid") || "", // Blank when only an ApiKey is supplied; derived from the subscription id when a portal link is built
    apiKey: partsMap.get("apikey"),
    providers: [], // Providers and jobs will be populated by a following 'queryWorkspace' call
    jobs: [],
  };
}

async function getWorkspaceWithConnectionString(
  endEventProperties: EndEventProperties,
): Promise<WorkspaceConnection | undefined> {
  for (;;) {
    const connStr = await vscode.window.showInputBox({
      prompt: "Enter the connection string",
      placeHolder:
        "SubscriptionId=<guid>;ResourceGroupName=<name>;WorkspaceName=<name>;ApiKey=<secret>;QuantumEndpoint=<serviceUri> (or replace ApiKey with TenantId=<tenant-guid> for Entra ID auth)",
    });
    if (!connStr) {
      endEventProperties.reason = "no connection string entered";
      endEventProperties.flowStatus = UserFlowStatus.Aborted;
      return;
    }

    const workspace = parseConnectionString(connStr);
    if (!workspace) {
      const action = await vscode.window.showErrorMessage(
        "Invalid connection string. Please follow the placeholder format.",
        { modal: true },
        "Retry",
      );
      if (action === "Retry") {
        continue;
      } else {
        endEventProperties.reason = "invalid connection string entered";
        endEventProperties.flowStatus = UserFlowStatus.Aborted;
        return;
      }
    }

    try {
      await queryWorkspace(workspace);
      return workspace;
    } catch (e: any) {
      const errorText = e.message || "An unknown error occurred";
      const action = await vscode.window.showErrorMessage(
        errorText,
        { modal: true },
        "Retry",
      );
      if (action === "Retry") {
        continue;
      } else {
        const cause = e instanceof Error ? e.cause : undefined;
        const status =
          e instanceof AzureError
            ? e.status
            : cause instanceof AzureError
              ? cause.status
              : undefined;
        endEventProperties.reason = status
          ? `workspace query failed with status ${status}`
          : "workspace query failed";
        endEventProperties.flowStatus = UserFlowStatus.Aborted;
        return;
      }
    }
  }
}

async function chooseWorkspaceFromSubscription(
  subId: string,
  token: string,
  endEventProperties: EndEventProperties,
) {
  // *** Fetch the Quantum Workspaces in the subscription ***
  const workspaces: ResponseTypes.WorkspaceList = await azureRequest(
    AzureUris.workspaces(subId),
    token,
    endEventProperties.associationId,
  );
  log.trace(`Got ${workspaces.value.length} workspaces`);
  if (!workspaces.value.length) {
    log.info("No workspaces returned for the subscription");
    endEventProperties.reason = "no quantum workspaces in azure subscription";
    endEventProperties.flowStatus = UserFlowStatus.Aborted;
    vscode.window.showErrorMessage(
      "No Quantum Workspaces found in the Azure subscription",
    );
    return;
  }

  // id will be similar to: "/subscriptions/00000000-1111-2222-3333-444444444444/resourceGroups/quantumResourcegroup/providers/Microsoft.Quantum/Workspaces/quantumworkspace1"
  // endpointUri will be like: "https://quantumworkspace1.westus.quantum.azure.com" (but first segment should be removed)

  // Quick-pick if more than one
  let workspace = workspaces.value[0];
  if (workspaces.value.length > 1) {
    const pickItems = workspaces.value.map((worksp) => ({
      label: worksp.name,
      detail: worksp.id,
      selection: worksp,
    }));
    const choice = await vscode.window.showQuickPick(pickItems, {
      title: "Select a workspace",
    });
    if (!choice) {
      endEventProperties.reason = "aborted workspace selection";
      endEventProperties.flowStatus = UserFlowStatus.Aborted;
      return;
    }
    workspace = choice.selection;
  }
  return workspace;
}

async function chooseSubscriptionFromTenant(
  tenantToken: string,
  endEventProperties: EndEventProperties,
) {
  const subs: ResponseTypes.SubscriptionList = await azureRequest(
    AzureUris.subscriptions(),
    tenantToken,
    endEventProperties.associationId,
  );
  log.trace(`Got ${subs?.value?.length ?? 0} subscriptions`);
  if (!subs?.value?.length) {
    log.info("No subscriptions returned for the AAD account and tenant");
    vscode.window.showErrorMessage(
      "No Azure subscriptions found for the account and tenant",
    );
    endEventProperties.reason = "no subscriptions found";
    endEventProperties.flowStatus = UserFlowStatus.Failed;
    return;
  }

  // Quick-pick if more than one
  let subId = subs.value[0].subscriptionId;
  if (subs.value.length > 1) {
    const pickItems = subs.value.map((sub) => ({
      label: sub.displayName,
      detail: sub.subscriptionId,
    }));
    const choice = await vscode.window.showQuickPick(pickItems, {
      title: "Select a subscription",
    });
    if (!choice) {
      // User probably cancelled
      endEventProperties.reason = "aborted subscription choice";
      endEventProperties.flowStatus = UserFlowStatus.Aborted;
      return;
    }
    subId = choice.detail;
  }
  return subId;
}

async function getWorkspaceWithAzureAD(
  endEventProperties: EndEventProperties,
): Promise<WorkspaceConnection | undefined> {
  // *** Authenticate and retrieve tenants the user has Azure resources for ***
  const tenantAuth = await getTenantIdAndToken(endEventProperties);
  if (!tenantAuth) return;

  const subscriptionId = await chooseSubscriptionFromTenant(
    tenantAuth.tenantToken,
    endEventProperties,
  );
  if (!subscriptionId) return;

  const workspace = await chooseWorkspaceFromSubscription(
    subscriptionId,
    tenantAuth.tenantToken,
    endEventProperties,
  );
  if (!workspace) return;

  // Need to remove the first part of the endpoint
  const fixedEndpoint = stripWorkspaceFromEndpoint(
    workspace.properties.endpointUri,
    workspace.name,
  );

  const result: WorkspaceConnection = {
    id: workspace.id,
    name: workspace.name,
    endpointUri: fixedEndpoint,
    tenantId: tenantAuth.tenantId,
    providers: [], // Providers and jobs will be populated by a following 'queryWorkspace' call
    jobs: [],
  };
  if (log.getLogLevel() >= 5) {
    log.trace(
      `Workspace object: ${JSON.stringify(summarizeWorkspace(result), null, 2)}`,
    );
  }

  return result;
}

function stripWorkspaceFromEndpoint(
  endpointUri: string,
  workspaceName: string,
): string {
  // Sometimes the endpoint URI includes the workspace name as a subdomain, e.g. https://ws-devtools-prod.westus-v2.quantum.azure.com
  // whereas we want to remove it to get the base endpoint for the workspace.
  return endpointUri.replace(`https://${workspaceName}.`, "https://");
}

// Reference for existing queries in Python SDK and Azure schema:
// - https://github.com/microsoft/qdk-python/blob/main/azure-quantum/azure/quantum/_client/aio/operations/_operations.py
// - https://github.com/Azure/azure-rest-api-specs/blob/main/specification/quantum/data-plane/Microsoft.Quantum/preview/2022-09-12-preview/quantum.json
export async function queryWorkspace(workspace: WorkspaceConnection) {
  try {
    const start = performance.now();
    const token = await getTokenForWorkspace(workspace);

    const associationId = getRandomGuid();
    sendTelemetryEvent(EventType.QueryWorkspaceStart, { associationId }, {});

    const quantumUris = new QuantumUris(workspace.endpointUri, workspace.id);

    const providerStatus: ResponseTypes.ProviderStatusList = await azureRequest(
      quantumUris.providerStatus(),
      token,
      associationId,
    );
    log.trace(`Got ${providerStatus.value.length} providers`);

    // Update the providers with the target list
    workspace.providers = providerStatus.value.map((provider) => {
      return {
        providerId: provider.id,
        currentAvailability: provider.currentAvailability,
        targets: provider.targets
          .map((target) => ({ ...target, providerId: provider.id }))
          .filter((target) => !shouldExcludeTarget(target.id)),
      };
    });

    workspace.providers = workspace.providers.filter(
      (provider) => !shouldExcludeProvider(provider.providerId),
    );

    log.debug("Fetching the jobs for the workspace");
    const jobs: ResponseTypes.JobList = await azureRequest(
      quantumUris.jobs(),
      token,
      associationId,
    );
    log.debug(`Query returned ${jobs.value.length} jobs`);

    if (log.getLogLevel() >= 5) {
      log.trace(
        `Got jobs: ${JSON.stringify(summarizeJobs(jobs.value), null, 2)}`,
      );
    }

    if (jobs.value.length === 0) {
      sendTelemetryEvent(
        EventType.QueryWorkspaceEnd,
        {
          associationId,
          reason: "no jobs returned",
          flowStatus: UserFlowStatus.Aborted,
        },
        { timeToCompleteMs: performance.now() - start },
      );
      return;
    }

    // Sort by creation time from newest to oldest
    workspace.jobs = jobs.value
      .sort((a, b) => (a.creationTime < b.creationTime ? 1 : -1))
      .map(responseJobToJob);

    sendTelemetryEvent(
      EventType.QueryWorkspaceEnd,
      { associationId, flowStatus: UserFlowStatus.Succeeded },
      { timeToCompleteMs: performance.now() - start },
    );
  } catch (e: unknown) {
    log.debug("Workspace connection error", formatSafeError(e));
    // e.g. check for 401 (invalid key / no access), 403 (no access), 404 (invalid
    // workspace), failed network requests (invalid endpoint), or a failed/cancelled
    // interactive sign-in when authenticating via Entra ID (tenant id).
    const usingEntraId = !workspace.apiKey;
    const status = e instanceof AzureError ? e.status : undefined;
    const message = e instanceof Error ? e.message : undefined;

    // Default error text for unknown cause
    let errorText =
      `An unexpected error occurred querying workspace "${workspace.name}".` +
      (status ? ` Status: ${status}.` : "") +
      (message ? ` Message: ${message}` : "");

    if (status === 401 || status === 403) {
      errorText = usingEntraId
        ? `Authentication failed. The signed-in account does not appear to have access to workspace "${workspace.name}". Please verify the account has been granted access.`
        : "Authentication failed. Please check the ApiKey is valid and active.";
    } else if (status === 404) {
      errorText = "Workspace not found. Please check the connection settings.";
    } else if (message?.includes("Failed to fetch")) {
      errorText =
        "Request failed. Please check the connection settings and network connectivity.";
    }
    throw Error(errorText, { cause: e });
  }
}

// Drop properties we don't care to track and clean up the types.
function responseJobToJob(job: ResponseTypes.Job): Job {
  return {
    id: job.id,
    name: job.name,
    target: job.target,
    status: job.status,
    outputDataUri: job.outputDataUri,
    count: numberOrUndefined(job.inputParams.count),
    shots: numberOrUndefined(job.inputParams.shots),
    creationTime: job.creationTime,
    beginExecutionTime: job.beginExecutionTime,
    endExecutionTime: job.endExecutionTime,
    cancellationTime: job.cancellationTime,
    costEstimate: job.costEstimate,
    errorData: job.errorData,
  };
}

function numberOrUndefined(i: unknown): number | undefined {
  if (typeof i === "string") {
    const c = parseInt(i);
    return isNaN(c) ? undefined : c;
  } else if (typeof i === "number") {
    return i;
  }
  return undefined;
}

export async function getJobFiles(
  containerName: string,
  blobName: string,
  token: string,
  quantumUris: QuantumUris,
): Promise<string> {
  const start = performance.now();
  const associationId = getRandomGuid();
  log.debug(`Fetching job file from ${containerName}/${blobName}`);
  sendTelemetryEvent(EventType.GetJobFilesStart, { associationId }, {});

  const body = JSON.stringify({ containerName, blobName });
  const sasResponse: ResponseTypes.SasUri = await azureRequest(
    quantumUris.sasUri(),
    token,
    associationId,
    "POST",
    body,
  );
  const sasUri = decodeURI(sasResponse.sasUri);
  log.trace(`Got SAS URI: ${redactUriQuery(sasUri)}`);

  const file = await storageRequest(
    sasUri,
    "GET",
    token,
    quantumUris.storageProxy(),
  );

  if (!file) {
    sendTelemetryEvent(
      EventType.GetJobFilesEnd,
      {
        associationId,
        reason: "no files returned",
        flowStatus: UserFlowStatus.Aborted,
      },
      { timeToCompleteMs: performance.now() - start },
    );
    throw new Error("Storage service did not return a file.");
  }

  const blob = await file.text();
  sendTelemetryEvent(
    EventType.GetJobFilesEnd,
    { associationId, flowStatus: UserFlowStatus.Succeeded },
    { timeToCompleteMs: performance.now() - start },
  );
  return blob;
}

type JobContext = {
  jobId: string;
  storageUris: StorageUris;
  quantumUris: QuantumUris;
  token: string;
};

export async function submitJob(
  workspace: WorkspaceConnection,
  associationId: string,
  qir: string,
  providerId: string,
  target: string,
  jobName: string,
  numberOfShots: number,
  additionalJobParams?: Record<string, unknown>,
): Promise<JobContext> {
  const quantumUris = new QuantumUris(workspace.endpointUri, workspace.id);
  const token = await getTokenForWorkspace(workspace);
  const jobId = getRandomGuid();

  const storageUris = await getStorageContainer(
    jobId,
    quantumUris,
    token,
    associationId,
  );

  await uploadBlob(
    storageUris,
    quantumUris,
    token,
    "inputData",
    qir,
    "text/plain",
    associationId,
  );

  await putJobData(
    quantumUris,
    storageUris,
    jobId,
    jobName,
    associationId,
    token,
    providerId,
    target,
    numberOfShots,
    additionalJobParams,
  );

  vscode.window.showInformationMessage(`Job ${jobName} submitted`);

  return { jobId, storageUris, quantumUris, token };
}

export async function deleteJobRequest(
  workspace: WorkspaceConnection,
  token: string,
  jobId: string,
): Promise<void> {
  const quantumUris = new QuantumUris(workspace.endpointUri, workspace.id);

  const deleteJobUri = quantumUris.jobs(jobId);

  await azureRequest(
    deleteJobUri,
    token,
    undefined,
    "DELETE",
    undefined,
    false,
  );
}

export async function cancelPendingJob(
  workspace: WorkspaceConnection,
  token: string,
  jobId: string,
): Promise<void> {
  const quantumUris = new QuantumUris(workspace.endpointUri, workspace.id);

  const cancelJobUri = quantumUris.cancelJobUri(jobId);

  await azureRequest(cancelJobUri, token, undefined, "POST", undefined, false);
}

async function putJobData(
  quantumUris: QuantumUris,
  storageUris: StorageUris,
  jobId: string,
  jobName: string,
  associationId: string,
  token: string,
  providerId: string,
  target: string,
  numberOfShots: number,
  additionalJobParams?: Record<string, unknown>,
) {
  const putJobUri = quantumUris.jobs(jobId);

  const payload = {
    id: jobId,
    name: jobName,
    providerId,
    target,
    itemType: "Job",
    containerUri: storageUris.containerWithSasToken(),
    inputDataUri: storageUris.blob("inputData"),
    inputDataFormat: "qir.v1",
    outputDataFormat: "microsoft.quantum-results.v2",
    inputParams: {
      ...additionalJobParams,
      entryPoint: "ENTRYPOINT__main",
      arguments: [],
      shots: numberOfShots,
    },
  };
  await azureRequest(
    putJobUri,
    token,
    associationId,
    "PUT",
    JSON.stringify(payload),
  );
}

async function getStorageContainer(
  containerName: string,
  quantumUris: QuantumUris,
  token: string,
  associationId: string,
): Promise<StorageUris> {
  // Get a sasUri for the container, container is created by the service if it doesn't exist
  const body = JSON.stringify({ containerName });
  const sasResponse = await azureRequest(
    quantumUris.sasUri(),
    token,
    associationId,
    "POST",
    body,
  );

  const storageUris = new StorageUris(
    decodeURI(sasResponse.sasUri),
    containerName,
  );

  return storageUris;
}

export async function uploadBlob(
  storageUris: StorageUris,
  quantumUris: QuantumUris,
  token: string,
  blobName: string,
  content: string,
  contentType: string,
  associationId: string,
) {
  await storageRequest(
    storageUris.blobWithSasToken(blobName),
    "PUT",
    token,
    quantumUris.storageProxy(),
    [
      ["x-ms-blob-type", "BlockBlob"],
      ["Content-Type", contentType],
    ],
    content,
    associationId,
  );
}
