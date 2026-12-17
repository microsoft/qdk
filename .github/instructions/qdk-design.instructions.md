---
description: Enforce QDK Brand 2026 W3C DTCG design tokens, cross-host theming, and code-as-comp visual verification across QDK UI surfaces.
applyTo: "source/{npm/qsharp/ux,vscode/src,playground,widgets}/**/*.{css,tsx,ts},design/**/*"
---

# QDK UI & Design Language

All QDK UI surfaces (VS Code webviews, Jupyter widgets, Playground, and future Copilot app extensions) share one design language defined in `design/tokens/` (W3C DTCG `2025.10` + `resolver.json`).

## Token rules

- **Single source of truth:** Never hand-edit `source/npm/qsharp/ux/qdk-theme.css` or `source/npm/qsharp/ux/tokens.generated.ts`. Edit `design/tokens/*.tokens.json` and run `npm run design:build`.
- **Use tokens, not literals:** In new or updated UI code, use `--qdk-*` CSS custom properties (or `qdkBrandTokens` / `qdkSemanticColors` from `tokens.generated.ts` for Canvas/SVG/Three.js). Prefer semantic tokens (`--qdk-surface-*`, `--qdk-text-*`, `--qdk-border-*`, `--qdk-accent-*`, `--qdk-status-*`) over raw `--qdk-brand-*` primitives.
- **Read semantic guidance:** Follow [design/rules.md](../../design/rules.md) for Core vs. Extended palette usage, Light/Dark/High-Contrast parity, and host fallbacks (`--vscode-*`, `--jp-*`).

## Visual verification (code-as-comp)

- For new UI or material visual changes, add or update a mock-data comp under `design/comps/` (never inside `source/npm/qsharp/ux/`).
- Run `npm run design:render` to inspect real Light, Dark, High-Contrast Light, and High-Contrast Dark PNG renders via Playwright (renders are written to gitignored `design/comps/.renders/`).
- Before finishing any design or UI change, run `npm run design:check` and `npm run check`.
