// Copyright (c) Microsoft Corporation.
// Licensed under the MIT License.

import {
  qdkBrandTokens,
  qdkSemanticColors,
  type QdkBrandToken,
  type QdkThemeName,
} from "../../source/npm/qsharp/ux/tokens.generated.js";
import type { CompDefinition, CompRenderProps } from "./types.js";

function relativeLuminance(hex: string): number {
  const h = hex.replace(/^#/, "");
  const [r, g, b] = [0, 2, 4].map((offset) => {
    const s = parseInt(h.slice(offset, offset + 2), 16) / 255;
    return s <= 0.03928 ? s / 12.92 : ((s + 0.055) / 1.055) ** 2.4;
  });
  return 0.2126 * r + 0.7152 * g + 0.0722 * b;
}

function contrastRatio(a: string, b: string): string {
  const la = relativeLuminance(a);
  const lb = relativeLuminance(b);
  const [hi, lo] = la > lb ? [la, lb] : [lb, la];
  return `${((hi + 0.05) / (lo + 0.05)).toFixed(1)}:1`;
}

const GROUPS: ReadonlyArray<{
  readonly id: QdkBrandToken["group"];
  readonly title: string;
}> = [
  { id: "core", title: "Core Shades" },
  { id: "neutral", title: "Neutral Shades" },
  { id: "extended", title: "Extended Accent Shades" },
];

function PaletteComp({ theme, host }: CompRenderProps) {
  const entries = Object.entries(qdkBrandTokens) as Array<
    [string, QdkBrandToken]
  >;
  const sem = qdkSemanticColors[theme as QdkThemeName];

  const pairings: ReadonlyArray<{
    readonly label: string;
    readonly fgVar: string;
    readonly bgVar: string;
    readonly fgHex: string;
    readonly bgHex: string;
  }> = [
    {
      label: "Primary Text on Surface",
      fgVar: "var(--qdk-text-primary)",
      bgVar: "var(--qdk-surface-primary)",
      fgHex: sem["text.primary"],
      bgHex: sem["surface.primary"],
    },
    {
      label: "Secondary Text on Surface",
      fgVar: "var(--qdk-text-secondary)",
      bgVar: "var(--qdk-surface-primary)",
      fgHex: sem["text.secondary"],
      bgHex: sem["surface.primary"],
    },
    {
      label: "Accent Text on Surface",
      fgVar: "var(--qdk-text-accent)",
      bgVar: "var(--qdk-surface-primary)",
      fgHex: sem["text.accent"],
      bgHex: sem["surface.primary"],
    },
    {
      label: "Primary Action",
      fgVar: "var(--qdk-accent-primary-foreground)",
      bgVar: "var(--qdk-accent-primary)",
      fgHex: sem["accent.primary-foreground"],
      bgHex: sem["accent.primary"],
    },
    {
      label: "Secondary Action / Gate",
      fgVar: "var(--qdk-accent-secondary-foreground)",
      bgVar: "var(--qdk-accent-secondary)",
      fgHex: sem["accent.secondary-foreground"],
      bgHex: sem["accent.secondary"],
    },
  ];

  return (
    <div class="qdk-comp-page">
      <header class="qdk-comp-header">
        <div>
          <h1 class="qdk-comp-title">QDK Brand 2026 — Design Language</h1>
          <p class="qdk-comp-subtitle">
            Theme: <code>{theme}</code> · Host shell: <code>{host}</code>
          </p>
        </div>
        <div class="qdk-comp-badges">
          <span class="qdk-badge qdk-badge-primary">Primary</span>
          <span class="qdk-badge qdk-badge-secondary">Gate</span>
          <span class="qdk-badge qdk-badge-active">Active</span>
          <span class="qdk-badge qdk-badge-pulse">Pulse</span>
        </div>
      </header>

      <section class="qdk-comp-section">
        <h2>Semantic Pairings &amp; Contrast</h2>
        <div class="qdk-pairing-grid">
          {pairings.map((pair) => (
            <div
              key={pair.label}
              class="qdk-pairing-card"
              style={{ color: pair.fgVar, backgroundColor: pair.bgVar }}
            >
              <span class="qdk-pairing-label">{pair.label}</span>
              <span class="qdk-pairing-ratio">
                {contrastRatio(pair.fgHex, pair.bgHex)}
              </span>
            </div>
          ))}
        </div>
      </section>

      {GROUPS.map((group) => (
        <section key={group.id} class="qdk-comp-section">
          <h2>{group.title}</h2>
          <div class="qdk-swatch-grid">
            {entries
              .filter(([, tok]) => tok.group === group.id)
              .map(([name, tok]) => (
                <div key={name} class="qdk-swatch-card">
                  <div
                    class="qdk-swatch-chip"
                    style={{ backgroundColor: `var(${tok.cssVar})` }}
                  />
                  <div class="qdk-swatch-meta">
                    <div class="qdk-swatch-name">{name}</div>
                    <div class="qdk-swatch-hex">{tok.hex.toUpperCase()}</div>
                    <code class="qdk-swatch-var">{tok.cssVar}</code>
                  </div>
                </div>
              ))}
          </div>
        </section>
      ))}
    </div>
  );
}

export const paletteComp: CompDefinition = {
  id: "palette",
  title: "QDK Brand 2026 Palette & Semantics",
  description:
    "Live swatches, semantic surface/text pairings, and WCAG contrast ratios rendered from compiled DTCG tokens.",
  viewport: { width: 1120, height: 960 },
  render: (props) => <PaletteComp {...props} />,
};
