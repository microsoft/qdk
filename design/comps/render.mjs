// Copyright (c) Microsoft Corporation.
// Licensed under the MIT License.

// @ts-check

/**
 * Render registered code-as-comp fixtures across themes to disposable PNGs
 * under `design/comps/.renders/` (gitignored) using Playwright Chromium.
 *
 * Usage:
 *   node design/comps/render.mjs
 *   node design/comps/render.mjs --comp=palette --host=vscode
 */

import { mkdirSync } from "node:fs";
import path from "node:path";
import { fileURLToPath } from "node:url";
import { chromium } from "playwright";
import { startCompsServer } from "./server.mjs";

const __dirname = path.dirname(fileURLToPath(import.meta.url));
const RENDERS_DIR = path.join(__dirname, ".renders");

const DEFAULT_COMPS = [{ id: "palette", width: 1120, height: 960 }];
const THEMES = ["light", "dark", "high-contrast-light", "high-contrast-dark"];

function parseArg(name, fallback) {
  const prefix = `--${name}=`;
  const match = process.argv.find((arg) => arg.startsWith(prefix));
  return match ? match.slice(prefix.length) : fallback;
}

async function main() {
  const compFilter = parseArg("comp", "");
  const host = parseArg("host", "standalone");
  const comps = compFilter
    ? DEFAULT_COMPS.filter((c) => c.id === compFilter)
    : DEFAULT_COMPS;

  if (comps.length === 0) {
    throw new Error(`Unknown comp "${compFilter}"`);
  }

  mkdirSync(RENDERS_DIR, { recursive: true });
  const { server, url } = await startCompsServer(0);
  let browser;
  try {
    try {
      browser = await chromium.launch({ headless: true });
    } catch (err) {
      throw new Error(
        `Failed to launch Playwright Chromium. Run \`npx playwright install chromium\` and retry.\nOriginal error: ${err instanceof Error ? err.message : String(err)}`,
        { cause: err },
      );
    }

    const outputs = [];
    for (const comp of comps) {
      const page = await browser.newPage({
        viewport: { width: comp.width, height: comp.height },
        deviceScaleFactor: 2,
      });
      for (const theme of THEMES) {
        const target = `${url}/?render=1&comp=${encodeURIComponent(comp.id)}&theme=${encodeURIComponent(theme)}&host=${encodeURIComponent(host)}`;
        await page.goto(target, { waitUntil: "networkidle" });
        await page.waitForSelector(`[data-comp-ready="${comp.id}"]`);
        const outPath = path.join(
          RENDERS_DIR,
          `${comp.id}-${host}-${theme}.png`,
        );
        await page.screenshot({ path: outPath, fullPage: true });
        outputs.push(outPath);
      }
      await page.close();
    }

    console.log(`Rendered ${outputs.length} comp screenshots:`);
    for (const out of outputs) {
      console.log(`  - ${path.relative(process.cwd(), out)}`);
    }
  } finally {
    if (browser) await browser.close();
    await new Promise((resolve) => server.close(resolve));
  }
}

main().catch((err) => {
  console.error(err.message);
  process.exit(1);
});
