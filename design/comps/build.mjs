// Copyright (c) Microsoft Corporation.
// Licensed under the MIT License.

// @ts-check

import { copyFileSync, mkdirSync } from "node:fs";
import path from "node:path";
import { fileURLToPath } from "node:url";
import { build } from "esbuild";

const __dirname = path.dirname(fileURLToPath(import.meta.url));
export const DIST_DIR = path.join(__dirname, ".dist");

export async function buildComps() {
  mkdirSync(DIST_DIR, { recursive: true });
  await build({
    entryPoints: [path.join(__dirname, "harness.tsx")],
    bundle: true,
    format: "esm",
    jsx: "automatic",
    jsxImportSource: "preact",
    outfile: path.join(DIST_DIR, "bundle.js"),
    sourcemap: true,
    target: ["es2022"],
  });
  copyFileSync(
    path.join(__dirname, "index.html"),
    path.join(DIST_DIR, "index.html"),
  );
}

if (
  process.argv[1] &&
  path.resolve(process.argv[1]) === fileURLToPath(import.meta.url)
) {
  buildComps()
    .then(() => console.log(`Built comps workbench -> ${DIST_DIR}`))
    .catch((err) => {
      console.error(err);
      process.exit(1);
    });
}
