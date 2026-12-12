# QDK Design Language Rules (QDK Brand 2026)

`design/tokens/` is the single source of truth for QDK's visual tokens across all UI surfaces (VS Code webviews, Jupyter widgets, Playground, and future Copilot app extensions). Exact values live in `design/tokens/*.tokens.json` (W3C DTCG `2025.10`) and `design/tokens/resolver.json`; this file documents semantic intent and usage rules.

## Palette hierarchy

1. **Core & neutral shades first.** Default to Core Shades (`blue-black`, `dark-teal`, `deep-teal`, `teal`, `light-teal`) and Neutral Shades (`grey-900` through `white`) for general chrome, typography, controls, and standard circuit diagrams.
2. **Extended accent shades only when meaning requires separation.** Use Purple, Orange, Blue, and Green accents for complex multi-category quantum visualizations (e.g., Majorana active measurements, T-pulses, MZM markers, multi-series charts) where core teal alone cannot distinguish distinct physical or logical states.
3. **Reserve Orange (`--qdk-status-active`) for active salience.** Keep high-salience orange focused on active operations, measurements, or alerts so it retains visual weight.

## Semantic tokens and host integration

1. **Prefer semantic tokens over primitives.** Use `--qdk-surface-*`, `--qdk-text-*`, `--qdk-border-*`, `--qdk-accent-*`, and `--qdk-status-*` in UI styles before reaching for raw `--qdk-brand-*` primitives.
2. **Never hardcode color literals in new UI.** Edit `design/tokens/*.tokens.json` and run `npm run design:build` instead of writing `#hex` or `rgb()` literals in CSS or TSX.
3. **Respect host surfaces.** `--qdk-surface-primary` and `--qdk-border-focus` automatically inherit `--vscode-*` / `--jp-*` host variables when hosted in VS Code or Jupyter, falling back to Brand 2026 tokens in standalone surfaces.
4. **Preserve light, dark, and high-contrast parity.** Every semantic token must exist in `light`, `dark`, `high-contrast-light`, and `high-contrast-dark` contexts, and text/accent foreground pairings must maintain WCAG AA contrast (>= 4.5:1), verified automatically by `npm run design:check`.

## Code-as-comp workflow

1. **Keep comps strictly mock-data.** New visual proposals and permanent fixtures live under `design/comps/` (never inside `source/npm/qsharp/ux/`, so comps are never shipped in npm, `.vsix`, or Python wheels).
2. **Render real states, not vector approximations.** Use `npm run design:render` to capture Light, Dark, High-Contrast Light, and High-Contrast Dark PNGs via Playwright before requesting visual review.
3. **Promote or delete exploratory comps.** Once a new UI ships, either turn its comp into a live fixture importing the shipped component or remove the temporary exploration so comps never drift from production code.
