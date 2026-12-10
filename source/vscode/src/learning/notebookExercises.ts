// Copyright (c) Microsoft Corporation.
// Licensed under the MIT License.

import { log } from "qsharp-lang";
import { isLearningId } from "../notebookRenderer/schema.js";
import type {
  CatalogActivity,
  CatalogCodeCell,
  CatalogExercise,
  CatalogQuiz,
} from "./types.js";

/**
 * Authoring model for `python-notebook` course units.
 *
 * A unit's exercise metadata lives in the authored notebook itself, marked up
 * with standard Jupyter cell tags (added via the built-in "Add Cell Tag"
 * command). Authors never edit the raw `.ipynb` JSON and never write cell IDs
 * by hand.
 *
 * | Tag           | Cell kind | Meaning                                       |
 * | ------------- | --------- | --------------------------------------------- |
 * | `exercise`    | code      | The cell the learner edits.                   |
 * | `hint`        | markdown  | One hint. Multiple allowed, in document order.|
 * | `solution`    | code      | A reference solution. Multiple allowed.       |
 * | `explanation` | markdown  | Prose explanation of the solution.            |
 * | `quiz-check`  | code      | Notebook-wide quiz validation for authors.    |
 *
 * `hint`, `solution` and `explanation` cells bind to the nearest preceding
 * `exercise` cell, and are stripped from the learner's working copy during
 * materialization (see {@link stripAuthoringCells}).
 *
 * The exercise id is the stable nbformat cell ID. The `@exercise`-decorated
 * function name links the cell to the Python checker in `_unit.py` at
 * runtime but is not used as an identifier in the extension.
 *
 * This module works on raw notebook JSON rather than VS Code's notebook API
 * because both course load and materialization happen with the file closed.
 * Materialization removes authoring cells and canonicalizes dedicated quizzes
 * without constructing cells or regenerating outputs.
 */

/** Tag marking the code cell a learner edits. */
const EXERCISE_TAG = "exercise";

/**
 * Tag marking a dedicated quiz-only code cell.
 *
 * A quiz cell is learner content, so unlike the authoring tags it stays in the
 * working copy. Each cell authors one question. It is called out because it sits *inside* a
 * section's prose: without the tag it would hide the section heading from the
 * code cell that follows it, which would then fall back to being named after
 * its cell id.
 */
const QUIZ_TAG = "quiz";

// Read only the plain quoted ID at the start of our literal-only authoring form.
const QUIZ_TRIVIA = String.raw`(?:\s|#[^\r\n]*(?:\r?\n|$))*`;
const QUIZ_HEADER = new RegExp(
  String.raw`^${QUIZ_TRIVIA}quiz[ \t]*\(${QUIZ_TRIVIA}(["'])([^"'\\\r\n]*)\1${QUIZ_TRIVIA},`,
);

/** Author cells associated with an exercise, removed from learner workbooks. */
const EXERCISE_AUTHORING_TAGS = ["hint", "solution", "explanation"] as const;

/** Notebook-wide quiz validation, removed from learner workbooks. */
const QUIZ_CHECK_TAG = "quiz-check";

/** Test-only tag removed from cells in the learner's working copy. */
const SKIP_TEST_TAG = "skip-test";

type ExerciseAuthoringTag = (typeof EXERCISE_AUTHORING_TAGS)[number];

/** The subset of an nbformat cell this module reads. */
interface RawCell {
  id?: unknown;
  cell_type?: unknown;
  source?: unknown;
  outputs?: unknown;
  metadata?: { tags?: unknown };
}

/** The subset of an nbformat notebook this module reads. */
interface RawNotebook {
  cells?: unknown;
  metadata?: {
    language_info?: { name?: unknown };
    kernelspec?: { language?: unknown };
  };
}

/** A {@link RawNotebook} whose `cells` array has been validated to exist. */
type ParsedNotebook = RawNotebook & { cells: RawCell[] };

/**
 * Parse the exercise metadata out of an authored notebook's JSON text.
 *
 * Malformed input never throws: problems are logged and the affected exercise
 * or cell is skipped, so a bad notebook degrades to fewer exercises rather
 * than an unloadable course. `unitLabel` identifies the unit in those logs.
 */
export function parseNotebookActivities(
  text: string,
  unitLabel: string,
  unitNumber = 1,
): CatalogActivity[] {
  const cells = readCells(text, unitLabel);
  if (!cells) {
    return [];
  }

  const activities: CatalogActivity[] = [];
  let quizNumber = 0;

  // The exercise most recently seen, and therefore the one that any
  // subsequent authoring cells belong to. `undefined` until the first
  // exercise cell, which makes leading authoring cells detectable as orphans.
  let current: CatalogExercise | undefined;

  for (let i = 0; i < cells.length; i++) {
    const cell = cells[i];
    const tags = cellTags(cell);

    if (tags.includes(QUIZ_CHECK_TAG)) {
      continue;
    }

    if (tags.includes(QUIZ_TAG)) {
      const cellId = cellIdOf(cell);
      if (cellKind(cell) !== "code" || !cellId) {
        log.warn(
          `Learning: skipping a quiz in unit "${unitLabel}": expected a code cell with an id.`,
        );
        continue;
      }
      const quizId = authoredQuizId(cell);
      if (!quizId) {
        log.warn(
          `Learning: skipping a quiz in unit "${unitLabel}": write its name as quiz("question-id", ...).`,
        );
        continue;
      }
      activities.push({
        type: "quiz",
        id: cellId,
        title: `Quiz ${unitNumber}.${++quizNumber}`,
      } satisfies CatalogQuiz);
      continue;
    }

    const authoringTag = EXERCISE_AUTHORING_TAGS.find((t) => tags.includes(t));

    // Treat all code cells as activities, but only update current for EXERCISE_TAG.
    // Treating non-exercises as exercises is a bit of a hack, but it should do the
    // right thing - they'll pass once they're run.
    if (cellKind(cell) === "code") {
      // Make sure we don't create entries for cells that won't appear in the working copy
      if (!authoringTag) {
        current = undefined;

        const cellId = cellIdOf(cell);
        if (!cellId) {
          log.warn(
            `Learning: skipping a code cell in unit "${unitLabel}": the cell has no id.`,
          );
          continue;
        }

        const isExercise = tags.includes(EXERCISE_TAG);

        // This is a terrible fallback name, but it shouldn't actually happen
        const title =
          extractTitleFromPrecedingCell(cells, i) ?? `Cell ${cellId}`;
        const activity = isExercise
          ? ({
              type: "exercise",
              id: cellId,
              title,
              description: "", // Not actually used for notebook exercises
              hints: [],
              solutionCodes: [],
              solutionExplanation: "",
              placeholderCode: "", // We could fill this in but there are no consumers
              sourceIds: [],
            } satisfies CatalogExercise)
          : ({
              type: "code-cell",
              id: cellId,
              title,
            } satisfies CatalogCodeCell);
        activities.push(activity);

        if (isExercise) {
          current = activity as CatalogExercise;
        }

        continue;
      }
    } else if (tags.includes(EXERCISE_TAG)) {
      log.warn(
        `Learning: ignoring "${EXERCISE_TAG}" tag on a non-code cell in unit "${unitLabel}".`,
      );
      continue;
    }

    if (!authoringTag) {
      continue;
    }

    if (!current) {
      log.warn(
        `Learning: ignoring a "${authoringTag}" cell in unit "${unitLabel}": ` +
          `it does not follow an "${EXERCISE_TAG}" cell.`,
      );
      continue;
    }

    if (!hasExpectedKind(cell, authoringTag)) {
      log.warn(
        `Learning: ignoring a "${authoringTag}" cell for exercise "${current.id}" ` +
          `in unit "${unitLabel}": expected a ${expectedKind(authoringTag)} cell.`,
      );
      continue;
    }

    const source = cellSource(cell);
    switch (authoringTag) {
      case "hint":
        current.hints.push(source);
        break;
      case "solution":
        current.solutionCodes.push(source);
        break;
      case "explanation":
        if (current.solutionExplanation) {
          log.warn(
            `Learning: ignoring an extra "explanation" cell for exercise ` +
              `"${current.id}" in unit "${unitLabel}".`,
          );
          break;
        }
        current.solutionExplanation = source;
        break;
    }
  }

  return activities;
}

/**
 * Remove authoring cells from a notebook's JSON text, returning the
 * notebook the learner works in.
 *
 * Dedicated quiz cells get a lookup call using their authored quiz ID. The
 * prompt is in the saved output, which is preserved when available.
 * Other retained cells preserve their content, ids, and tags except the
 * test-only `skip-test` tag.
 * Returns `undefined` if the text isn't a notebook. A missing quiz-cell ID/name
 * throws so the caller cannot copy answer-bearing source as a fallback.
 */
export function stripAuthoringCells(
  text: string,
  unitLabel: string,
): string | undefined {
  const notebook = parseNotebook(text, unitLabel);
  if (!notebook) {
    return undefined;
  }

  notebook.cells = notebook.cells.filter((cell) => {
    const tags = cellTags(cell);
    return (
      !tags.includes(QUIZ_CHECK_TAG) &&
      !EXERCISE_AUTHORING_TAGS.some((t) => tags.includes(t))
    );
  });

  for (const cell of notebook.cells) {
    if (cellKind(cell) === "code" && cellTags(cell).includes(QUIZ_TAG)) {
      materializeQuizSource(cell, unitLabel);
    }
    const metadata = cell.metadata;
    if (metadata && Array.isArray(metadata.tags)) {
      metadata.tags = metadata.tags.filter((tag) => tag !== SKIP_TEST_TAG);
    }
  }

  // Match the ipynb serializer's formatting so the file stays diff-stable
  // once VS Code starts saving it: one space of indent, trailing newline.
  return `${JSON.stringify(notebook, undefined, 1)}\n`;
}

/**
 * The authored form of a single cell: its source, cell kind, and the
 * notebook's kernel language. Reset restores all three, so a learner who
 * converted the exercise cell to Markdown gets a runnable code cell back
 * rather than the starter text stranded in the wrong cell type.
 */
export interface AuthoredCell {
  source: string;
  kind: "code" | "markdown" | "other";
  language: string | undefined;
}

/**
 * Read a single cell's authored source and kind out of a notebook's JSON,
 * matched by its stable nbformat cell ID, along with the notebook's kernel
 * language.
 */
export function findAuthoredCell(
  text: string,
  cellId: string,
  unitLabel: string,
): AuthoredCell | undefined {
  const notebook = parseNotebook(text, unitLabel);
  if (!notebook) {
    return undefined;
  }
  const cell = notebook.cells.find((c) => cellIdOf(c) === cellId);
  if (!cell) {
    return undefined;
  }
  return {
    source: cellSource(cell),
    kind: cellKind(cell),
    language: notebookLanguage(notebook),
  };
}

/**
 * The notebook's kernel language (e.g. `"python"`), read from its nbformat
 * metadata. Used to rebuild a code cell; `undefined` when unspecified.
 */
function notebookLanguage(notebook: ParsedNotebook): string | undefined {
  const name = notebook.metadata?.language_info?.name;
  if (typeof name === "string") {
    return name;
  }
  const language = notebook.metadata?.kernelspec?.language;
  return typeof language === "string" ? language : undefined;
}

/**
 * Return the notebook JSON with one cell restored to its authored source and
 * kind, matched by its stable nbformat cell ID. Restoring the kind brings a
 * cell the learner converted to Markdown back to a runnable code cell. A
 * restored code cell is given empty run state, since it has not been run.
 */
export function replaceCellSource(
  text: string,
  cellId: string,
  newSource: string,
  newKind: "code" | "markdown" | "other",
  unitLabel: string,
): string | undefined {
  const notebook = parseNotebook(text, unitLabel);
  if (!notebook) {
    return undefined;
  }

  const cell = notebook.cells.find((c) => cellIdOf(c) === cellId);
  if (!cell) {
    return undefined;
  }

  const isCode = newKind === "code";
  cell.cell_type = isCode ? "code" : "markdown";
  cell.source = newSource;
  if (isCode) {
    // A restored code cell has never been run, so give it empty run state.
    (cell as { outputs?: unknown }).outputs = [];
    (cell as { execution_count?: unknown }).execution_count = null;
  } else {
    // Markdown cells carry no run state.
    delete (cell as { outputs?: unknown }).outputs;
    delete (cell as { execution_count?: unknown }).execution_count;
  }

  // Match the ipynb serializer's formatting so the file stays diff-stable
  // once VS Code starts saving it: one space of indent, trailing newline.
  return `${JSON.stringify(notebook, undefined, 1)}\n`;
}

function materializeQuizSource(cell: RawCell, unitLabel: string): void {
  const cellId = cellIdOf(cell);
  if (!cellId) {
    throw new Error(
      `Cannot materialize a quiz in unit "${unitLabel}": the cell has no id.`,
    );
  }

  const quizId = authoredQuizId(cell);
  if (!quizId) {
    throw new Error(
      `Cannot materialize quiz cell "${cellId}" in unit "${unitLabel}": ` +
        'write its name as quiz("question-id", ...) with a plain quoted ID.',
    );
  }
  const source = `quiz(${JSON.stringify(quizId)})\n`;
  cell.source = Array.isArray(cell.source) ? [source] : source;
}

function authoredQuizId(cell: RawCell): string | undefined {
  const id = QUIZ_HEADER.exec(cellSource(cell))?.[2];
  return isLearningId(id) ? id : undefined;
}

// ─── Cell readers ───

/**
 * Parse a notebook's JSON text and validate it has a `cells` array. Shared by
 * every entry point that needs the raw notebook rather than just its cells.
 */
function parseNotebook(
  text: string,
  unitLabel: string,
): ParsedNotebook | undefined {
  let notebook: RawNotebook;
  try {
    notebook = JSON.parse(text) as RawNotebook;
  } catch (e) {
    log.warn(
      `Learning: failed to parse the notebook for unit "${unitLabel}": ${String(e)}`,
    );
    return undefined;
  }
  if (!Array.isArray(notebook.cells)) {
    log.warn(
      `Learning: the notebook for unit "${unitLabel}" has no "cells" array.`,
    );
    return undefined;
  }
  notebook.cells = (notebook.cells as unknown[]).filter(
    (c): c is RawCell => !!c && typeof c === "object",
  );
  return notebook as ParsedNotebook;
}

function readCells(text: string, unitLabel: string): RawCell[] | undefined {
  return parseNotebook(text, unitLabel)?.cells;
}

function cellTags(cell: RawCell): string[] {
  const tags = cell.metadata?.tags;
  return Array.isArray(tags) ? tags.filter((t) => typeof t === "string") : [];
}

function cellKind(cell: RawCell): "code" | "markdown" | "other" {
  const kind = cell.cell_type;
  return kind === "code" || kind === "markdown" ? kind : "other";
}

function cellIdOf(cell: RawCell): string | undefined {
  return typeof cell.id === "string" && cell.id.length > 0
    ? cell.id
    : undefined;
}

/** nbformat allows a cell's source to be a string or an array of lines. */
function cellSource(cell: RawCell): string {
  const source = cell.source;
  if (typeof source === "string") {
    return source;
  }
  if (Array.isArray(source)) {
    return source.filter((line) => typeof line === "string").join("");
  }
  return "";
}

function expectedKind(tag: ExerciseAuthoringTag): "code" | "markdown" {
  return tag === "solution" ? "code" : "markdown";
}

function hasExpectedKind(cell: RawCell, tag: ExerciseAuthoringTag): boolean {
  return cellKind(cell) === expectedKind(tag);
}

// ─── Field derivation ───

/**
 * Title and description for an exercise, taken from a nearby preceding
 * markdown cell. Walks back up to three markdown cells looking for one
 * that contains a heading; stops at non-markdown cells, `exercise`-tagged
 * cells, or authoring-tagged cells.
 *
 * The cell's last heading becomes the title (dropping a leading "Exercise:",
 * which reads naturally in the notebook but is redundant in the progress tree);
 * the remaining prose becomes the description.
 */
function extractTitleFromPrecedingCell(
  cells: RawCell[],
  exerciseIndex: number,
): string | undefined {
  let checked = 0;
  for (let i = exerciseIndex - 1; i >= 0; i--) {
    const cell = cells[i];
    const tags = cellTags(cell);
    if (tags.includes(QUIZ_CHECK_TAG)) {
      continue;
    }
    if (
      tags.includes(EXERCISE_TAG) ||
      EXERCISE_AUTHORING_TAGS.some((t) => tags.includes(t))
    ) {
      break;
    }
    // A quiz sits within a section rather than starting one, so look straight
    // past it for the heading instead of stopping at it.
    if (tags.includes(QUIZ_TAG)) {
      continue;
    }
    if (cellKind(cell) !== "markdown") {
      break;
    }
    const title = extractTitleFromHeader(cellSource(cell));
    if (title) {
      return title;
    }
    if (++checked >= 3) {
      break;
    }
  }
  return undefined;
}

function extractTitleFromHeader(markdown: string): string | undefined {
  const lines = markdown.split(/\r?\n/);
  let headingIndex = -1;
  for (let i = 0; i < lines.length; i++) {
    if (/^\s{0,3}#{1,6}\s+\S/.test(lines[i])) {
      headingIndex = i;
    }
  }
  if (headingIndex < 0) {
    return undefined;
  }

  const title = lines[headingIndex]
    .replace(/^\s{0,3}#{1,6}\s+/, "")
    .replace(/\s+#*\s*$/, "")
    .trim();

  return title;
}
