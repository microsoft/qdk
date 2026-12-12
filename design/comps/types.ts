// Copyright (c) Microsoft Corporation.
// Licensed under the MIT License.

import type { ComponentChildren } from "preact";
import type { QdkThemeName } from "../../source/npm/qsharp/ux/tokens.generated.js";

export type CompHostShell = "standalone" | "vscode" | "jupyter";

export interface CompRenderProps {
  readonly theme: QdkThemeName;
  readonly host: CompHostShell;
}

export interface CompDefinition {
  readonly id: string;
  readonly title: string;
  readonly description: string;
  readonly viewport?: { readonly width: number; readonly height: number };
  readonly render: (props: CompRenderProps) => ComponentChildren;
}
