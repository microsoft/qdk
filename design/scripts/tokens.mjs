// Copyright (c) Microsoft Corporation.
// Licensed under the MIT License.

// @ts-check

/**
 * Zero-dependency W3C DTCG 2025.10 + Resolver validator and compiler for QDK.
 *
 * Reads `design/tokens/resolver.json`, validates all referenced `*.tokens.json`
 * files against the DTCG 2025.10 format and resolver contract, and compiles:
 *   1. `source/npm/qsharp/ux/qdk-theme.css`
 *   2. `source/npm/qsharp/ux/tokens.generated.ts`
 *
 * Usage:
 *   node design/scripts/tokens.mjs          # validate and write generated files
 *   node design/scripts/tokens.mjs --check  # validate and fail if outputs drift
 */

import { readFileSync, writeFileSync } from "node:fs";
import path from "node:path";
import { fileURLToPath } from "node:url";
import prettier from "prettier";

const __dirname = path.dirname(fileURLToPath(import.meta.url));
export const REPO_ROOT = path.resolve(__dirname, "../..");
export const TOKENS_DIR = path.join(REPO_ROOT, "design", "tokens");
export const RESOLVER_PATH = path.join(TOKENS_DIR, "resolver.json");
export const OUT_CSS_PATH = path.join(
  REPO_ROOT,
  "source",
  "npm",
  "qsharp",
  "ux",
  "qdk-theme.css",
);
export const OUT_TS_PATH = path.join(
  REPO_ROOT,
  "source",
  "npm",
  "qsharp",
  "ux",
  "tokens.generated.ts",
);

const VALID_TOKEN_TYPES = new Set([
  "color",
  "dimension",
  "fontFamily",
  "fontWeight",
  "duration",
  "cubicBezier",
  "number",
  "string",
  "strokeStyle",
  "border",
  "transition",
  "shadow",
  "gradient",
  "typography",
]);

const HEX_COLOR_RE = /^#[0-9a-f]{6}$/i;
const ALIAS_RE = /^\{([a-zA-Z0-9._-]+)\}$/;

/**
 * Deep-merge DTCG token trees so later layers override earlier tokens cleanly.
 * @param {Record<string, any>} target
 * @param {Record<string, any>} source
 */
function deepMerge(target, source) {
  for (const [key, value] of Object.entries(source)) {
    if (
      value &&
      typeof value === "object" &&
      !Array.isArray(value) &&
      !("$value" in value) &&
      target[key] &&
      typeof target[key] === "object" &&
      !Array.isArray(target[key]) &&
      !("$value" in target[key])
    ) {
      deepMerge(target[key], value);
    } else if (
      value &&
      typeof value === "object" &&
      !Array.isArray(value) &&
      "$value" in value
    ) {
      target[key] = structuredClone(value);
    } else {
      target[key] = structuredClone(value);
    }
  }
  return target;
}

/**
 * Read and parse a JSON file relative to a base directory.
 * @param {string} baseDir
 * @param {string} refPath
 */
function loadRefJson(baseDir, refPath) {
  const fullPath = path.resolve(baseDir, refPath);
  return JSON.parse(readFileSync(fullPath, "utf8"));
}

/**
 * Validate a W3C DTCG 2025.10 resolver document.
 * @param {any} resolver
 */
export function validateResolver(resolver) {
  if (!resolver || typeof resolver !== "object") {
    throw new Error("resolver.json must be a JSON object");
  }
  if (resolver.version !== "2025.10") {
    throw new Error(
      `resolver.json version must be "2025.10", found ${JSON.stringify(resolver.version)}`,
    );
  }
  if (!resolver.sets || typeof resolver.sets !== "object") {
    throw new Error("resolver.json must define a 'sets' object");
  }
  if (!resolver.modifiers || typeof resolver.modifiers !== "object") {
    throw new Error("resolver.json must define a 'modifiers' object");
  }
  if (
    !Array.isArray(resolver.resolutionOrder) ||
    resolver.resolutionOrder.length === 0
  ) {
    throw new Error(
      "resolver.json must define a non-empty 'resolutionOrder' array",
    );
  }
  for (const entry of resolver.resolutionOrder) {
    if (!entry || typeof entry.$ref !== "string") {
      throw new Error("Every resolutionOrder entry must be a { $ref } object");
    }
    const [prefix, kind, name] = entry.$ref.split("/");
    if (prefix !== "#" || (kind !== "sets" && kind !== "modifiers")) {
      throw new Error(`Invalid resolutionOrder $ref: ${entry.$ref}`);
    }
    if (!resolver[kind]?.[name]) {
      throw new Error(`resolutionOrder references missing ${kind}.${name}`);
    }
  }
}

/**
 * Flatten a merged DTCG token tree into a Map<tokenPath, tokenEntry>.
 * @param {Record<string, any>} tree
 * @param {string[]} prefix
 * @param {string | undefined} inheritedType
 * @param {Map<string, any>} out
 */
function flattenTokens(
  tree,
  prefix = [],
  inheritedType = undefined,
  out = new Map(),
) {
  const currentType =
    typeof tree.$type === "string" ? tree.$type : inheritedType;
  for (const [key, value] of Object.entries(tree)) {
    if (key.startsWith("$")) continue;
    const nextPath = [...prefix, key];
    if (value && typeof value === "object" && "$value" in value) {
      const tokenPath = nextPath.join(".");
      const resolvedType = value.$type ?? currentType;
      if (!resolvedType || !VALID_TOKEN_TYPES.has(resolvedType)) {
        throw new Error(
          `Token "${tokenPath}" has missing or invalid $type: ${JSON.stringify(resolvedType)}`,
        );
      }
      out.set(tokenPath, {
        path: tokenPath,
        $type: resolvedType,
        $value: value.$value,
        $description: value.$description ?? "",
        $extensions: value.$extensions ?? {},
      });
    } else if (value && typeof value === "object" && !Array.isArray(value)) {
      flattenTokens(value, nextPath, currentType, out);
    } else {
      throw new Error(`Unexpected non-object node at "${nextPath.join(".")}"`);
    }
  }
  return out;
}

/**
 * Validate a single resolved (non-alias) DTCG 2025.10 token value.
 * @param {string} tokenPath
 * @param {string} type
 * @param {any} value
 */
function validateTokenValue(tokenPath, type, value) {
  if (type === "color") {
    if (!value || typeof value !== "object") {
      throw new Error(
        `Color token "${tokenPath}" must use a DTCG 2025.10 color object { colorSpace, components, hex }`,
      );
    }
    if (value.colorSpace !== "srgb") {
      throw new Error(
        `Color token "${tokenPath}" must use colorSpace "srgb", found ${JSON.stringify(value.colorSpace)}`,
      );
    }
    if (
      !Array.isArray(value.components) ||
      value.components.length !== 3 ||
      value.components.some((c) => typeof c !== "number" || c < 0 || c > 1)
    ) {
      throw new Error(
        `Color token "${tokenPath}" must have 3 numeric components in [0, 1]`,
      );
    }
    if (typeof value.hex !== "string" || !HEX_COLOR_RE.test(value.hex)) {
      throw new Error(
        `Color token "${tokenPath}" must have a 6-digit hex fallback, found ${JSON.stringify(value.hex)}`,
      );
    }
    const derivedHex =
      "#" +
      value.components
        .map((c) =>
          Math.round(c * 255)
            .toString(16)
            .padStart(2, "0"),
        )
        .join("");
    if (derivedHex.toLowerCase() !== value.hex.toLowerCase()) {
      throw new Error(
        `Color token "${tokenPath}" sRGB components (${derivedHex}) disagree with hex (${value.hex})`,
      );
    }
  } else if (type === "dimension") {
    if (
      !value ||
      typeof value !== "object" ||
      typeof value.value !== "number" ||
      (value.unit !== "px" && value.unit !== "rem")
    ) {
      throw new Error(
        `Dimension token "${tokenPath}" must be { value: number, unit: "px" | "rem" }`,
      );
    }
  } else if (type === "fontFamily") {
    const valid =
      typeof value === "string" ||
      (Array.isArray(value) && value.every((f) => typeof f === "string"));
    if (!valid) {
      throw new Error(
        `fontFamily token "${tokenPath}" must be a string or string[]`,
      );
    }
  } else if (type === "fontWeight") {
    if (typeof value !== "number" || value < 1 || value > 1000) {
      throw new Error(
        `fontWeight token "${tokenPath}" must be a number between 1 and 1000`,
      );
    }
  }
}

/**
 * Resolve all `{alias.path}` references with cycle detection and validate values.
 * @param {Map<string, any>} rawTokens
 */
export function resolveAliases(rawTokens) {
  const resolved = new Map();

  /**
   * @param {string} tokenPath
   * @param {Set<string>} visiting
   */
  function resolveOne(tokenPath, visiting) {
    if (resolved.has(tokenPath)) return resolved.get(tokenPath);
    const token = rawTokens.get(tokenPath);
    if (!token) {
      throw new Error(`Broken token alias: "${tokenPath}" does not exist`);
    }
    if (visiting.has(tokenPath)) {
      throw new Error(
        `Circular token alias detected: ${[...visiting, tokenPath].join(" -> ")}`,
      );
    }

    let finalValue = token.$value;
    let aliasTarget = null;
    if (typeof token.$value === "string") {
      const m = ALIAS_RE.exec(token.$value);
      if (m) {
        aliasTarget = m[1];
        const nextVisiting = new Set(visiting);
        nextVisiting.add(tokenPath);
        const target = resolveOne(aliasTarget, nextVisiting);
        if (target.$type !== token.$type) {
          throw new Error(
            `Alias type mismatch: "${tokenPath}" (${token.$type}) -> "${aliasTarget}" (${target.$type})`,
          );
        }
        finalValue = target.resolvedValue;
      }
    }

    validateTokenValue(tokenPath, token.$type, finalValue);
    const entry = {
      ...token,
      aliasTarget,
      resolvedValue: finalValue,
    };
    resolved.set(tokenPath, entry);
    return entry;
  }

  for (const tokenPath of rawTokens.keys()) {
    resolveOne(tokenPath, new Set());
  }
  return resolved;
}

/**
 * Resolve a single theme context from resolver.json.
 * @param {string} resolverPath
 * @param {string} themeContext
 */
export function resolveThemeContext(resolverPath, themeContext) {
  const baseDir = path.dirname(resolverPath);
  const resolver = JSON.parse(readFileSync(resolverPath, "utf8"));
  validateResolver(resolver);

  const merged = {};
  for (const step of resolver.resolutionOrder) {
    const [, kind, name] = step.$ref.split("/");
    let sources;
    if (kind === "sets") {
      sources = resolver.sets[name].sources;
    } else if (kind === "modifiers") {
      const mod = resolver.modifiers[name];
      const ctxKey = name === "theme" ? themeContext : mod.default;
      if (!mod.contexts[ctxKey]) {
        throw new Error(`Unknown context "${ctxKey}" for modifier "${name}"`);
      }
      sources = mod.contexts[ctxKey];
    }
    for (const src of sources) {
      const doc = src.$ref ? loadRefJson(baseDir, src.$ref) : src;
      deepMerge(merged, doc);
    }
  }

  const rawTokens = flattenTokens(merged);
  return resolveAliases(rawTokens);
}

/**
 * Load and validate all theme contexts declared in resolver.json.
 * @param {string} [resolverPath]
 */
export function loadAllThemes(resolverPath = RESOLVER_PATH) {
  const resolver = JSON.parse(readFileSync(resolverPath, "utf8"));
  validateResolver(resolver);
  const contextNames = Object.keys(resolver.modifiers.theme.contexts);
  /** @type {Record<string, Map<string, any>>} */
  const themes = {};
  for (const ctx of contextNames) {
    themes[ctx] = resolveThemeContext(resolverPath, ctx);
  }

  // Enforce semantic parity across all themes.
  const semanticKeys = (/** @type {Map<string, any>} */ map) =>
    [...map.keys()].filter((k) => k.startsWith("semantic.")).sort();
  const baseSemantic = semanticKeys(themes.light);
  for (const ctx of contextNames) {
    const keys = semanticKeys(themes[ctx]);
    if (JSON.stringify(keys) !== JSON.stringify(baseSemantic)) {
      throw new Error(`Semantic token mismatch between "light" and "${ctx}"`);
    }
  }
  return themes;
}

/**
 * Format a resolved DTCG value as a CSS property value.
 * @param {any} token
 * @param {Map<string, any>} allTokens
 */
function formatCssValue(token, allTokens) {
  const qdkExt = token.$extensions?.["com.microsoft.qdk"] ?? {};
  if (typeof qdkExt.cssValue === "string") {
    return qdkExt.cssValue;
  }
  let base;
  if (token.aliasTarget && allTokens.has(token.aliasTarget)) {
    const targetVar = allTokens.get(token.aliasTarget).$extensions?.[
      "com.microsoft.qdk"
    ]?.cssVar;
    if (targetVar) {
      base = `var(${targetVar})`;
    }
  }
  if (!base) {
    if (token.$type === "color") {
      base = token.resolvedValue.hex.toLowerCase();
    } else if (token.$type === "dimension") {
      base = `${token.resolvedValue.value}${token.resolvedValue.unit}`;
    } else if (token.$type === "fontFamily") {
      const list = Array.isArray(token.resolvedValue)
        ? token.resolvedValue
        : [token.resolvedValue];
      base = list.map((f) => (/[\s]/.test(f) ? `"${f}"` : f)).join(", ");
    } else {
      base = String(token.resolvedValue);
    }
  }
  if (typeof qdkExt.cssHostFallback === "string") {
    return `var(${qdkExt.cssHostFallback}, ${base})`;
  }
  return base;
}

/**
 * Format a CSS custom property declaration, wrapping long lines cleanly for Prettier.
 * @param {string} name
 * @param {string} value
 */
function formatCssDecl(name, value) {
  const oneLine = `  ${name}: ${value};`;
  if (oneLine.length <= 80) {
    return oneLine;
  }
  return `  ${name}: ${value};`;
}

/**
 * Compile resolved DTCG themes into `source/npm/qsharp/ux/qdk-theme.css`.
 * @param {Record<string, Map<string, any>>} themes
 */
export function compileCss(themes) {
  const light = themes.light;
  const dark = themes.dark;
  const hcLight = themes["high-contrast-light"];
  const hcDark = themes["high-contrast-dark"];

  /** @param {Map<string, any>} map @param {(k: string, t: any) => boolean} pred */
  const renderSection = (map, pred) => {
    const lines = [];
    for (const [key, token] of map.entries()) {
      if (!pred(key, token)) continue;
      const cssVar = token.$extensions?.["com.microsoft.qdk"]?.cssVar;
      if (!cssVar) continue;
      lines.push(formatCssDecl(cssVar, formatCssValue(token, map)));
    }
    return lines;
  };

  /** @param {Map<string, any>} baseMap @param {Map<string, any>} overrideMap */
  const renderDiffSection = (baseMap, overrideMap) => {
    const lines = [];
    for (const [key, token] of overrideMap.entries()) {
      if (!key.startsWith("semantic.")) continue;
      const cssVar = token.$extensions?.["com.microsoft.qdk"]?.cssVar;
      if (!cssVar) continue;
      const baseVal = formatCssValue(baseMap.get(key), baseMap);
      const nextVal = formatCssValue(token, overrideMap);
      if (nextVal !== baseVal) {
        lines.push(formatCssDecl(cssVar, nextVal));
      }
    }
    return lines;
  };

  const rootLines = [
    "  /* Typography (theme-independent) */",
    ...renderSection(light, (k) => k.startsWith("typography.")),
    "",
    "  /* QDK Brand 2026 primitives: core, neutral, and extended accents */",
    ...renderSection(light, (k) => k.startsWith("brand.")),
    "",
    "  /* Legacy theme-independent token */",
    ...renderSection(
      light,
      (k, t) =>
        k.startsWith("legacy.") &&
        t.$extensions?.["com.microsoft.qdk"]?.scope === "root",
    ),
    "",
    "  /* QDK Brand 2026 semantic tokens (light) */",
    ...renderSection(light, (k) => k.startsWith("semantic.")),
    "",
    "  /* Preserved legacy --qdk-* tokens (light) */",
    ...renderSection(
      light,
      (k, t) =>
        k.startsWith("legacy.") &&
        t.$extensions?.["com.microsoft.qdk"]?.scope !== "root",
    ),
  ];

  const darkLines = [
    "  /* QDK Brand 2026 semantic tokens (dark) */",
    ...renderSection(dark, (k) => k.startsWith("semantic.")),
    "",
    "  /* Preserved legacy --qdk-* tokens (dark) */",
    ...renderSection(
      dark,
      (k, t) =>
        k.startsWith("legacy.") &&
        t.$extensions?.["com.microsoft.qdk"]?.scope !== "root",
    ),
  ];

  const hcLightLines = renderDiffSection(light, hcLight);
  const hcDarkLines = renderDiffSection(dark, hcDark);

  return [
    "/* Copyright (c) Microsoft Corporation.",
    "   Licensed under the MIT License. */",
    "",
    "/*",
    " * GENERATED FILE — DO NOT EDIT DIRECTLY.",
    " * Source of truth: design/tokens/ (W3C DTCG 2025.10 + resolver.json).",
    " * Regenerate with: npm run design:build",
    " *",
    " * Theme resolution across QDK hosts:",
    " * - VS Code: [data-vscode-theme-kind] (light, dark, high-contrast-light, high-contrast)",
    " * - Jupyter: [data-jp-theme-light] (true / false)",
    " * - Standalone / Playground / Copilot app: [data-theme] (light / dark / high-contrast-light / high-contrast-dark)",
    " */",
    "",
    ":root,",
    'body[data-theme="light"],',
    'body[data-theme="high-contrast-light"],',
    'body[data-jp-theme-light="true"],',
    'body[data-vscode-theme-kind="vscode-light"],',
    'body[data-vscode-theme-kind="vscode-high-contrast-light"] {',
    ...rootLines,
    "}",
    "",
    'body[data-theme="dark"],',
    'body[data-theme="high-contrast-dark"],',
    'body[data-jp-theme-light="false"],',
    'body[data-vscode-theme-kind="vscode-dark"],',
    'body[data-vscode-theme-kind="vscode-high-contrast"] {',
    ...darkLines,
    "}",
    "",
    'body[data-theme="high-contrast-light"],',
    'body[data-vscode-theme-kind="vscode-high-contrast-light"] {',
    ...hcLightLines,
    "}",
    "",
    'body[data-theme="high-contrast-dark"],',
    'body[data-vscode-theme-kind="vscode-high-contrast"] {',
    ...hcDarkLines,
    "}",
    "",
  ].join("\n");
}

/**
 * Compile resolved DTCG themes into `source/npm/qsharp/ux/tokens.generated.ts`.
 * @param {Record<string, Map<string, any>>} themes
 */
export function compileTs(themes) {
  /** @type {Record<string, { hex: string; cssVar: string; group: string; description: string }>} */
  const brand = {};
  for (const [key, token] of themes.light.entries()) {
    if (!key.startsWith("brand.")) continue;
    const name = key.slice("brand.".length);
    const ext = token.$extensions?.["com.microsoft.qdk"] ?? {};
    brand[name] = {
      hex: token.resolvedValue.hex.toLowerCase(),
      cssVar: ext.cssVar,
      group: ext.paletteGroup ?? "core",
      description: token.$description,
    };
  }

  /** @param {Map<string, any>} map */
  const collectSemantic = (map) => {
    /** @type {Record<string, string>} */
    const out = {};
    for (const [key, token] of map.entries()) {
      if (!key.startsWith("semantic.")) continue;
      out[key.slice("semantic.".length)] =
        token.resolvedValue.hex.toLowerCase();
    }
    return out;
  };

  /** @type {Record<string, string>} */
  const semanticCssVars = {};
  for (const [key, token] of themes.light.entries()) {
    if (!key.startsWith("semantic.")) continue;
    const cssVar = token.$extensions?.["com.microsoft.qdk"]?.cssVar;
    if (cssVar) {
      semanticCssVars[key.slice("semantic.".length)] = cssVar;
    }
  }

  const semanticThemes = {
    light: collectSemantic(themes.light),
    dark: collectSemantic(themes.dark),
    "high-contrast-light": collectSemantic(themes["high-contrast-light"]),
    "high-contrast-dark": collectSemantic(themes["high-contrast-dark"]),
  };

  return [
    "// Copyright (c) Microsoft Corporation.",
    "// Licensed under the MIT License.",
    "",
    "// GENERATED FILE — DO NOT EDIT DIRECTLY.",
    "// Source of truth: design/tokens/ (W3C DTCG 2025.10 + resolver.json).",
    "// Regenerate with: npm run design:build",
    "",
    "export type QdkThemeName =",
    '  | "light"',
    '  | "dark"',
    '  | "high-contrast-light"',
    '  | "high-contrast-dark";',
    "",
    "export interface QdkBrandToken {",
    "  readonly hex: string;",
    "  readonly cssVar: string;",
    '  readonly group: "core" | "neutral" | "extended";',
    "  readonly description: string;",
    "}",
    "",
    `export const qdkBrandTokens = ${JSON.stringify(brand, null, 2)} as const satisfies Record<string, QdkBrandToken>;`,
    "",
    `export const qdkSemanticCssVars = ${JSON.stringify(semanticCssVars, null, 2)} as const;`,
    "",
    `export const qdkSemanticColors = ${JSON.stringify(semanticThemes, null, 2)} as const;`,
    "",
  ].join("\n");
}

/**
 * Format generated output with Prettier so `design:build` and `prettier:check`
 * always agree byte-for-byte.
 * @param {string} source
 * @param {"css" | "typescript"} parser
 */
export async function formatGenerated(source, parser) {
  return prettier.format(source, { parser });
}

async function main() {
  const checkOnly = process.argv.includes("--check");
  const themes = loadAllThemes();
  const css = await formatGenerated(compileCss(themes), "css");
  const ts = await formatGenerated(compileTs(themes), "typescript");

  if (checkOnly) {
    const diffs = [];
    for (const [label, filePath, expected] of [
      ["source/npm/qsharp/ux/qdk-theme.css", OUT_CSS_PATH, css],
      ["source/npm/qsharp/ux/tokens.generated.ts", OUT_TS_PATH, ts],
    ]) {
      let actual;
      try {
        actual = readFileSync(filePath, "utf8");
      } catch {
        diffs.push(`${label} is missing`);
        continue;
      }
      if (actual !== expected) {
        diffs.push(`${label} is out of date with design/tokens/`);
      }
    }
    if (diffs.length > 0) {
      console.error("Design token check failed:");
      for (const msg of diffs) console.error(`  - ${msg}`);
      console.error("Run `npm run design:build` to regenerate.");
      process.exit(1);
    }
    console.log(
      `Design tokens valid (${Object.keys(themes).length} themes, ${themes.light.size} tokens) and generated files are in sync.`,
    );
    return;
  }

  writeFileSync(OUT_CSS_PATH, css, "utf8");
  writeFileSync(OUT_TS_PATH, ts, "utf8");
  console.log(
    `Compiled ${themes.light.size} tokens across ${Object.keys(themes).length} themes -> qdk-theme.css & tokens.generated.ts`,
  );
}

if (
  process.argv[1] &&
  path.resolve(process.argv[1]) === fileURLToPath(import.meta.url)
) {
  main().catch((err) => {
    console.error(err.message);
    process.exit(1);
  });
}
