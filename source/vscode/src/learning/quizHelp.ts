// Copyright (c) Microsoft Corporation.
// Licensed under the MIT License.

import {
  isCorrectQuizAnswer,
  type MultipleChoicePayload,
} from "../notebookRenderer/schema.js";

/** Project only what the learner can see, not the answer key. */
export function quizHelpContext(
  question: MultipleChoicePayload,
  optionIds: readonly string[],
) {
  const selectedIds = new Set(optionIds);
  return {
    question: question.prompt,
    multiSelect: question.multiSelect === true,
    correct: isCorrectQuizAnswer(question.options, optionIds),
    choices: question.options.map(({ id, text, correct, explanation }) =>
      selectedIds.has(id)
        ? { text, selected: true, correct, explanation }
        : { text, selected: false },
    ),
  };
}
