// Copyright (c) Microsoft Corporation.
// Licensed under the MIT License.

export interface CircuitEditorWebviewResources {
  cspSource: string;
  githubCss: string;
  katexCss: string;
  webviewCss: string;
  scriptUri: string;
}

export interface BlochWebviewResources {
  cspSource: string;
  githubCss: string;
  katexCss: string;
  blochCss: string;
  blochJs: string;
}

export interface ScopedWebviewOptions<TUri> {
  enableScripts: boolean;
  localResourceRoots: TUri[];
}

export interface BlochWebviewPanelOptions<
  TUri,
> extends ScopedWebviewOptions<TUri> {
  enableFindWidget: boolean;
  retainContextWhenHidden: boolean;
}

export function getCircuitEditorWebviewOptions<TUri>(
  outRoot: TUri,
): ScopedWebviewOptions<TUri> {
  return {
    enableScripts: true,
    localResourceRoots: [outRoot],
  };
}

export function getCircuitEditorWebviewHtml({
  cspSource,
  githubCss,
  katexCss,
  webviewCss,
  scriptUri,
}: CircuitEditorWebviewResources): string {
  return `
      <!DOCTYPE html>
      <html lang="en">
        <head>
          <meta charset="UTF-8">
          <meta http-equiv="Content-Security-Policy"
            content="default-src 'none'; img-src ${cspSource}; style-src ${cspSource} 'unsafe-inline'; font-src ${cspSource}; script-src ${cspSource}; worker-src blob:;" />
          <meta name="viewport" content="width=device-width, initial-scale=1.0">
          <title>Q#</title>
          <link rel="stylesheet" href="${githubCss}" />
          <link rel="stylesheet" href="${katexCss}" />
          <link rel="stylesheet" href="${webviewCss}" />
          <script src="${scriptUri}"></script>
        </head>
        <body>
        </body>
      </html>`;
}

export function getBlochWebviewOptions<TUri>(
  outRoot: TUri,
): ScopedWebviewOptions<TUri> {
  return {
    enableScripts: true,
    localResourceRoots: [outRoot],
  };
}

export function getBlochWebviewPanelOptions<TUri>(
  outRoot: TUri,
): BlochWebviewPanelOptions<TUri> {
  return {
    ...getBlochWebviewOptions(outRoot),
    enableFindWidget: true,
    retainContextWhenHidden: true,
  };
}

export function getBlochWebviewHtml({
  cspSource,
  githubCss,
  katexCss,
  blochCss,
  blochJs,
}: BlochWebviewResources): string {
  return /*html*/ `
  <!DOCTYPE html>
  <html lang="en">
    <head>
      <meta charset="UTF-8">
      <meta http-equiv="Content-Security-Policy"
        content="default-src 'none'; img-src ${cspSource}; style-src ${cspSource} 'unsafe-inline'; font-src ${cspSource}; script-src ${cspSource};" />
      <meta name="viewport" content="width=device-width, initial-scale=1.0">
      <title>Bloch Sphere</title>
      <link rel="stylesheet" href="${githubCss}" />
      <link rel="stylesheet" href="${katexCss}" />
      <link rel="stylesheet" href="${blochCss}" />
      <script src="${blochJs}"></script>
    </head>
    <body>
    </body>
  </html>
`;
}
