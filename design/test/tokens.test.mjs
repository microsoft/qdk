// Copyright (c) Microsoft Corporation.
// Licensed under the MIT License.

// @ts-check

import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { test } from "node:test";
import {
  OUT_CSS_PATH,
  OUT_TS_PATH,
  compileCss,
  compileTs,
  formatGenerated,
  loadAllThemes,
  resolveAliases,
} from "../scripts/tokens.mjs";

/**
 * Compute WCAG 2.1 relative luminance for a 6-digit hex color.
 * @param {string} hex
 */
function relativeLuminance(hex) {
  const h = hex.replace(/^#/, "");
  const [r, g, b] = [0, 2, 4].map((offset) => {
    const s = parseInt(h.slice(offset, offset + 2), 16) / 255;
    return s <= 0.03928 ? s / 12.92 : ((s + 0.055) / 1.055) ** 2.4;
  });
  return 0.2126 * r + 0.7152 * g + 0.0722 * b;
}

/**
 * Compute WCAG 2.1 contrast ratio between two hex colors.
 * @param {string} a
 * @param {string} b
 */
function contrastRatio(a, b) {
  const la = relativeLuminance(a);
  const lb = relativeLuminance(b);
  const [hi, lo] = la > lb ? [la, lb] : [lb, la];
  return (hi + 0.05) / (lo + 0.05);
}

const themes = loadAllThemes();

test("all four resolver theme contexts load and validate", () => {
  assert.deepEqual(Object.keys(themes).sort(), [
    "dark",
    "high-contrast-dark",
    "high-contrast-light",
    "light",
  ]);
});

test("semantic text and accent pairings meet WCAG AA (>= 4.5:1) in every theme", () => {
  const pairs = [
    ["semantic.text.primary", "semantic.surface.primary"],
    ["semantic.text.secondary", "semantic.surface.primary"],
    ["semantic.text.accent", "semantic.surface.primary"],
    ["semantic.accent.primary-foreground", "semantic.accent.primary"],
    ["semantic.accent.secondary-foreground", "semantic.accent.secondary"],
  ];

  for (const [themeName, tokens] of Object.entries(themes)) {
    for (const [fgKey, bgKey] of pairs) {
      const fg = tokens.get(fgKey).resolvedValue.hex;
      const bg = tokens.get(bgKey).resolvedValue.hex;
      const ratio = contrastRatio(fg, bg);
      assert.ok(
        ratio >= 4.5,
        `${themeName}: ${fgKey} (${fg}) on ${bgKey} (${bg}) has contrast ${ratio.toFixed(2)}:1 (< 4.5:1)`,
      );
    }
  }
});

test("circular aliases are rejected", () => {
  const cyclic = new Map([
    [
      "a",
      {
        path: "a",
        $type: "color",
        $value: "{b}",
        $description: "",
        $extensions: {},
      },
    ],
    [
      "b",
      {
        path: "b",
        $type: "color",
        $value: "{a}",
        $description: "",
        $extensions: {},
      },
    ],
  ]);
  assert.throws(() => resolveAliases(cyclic), /Circular token alias/);
});

test("generated qdk-theme.css preserves every pre-existing --qdk-* variable", () => {
  const css = compileCss(themes);
  const requiredLegacyVars = [
    "--qdk-font-family",
    "--qdk-font-family-monospace",
    "--qdk-mid-gray",
    "--qdk-host-background",
    "--qdk-host-foreground",
    "--qdk-background-accent",
    "--qdk-foreground-muted",
    "--qdk-text-high-contrast",
    "--qdk-widget-outline",
    "--qdk-menu-fill",
    "--qdk-menu-fill-hover",
    "--qdk-menu-fill-selected",
    "--qdk-focus-border",
    "--qdk-description-foreground",
    "--qdk-shape-fill",
    "--qdk-shape-fill-selected",
    "--qdk-shape-stroke-selected",
    "--qdk-shape-stroke-hover",
    "--qdk-gate-generic",
    "--qdk-gate-pair",
    "--qdk-gate-measure",
    "--qdk-gate-reset",
    "--qdk-atom-fill",
    "--qdk-atom-trail",
    "--qdk-quiz-accent",
    "--qdk-quiz-accent-foreground",
    "--qdk-circuit-unitary-fill",
    "--qdk-circuit-unitary-text",
    "--qdk-circuit-unitary-hover",
    "--qdk-circuit-measure-fill",
    "--qdk-circuit-measure-text",
    "--qdk-circuit-measure-hover",
    "--qdk-circuit-ket-fill",
    "--qdk-circuit-ket-text",
    "--qdk-circuit-ket-hover",
    "--qdk-chord-node-lo",
    "--qdk-chord-node-mid",
    "--qdk-chord-node-hi",
    "--qdk-chord-edge-lo",
    "--qdk-chord-edge-mid",
    "--qdk-chord-edge-hi",
  ];
  for (const name of requiredLegacyVars) {
    assert.ok(css.includes(`${name}:`), `Missing legacy CSS variable ${name}`);
  }
});

test("generated CSS and TypeScript files on disk match compiler output", async () => {
  assert.equal(
    readFileSync(OUT_CSS_PATH, "utf8"),
    await formatGenerated(compileCss(themes), "css"),
  );
  assert.equal(
    readFileSync(OUT_TS_PATH, "utf8"),
    await formatGenerated(compileTs(themes), "typescript"),
  );
});
