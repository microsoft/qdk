// Copyright (c) Microsoft Corporation.
// Licensed under the MIT License.

// @ts-check

import { createServer } from "node:http";
import { readFileSync } from "node:fs";
import path from "node:path";
import { fileURLToPath } from "node:url";
import { DIST_DIR, buildComps } from "./build.mjs";

const MIME_TYPES = {
  ".html": "text/html; charset=utf-8",
  ".js": "text/javascript; charset=utf-8",
  ".css": "text/css; charset=utf-8",
  ".map": "application/json; charset=utf-8",
  ".svg": "image/svg+xml",
  ".png": "image/png",
};

/**
 * Start a local HTTP server serving the compiled comps bundle.
 * @param {number} [port]
 */
export async function startCompsServer(port = 4173) {
  await buildComps();
  const server = createServer((req, res) => {
    const reqUrl = new URL(req.url ?? "/", "http://127.0.0.1");
    const relPath =
      reqUrl.pathname === "/"
        ? "index.html"
        : reqUrl.pathname.replace(/^\/+/, "");
    const safePath = path.resolve(DIST_DIR, relPath);
    if (!safePath.startsWith(DIST_DIR)) {
      res.writeHead(403);
      res.end("Forbidden");
      return;
    }
    try {
      const content = readFileSync(safePath);
      const ext = path.extname(safePath);
      res.writeHead(200, {
        "Content-Type": MIME_TYPES[ext] ?? "application/octet-stream",
      });
      res.end(content);
    } catch {
      res.writeHead(404);
      res.end("Not found");
    }
  });

  await new Promise((resolve) => server.listen(port, "127.0.0.1", resolve));
  const address = server.address();
  const actualPort =
    typeof address === "object" && address ? address.port : port;
  return { server, url: `http://127.0.0.1:${actualPort}` };
}

if (
  process.argv[1] &&
  path.resolve(process.argv[1]) === fileURLToPath(import.meta.url)
) {
  const port = Number(process.env.PORT ?? 4173);
  startCompsServer(port)
    .then(({ url }) => {
      console.log(`QDK design comps preview running at ${url}`);
    })
    .catch((err) => {
      console.error(err);
      process.exit(1);
    });
}
