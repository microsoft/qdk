---
name: qdk-design
description: Work with the QDK Brand 2026 design language (W3C DTCG 2025.10 tokens, compiled theme outputs, and Playwright code-as-comp visual verification) across all QDK UI surfaces.
---

# QDK Design System

Use this skill when updating QDK design tokens, adding new UI comps, or aligning existing QDK visualizations and views with QDK Brand 2026.

## Authoritative files

- `design/tokens/resolver.json` — W3C DTCG `2025.10` resolver mapping primitive sets and `light`, `dark`, `high-contrast-light`, and `high-contrast-dark` theme contexts.
- `design/tokens/*.tokens.json` — Core, extended, typography, semantic, and preserved legacy token definitions.
- `design/rules.md` — Semantic usage rules, palette hierarchy, host-theme cascade rules, and accessibility contrast expectations.
- `design/comps/` — Code-as-comp Preact preview workbench and Playwright renderer (never packaged into npm, `.vsix`, or Python wheels).
- `source/npm/qsharp/ux/qdk-theme.css` and `source/npm/qsharp/ux/tokens.generated.ts` — Generated runtime outputs (do not hand-edit).

## Workflow

1. **Read `design/rules.md` and `design/tokens/resolver.json`** before introducing or changing tokens.
2. **Edit tokens only under `design/tokens/`**:
   - Use W3C DTCG `2025.10` color objects (`{ colorSpace: "srgb", components: [r, g, b], hex: "#rrggbb" }`) in primitive files (`core.tokens.json`, `extended.tokens.json`).
   - Use `{brand.*}` alias references in semantic files (`semantic.*.tokens.json`); never hardcode raw hex colors in semantic layers.
   - Maintain identical semantic token keys across all four theme contexts.
3. **Compile and validate tokens**:
   - Run `npm run design:build` to regenerate `qdk-theme.css` and `tokens.generated.ts`.
   - Run `npm run design:check` to validate DTCG schema rules, WCAG AA (>= 4.5:1) semantic contrast pairings, legacy variable preservation, and output freshness.
4. **Author or update a code-as-comp fixture** under `design/comps/`:
   - Keep comps strictly mock-data so explorations remain fast and decoupled from compiler/WASM/host state.
   - Register the comp in `design/comps/harness.tsx` (and `DEFAULT_COMPS` in `design/comps/render.mjs` when it should render by default).
   - Preview interactively with `npm run design:comps` or capture deterministic PNGs across all themes with `npm run design:render` (output lands in gitignored `design/comps/.renders/`).
   - Visually inspect every rendered theme state for clipping, contrast, hierarchy, and host-shell behavior.
5. **Run repository checks** (`npm run design:check && npm run check`) before opening or updating a PR.
