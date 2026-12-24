// Copyright (c) Microsoft Corporation.
// Licensed under the MIT License.

// GENERATED FILE — DO NOT EDIT DIRECTLY.
// Source of truth: design/tokens/ (W3C DTCG 2025.10 + resolver.json).
// Regenerate with: npm run design:build

export type QdkThemeName =
  | "light"
  | "dark"
  | "high-contrast-light"
  | "high-contrast-dark";

export interface QdkBrandToken {
  readonly hex: string;
  readonly cssVar: string;
  readonly group: "core" | "neutral" | "extended";
  readonly description: string;
}

export const qdkBrandTokens = {
  "blue-black": {
    hex: "#091f2c",
    cssVar: "--qdk-brand-blue-black",
    group: "core",
    description:
      "Core shade: primary dark ink for light-theme labels, controls, and high-contrast text.",
  },
  "dark-teal": {
    hex: "#225b62",
    cssVar: "--qdk-brand-dark-teal",
    group: "core",
    description:
      "Core shade: primary brand teal for light-theme accents, strokes, and dark-theme filled surfaces.",
  },
  "deep-teal": {
    hex: "#297071",
    cssVar: "--qdk-brand-deep-teal",
    group: "core",
    description:
      "Core shade: mid-dark teal used for interactive hover states, dashed connectors, and container strokes.",
  },
  teal: {
    hex: "#49c5b1",
    cssVar: "--qdk-brand-teal",
    group: "core",
    description:
      "Core shade: signature QDK teal for primary gates, dark-theme strokes, and active highlights.",
  },
  "light-teal": {
    hex: "#b9dcd2",
    cssVar: "--qdk-brand-light-teal",
    group: "core",
    description:
      "Core shade: soft teal tint for secondary fills, subtle hover surfaces, and dark-theme secondary text.",
  },
  "grey-900": {
    hex: "#1f1f1f",
    cssVar: "--qdk-brand-grey-900",
    group: "neutral",
    description: "Neutral shade: dark-theme canvas background.",
  },
  "grey-700": {
    hex: "#454142",
    cssVar: "--qdk-brand-grey-700",
    group: "neutral",
    description:
      "Neutral shade: dark-theme structural borders, muted surfaces, and light-theme classical wires.",
  },
  "grey-500": {
    hex: "#858585",
    cssVar: "--qdk-brand-grey-500",
    group: "neutral",
    description:
      "Neutral shade: mid-neutral wire, control border, and subdued icon ink.",
  },
  "grey-300": {
    hex: "#d9d9d6",
    cssVar: "--qdk-brand-grey-300",
    group: "neutral",
    description:
      "Neutral shade: light-theme borders, passive routing paths, and dark-theme secondary labels.",
  },
  "off-white": {
    hex: "#f4f3f5",
    cssVar: "--qdk-brand-off-white",
    group: "neutral",
    description:
      "Neutral shade: light-theme secondary surface and subtle container fill.",
  },
  white: {
    hex: "#ffffff",
    cssVar: "--qdk-brand-white",
    group: "neutral",
    description:
      "Neutral shade: pure white for light-theme canvases and dark-theme primary foreground text.",
  },
  purple: {
    hex: "#6e48ac",
    cssVar: "--qdk-brand-purple",
    group: "extended",
    description:
      "Extended accent: deep purple for light-theme pulse highlights and distinct categorical series.",
  },
  "medium-purple": {
    hex: "#9568e0",
    cssVar: "--qdk-brand-medium-purple",
    group: "extended",
    description:
      "Extended accent: medium purple for dark-theme pulse highlights and categorical series.",
  },
  "light-purple": {
    hex: "#d59ed7",
    cssVar: "--qdk-brand-light-purple",
    group: "extended",
    description:
      "Extended accent: light purple for MZM markers and soft purple overlays.",
  },
  orange: {
    hex: "#ff5c39",
    cssVar: "--qdk-brand-orange",
    group: "extended",
    description:
      "Extended accent: high-salience orange for active measurements, T-pulses, and alert highlights.",
  },
  "light-orange": {
    hex: "#ffa28a",
    cssVar: "--qdk-brand-light-orange",
    group: "extended",
    description:
      "Extended accent: soft orange tint for secondary active indicators.",
  },
  blue: {
    hex: "#0078d3",
    cssVar: "--qdk-brand-blue",
    group: "extended",
    description:
      "Extended accent: informational blue for data series and secondary interactive accents.",
  },
  "medium-blue": {
    hex: "#4e9dd3",
    cssVar: "--qdk-brand-medium-blue",
    group: "extended",
    description:
      "Extended accent: medium blue for dark-theme informational accents and secondary series.",
  },
  "light-blue": {
    hex: "#8dc7e8",
    cssVar: "--qdk-brand-light-blue",
    group: "extended",
    description:
      "Extended accent: soft blue tint for supporting fills and dark-theme highlights.",
  },
  green: {
    hex: "#8de970",
    cssVar: "--qdk-brand-green",
    group: "extended",
    description:
      "Extended accent: bright green for positive visualization cues and categorical series.",
  },
  "light-green": {
    hex: "#d3eb8e",
    cssVar: "--qdk-brand-light-green",
    group: "extended",
    description:
      "Extended accent: soft green tint for secondary positive fills.",
  },
} as const satisfies Record<string, QdkBrandToken>;

export const qdkSemanticCssVars = {
  "surface.primary": "--qdk-surface-primary",
  "surface.secondary": "--qdk-surface-secondary",
  "surface.accent-subtle": "--qdk-surface-accent-subtle",
  "text.primary": "--qdk-text-primary",
  "text.secondary": "--qdk-text-secondary",
  "text.accent": "--qdk-text-accent",
  "text.inverse": "--qdk-text-inverse",
  "border.subtle": "--qdk-border-subtle",
  "border.strong": "--qdk-border-strong",
  "border.accent": "--qdk-border-accent",
  "border.focus": "--qdk-border-focus",
  "accent.primary": "--qdk-accent-primary",
  "accent.primary-hover": "--qdk-accent-primary-hover",
  "accent.primary-foreground": "--qdk-accent-primary-foreground",
  "accent.secondary": "--qdk-accent-secondary",
  "accent.secondary-foreground": "--qdk-accent-secondary-foreground",
  "status.active": "--qdk-status-active",
  "status.pulse": "--qdk-status-pulse",
  "status.info": "--qdk-status-info",
  "status.positive": "--qdk-status-positive",
} as const;

export const qdkSemanticColors = {
  light: {
    "surface.primary": "#ffffff",
    "surface.secondary": "#f4f3f5",
    "surface.accent-subtle": "#b9dcd2",
    "text.primary": "#091f2c",
    "text.secondary": "#454142",
    "text.accent": "#225b62",
    "text.inverse": "#ffffff",
    "border.subtle": "#d9d9d6",
    "border.strong": "#858585",
    "border.accent": "#297071",
    "border.focus": "#225b62",
    "accent.primary": "#225b62",
    "accent.primary-hover": "#297071",
    "accent.primary-foreground": "#ffffff",
    "accent.secondary": "#49c5b1",
    "accent.secondary-foreground": "#091f2c",
    "status.active": "#ff5c39",
    "status.pulse": "#6e48ac",
    "status.info": "#0078d3",
    "status.positive": "#8de970",
  },
  dark: {
    "surface.primary": "#1f1f1f",
    "surface.secondary": "#454142",
    "surface.accent-subtle": "#225b62",
    "text.primary": "#ffffff",
    "text.secondary": "#d9d9d6",
    "text.accent": "#49c5b1",
    "text.inverse": "#091f2c",
    "border.subtle": "#454142",
    "border.strong": "#858585",
    "border.accent": "#49c5b1",
    "border.focus": "#49c5b1",
    "accent.primary": "#49c5b1",
    "accent.primary-hover": "#b9dcd2",
    "accent.primary-foreground": "#091f2c",
    "accent.secondary": "#225b62",
    "accent.secondary-foreground": "#ffffff",
    "status.active": "#ff5c39",
    "status.pulse": "#9568e0",
    "status.info": "#8dc7e8",
    "status.positive": "#8de970",
  },
  "high-contrast-light": {
    "surface.primary": "#ffffff",
    "surface.secondary": "#f4f3f5",
    "surface.accent-subtle": "#b9dcd2",
    "text.primary": "#091f2c",
    "text.secondary": "#091f2c",
    "text.accent": "#225b62",
    "text.inverse": "#ffffff",
    "border.subtle": "#091f2c",
    "border.strong": "#091f2c",
    "border.accent": "#297071",
    "border.focus": "#225b62",
    "accent.primary": "#225b62",
    "accent.primary-hover": "#297071",
    "accent.primary-foreground": "#ffffff",
    "accent.secondary": "#49c5b1",
    "accent.secondary-foreground": "#091f2c",
    "status.active": "#ff5c39",
    "status.pulse": "#6e48ac",
    "status.info": "#0078d3",
    "status.positive": "#8de970",
  },
  "high-contrast-dark": {
    "surface.primary": "#1f1f1f",
    "surface.secondary": "#454142",
    "surface.accent-subtle": "#225b62",
    "text.primary": "#ffffff",
    "text.secondary": "#ffffff",
    "text.accent": "#b9dcd2",
    "text.inverse": "#091f2c",
    "border.subtle": "#ffffff",
    "border.strong": "#ffffff",
    "border.accent": "#49c5b1",
    "border.focus": "#49c5b1",
    "accent.primary": "#49c5b1",
    "accent.primary-hover": "#b9dcd2",
    "accent.primary-foreground": "#091f2c",
    "accent.secondary": "#225b62",
    "accent.secondary-foreground": "#ffffff",
    "status.active": "#ff5c39",
    "status.pulse": "#9568e0",
    "status.info": "#8dc7e8",
    "status.positive": "#8de970",
  },
} as const;
