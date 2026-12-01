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
  const checkedIds = new Set(optionIds);
  return {
    question: question.prompt.slice(0, 1000),
    multiSelect: question.multiSelect === true,
    correct: isCorrectQuizAnswer(question.options, optionIds),
    choices: question.options.map(({ id, text, correct, explanation }) =>
      checkedIds.has(id)
        ? {
            text: text.slice(0, 500),
            checked: true,
            correct,
            explanation: explanation?.slice(0, 500),
          }
        : { text: text.slice(0, 500), checked: false },
    ),
  };
}
