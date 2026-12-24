// Copyright (c) Microsoft Corporation.
// Licensed under the MIT License.

import { render } from "preact";
import { useEffect, useState } from "preact/hooks";
import "../../source/npm/qsharp/ux/qdk-theme.css";
import "./harness.css";
import { paletteComp } from "./palette.comp.js";
import type { CompDefinition, CompHostShell } from "./types.js";
import type { QdkThemeName } from "../../source/npm/qsharp/ux/tokens.generated.js";

export const COMPS: ReadonlyArray<CompDefinition> = [paletteComp];

const THEMES: ReadonlyArray<QdkThemeName> = [
  "light",
  "dark",
  "high-contrast-light",
  "high-contrast-dark",
];

const HOSTS: ReadonlyArray<CompHostShell> = ["standalone", "vscode", "jupyter"];

function applyHostThemeAttributes(theme: QdkThemeName, host: CompHostShell) {
  const body = document.body;
  body.removeAttribute("data-theme");
  body.removeAttribute("data-vscode-theme-kind");
  body.removeAttribute("data-jp-theme-light");
  body.style.removeProperty("--vscode-editor-background");
  body.style.removeProperty("--vscode-editor-foreground");
  body.style.removeProperty("--jp-layout-color0");
  body.style.removeProperty("--jp-widgets-color");

  const isDark = theme === "dark" || theme === "high-contrast-dark";
  if (host === "vscode") {
    const kind =
      theme === "high-contrast-light"
        ? "vscode-high-contrast-light"
        : theme === "high-contrast-dark"
          ? "vscode-high-contrast"
          : isDark
            ? "vscode-dark"
            : "vscode-light";
    body.setAttribute("data-vscode-theme-kind", kind);
    body.style.setProperty(
      "--vscode-editor-background",
      isDark ? "#1f1f1f" : "#ffffff",
    );
    body.style.setProperty(
      "--vscode-editor-foreground",
      isDark ? "#ffffff" : "#091f2c",
    );
  } else if (host === "jupyter") {
    body.setAttribute("data-jp-theme-light", isDark ? "false" : "true");
    body.style.setProperty(
      "--jp-layout-color0",
      isDark ? "#1f1f1f" : "#ffffff",
    );
    body.style.setProperty(
      "--jp-widgets-color",
      isDark ? "#ffffff" : "#091f2c",
    );
  } else {
    body.setAttribute("data-theme", theme);
    body.style.setProperty(
      "--vscode-editor-background",
      isDark ? "#1f1f1f" : "#ffffff",
    );
  }
}

function App() {
  const params = new URLSearchParams(window.location.search);
  const renderMode = params.get("render") === "1";
  const initialComp =
    COMPS.find((c) => c.id === params.get("comp"))?.id ?? COMPS[0].id;
  const initialTheme = THEMES.includes(params.get("theme") as QdkThemeName)
    ? (params.get("theme") as QdkThemeName)
    : "light";
  const initialHost = HOSTS.includes(params.get("host") as CompHostShell)
    ? (params.get("host") as CompHostShell)
    : "standalone";

  const [compId, setCompId] = useState(initialComp);
  const [theme, setTheme] = useState<QdkThemeName>(initialTheme);
  const [host, setHost] = useState<CompHostShell>(initialHost);

  useEffect(() => {
    applyHostThemeAttributes(theme, host);
  }, [theme, host]);

  const activeComp = COMPS.find((c) => c.id === compId) ?? COMPS[0];

  return (
    <div>
      {!renderMode && (
        <nav class="qdk-harness-toolbar" aria-label="Comp preview controls">
          <label>
            Comp
            <select
              value={compId}
              onChange={(e) => setCompId((e.target as HTMLSelectElement).value)}
            >
              {COMPS.map((c) => (
                <option key={c.id} value={c.id}>
                  {c.title}
                </option>
              ))}
            </select>
          </label>
          <label>
            Theme
            <select
              value={theme}
              onChange={(e) =>
                setTheme((e.target as HTMLSelectElement).value as QdkThemeName)
              }
            >
              {THEMES.map((t) => (
                <option key={t} value={t}>
                  {t}
                </option>
              ))}
            </select>
          </label>
          <label>
            Host
            <select
              value={host}
              onChange={(e) =>
                setHost((e.target as HTMLSelectElement).value as CompHostShell)
              }
            >
              {HOSTS.map((h) => (
                <option key={h} value={h}>
                  {h}
                </option>
              ))}
            </select>
          </label>
        </nav>
      )}
      <main data-comp-ready={activeComp.id}>
        {activeComp.render({ theme, host })}
      </main>
    </div>
  );
}

const root = document.getElementById("root");
if (root) {
  render(<App />, root);
}
