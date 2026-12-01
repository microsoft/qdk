// Copyright (c) Microsoft Corporation.
// Licensed under the MIT license.

// Majorana theme tests — check that every Majorana color comes from the shared light and dark
// --qdk-majorana-* tokens in qdk-theme.css, so palette changes only touch token values.

// @ts-check

import { readFileSync } from "node:fs";
import { test } from "node:test";
import assert from "node:assert/strict";

const uxDir = new URL("../../ux/", import.meta.url);
const stripComments = (/** @type {string} */ css) =>
  css.replace(/\/\*[\s\S]*?\*\//g, "");
const themeCss = stripComments(
  readFileSync(new URL("qdk-theme.css", uxDir), "utf8"),
);
const majoranaCss = stripComments(
  readFileSync(new URL("majorana/index.css", uxDir), "utf8"),
);

/** Returns the names of the --qdk-majorana-* tokens defined in the rule for `selector`. */
function definedTokens(/** @type {string} */ selector) {
  const rule = themeCss
    .split("}")
    .find((block) => block.split("{")[0].includes(selector));
  assert.ok(rule, `No theme rule for ${selector}`);
  return new Set(
    [...rule.matchAll(/(--qdk-majorana-[\w-]+)\s*:/g)].map((m) => m[1]),
  );
}

const lightTokens = definedTokens('body[data-theme="light"]');
const darkTokens = definedTokens('body[data-theme="dark"]');

test("light and dark themes define the same Majorana tokens", () => {
  assert.ok(lightTokens.size > 0);
  assert.deepEqual([...darkTokens].sort(), [...lightTokens].sort());
});

test("Majorana styles only reference defined theme tokens", () => {
  const used = new Set(
    [...majoranaCss.matchAll(/var\(\s*(--qdk-majorana-[\w-]+)/g)].map(
      (m) => m[1],
    ),
  );
  assert.ok(used.size > 0);
  for (const token of used) {
    assert.ok(lightTokens.has(token), `${token} is not defined in qdk-theme`);
  }
});

test("Majorana styles contain no literal colors", () => {
  const literals = majoranaCss.match(
    /#[0-9a-f]{3,8}\b|\b(?:rgba?|hsla?|oklch|color-mix)\(|\b(?:white|black|red|blue|orange|gray|grey)\b/gi,
  );
  assert.equal(literals, null);
});
