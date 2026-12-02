// Copyright (c) Microsoft Corporation.
// Licensed under the MIT License.

import assert from "node:assert/strict";
import { execFileSync } from "node:child_process";
import { readFileSync } from "node:fs";
import { test } from "node:test";
import { fileURLToPath } from "node:url";
import { build } from "esbuild";
import { rendererEntrypoint } from "../build.mjs";

const extensionRoot = new URL("../", import.meta.url);
const { outputFiles } = await build({
  entryPoints: [
    fileURLToPath(new URL("src/notebookRenderer/schema.ts", extensionRoot)),
  ],
  bundle: true,
  format: "esm",
  write: false,
});
const {
  MIME_TYPE,
  RENDERER_ID,
  isCorrectQuizAnswer,
  isRendererToExtensionMessage,
  parseLearningPayload,
} = await import(
  `data:text/javascript;base64,${Buffer.from(outputFiles[0].contents).toString("base64")}`
);

test("the renderer parses single-select and select-all output emitted by Python", () => {
  const maxLengthId = `a${"-".repeat(62)}9`;
  const cases = [
    {
      id: "pick-one",
      prompt: "Pick the even number",
      multiSelect: false,
      options: [
        ["two", "2", true, "Two is even."],
        ["three", "3", false, null],
      ],
    },
    {
      id: maxLengthId,
      prompt: "Pick all the even numbers",
      multiSelect: true,
      options: Array.from({ length: 8 }, (_, i) => [
        `option-${i}`,
        String(i),
        i % 2 === 0,
        null,
      ]),
    },
  ];

  const invalidCases = [
    { ...cases[0], id: `${maxLengthId}0` },
    { ...cases[0], id: "Pick-one" },
    {
      ...cases[1],
      id: "too-many-options",
      options: [...cases[1].options, ["nine", "9", false, null]],
    },
  ];

  const results = JSON.parse(
    execFileSync(
      process.env.QDK_TEST_PYTHON ?? "python",
      [
        "-B",
        "-c",
        `
import json
import sys
from _learning_output import notebook_quiz_outputs

results = {}
for quiz in json.load(sys.stdin):
    options = [tuple(option) for option in quiz["options"]]
    cell = {
        "id": quiz["id"],
        "cell_type": "code",
        "metadata": {"tags": ["quiz"]},
        "source": (
            f"quiz({quiz['id']!r}, prompt={quiz['prompt']!r}, options={options!r}, "
            f"multi_select={quiz['multiSelect']!r}, shuffle=False)"
        ),
    }
    try:
        output = notebook_quiz_outputs({"cells": [cell]})[cell["id"]]
        results[quiz["id"]] = {"bundle": output._repr_mimebundle_()}
    except ValueError as error:
        results[quiz["id"]] = {"error": str(error)}
print(json.dumps(results))
`,
      ],
      {
        cwd: new URL(
          "resources/qdk-learning/courses/chemistry-qpe/",
          extensionRoot,
        ),
        encoding: "utf8",
        input: JSON.stringify([...cases, ...invalidCases]),
        timeout: 10_000,
      },
    ),
  );

  for (const { id, prompt, multiSelect, options } of cases) {
    const { bundle, error } = results[id];
    assert.ok(bundle, `Python could not emit ${id}: ${error}`);
    assert.ok(
      Object.hasOwn(bundle, MIME_TYPE),
      `missing quiz MIME type for ${id}`,
    );
    const quiz = parseLearningPayload(bundle[MIME_TYPE]);
    assert.equal(quiz.payloadId, id);
    assert.equal(quiz.prompt, prompt);
    assert.equal(quiz.multiSelect ?? false, multiSelect);
    assert.deepEqual(
      quiz.options,
      options.map(([id, text, correct, explanation]) => ({
        id,
        text,
        correct,
        ...(explanation === null ? {} : { explanation }),
      })),
    );

    const message = {
      type: "qdk-learning/quiz-answered",
      rendererId: RENDERER_ID,
      quizId: quiz.payloadId,
      optionIds: quiz.options.map((option) => option.id),
    };
    assert.ok(isRendererToExtensionMessage(message));
    const correctIds = options
      .filter((option) => option[2])
      .map((option) => option[0]);
    assert.ok(isCorrectQuizAnswer(quiz.options, correctIds));
    assert.ok(!isCorrectQuizAnswer(quiz.options, message.optionIds));
  }

  for (const { id, options } of invalidCases) {
    assert.ok(results[id].error, `expected Python to reject ${id}`);
    assert.ok(
      !isRendererToExtensionMessage({
        type: "qdk-learning/quiz-answered",
        rendererId: RENDERER_ID,
        quizId: id,
        optionIds: options.map(([id]) => id),
      }),
      `expected the extension to reject ${id}`,
    );
  }
});

test("VS Code registers the renderer with the MIME type and entrypoint we use", () => {
  const manifest = JSON.parse(
    readFileSync(new URL("package.json", extensionRoot), "utf8"),
  );
  const renderer = manifest.contributes?.notebookRenderer?.find(
    ({ id }) => id === RENDERER_ID,
  );
  assert.ok(renderer, `missing renderer registration for ${RENDERER_ID}`);
  assert.ok(
    renderer.mimeTypes?.includes(MIME_TYPE),
    `missing MIME type ${MIME_TYPE}`,
  );
  assert.equal(renderer.entrypoint, rendererEntrypoint);
});
