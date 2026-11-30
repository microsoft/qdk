// Copyright (c) Microsoft Corporation.
// Licensed under the MIT License.

import type { MultipleChoicePayload } from "./schema.js";
import {
  canRestoreQuizAnswer,
  isCorrectQuizAnswer,
  isLearningId,
  RENDERER_ID,
} from "./schema.js";
import {
  appendRichTextElement,
  appendTextElement,
  createActionButton,
  setLiveRegion,
  type RenderContext,
} from "./rendering.js";

let groupId = 0;

export function renderMultipleChoice(
  payload: MultipleChoicePayload,
  element: HTMLElement,
  context: RenderContext,
): { restoreAnswer(optionIds: readonly string[]): void } {
  const root = document.createElement("section");
  root.className = "qdk-learning qdk-learning-card";

  // The band the chemistry course already uses to mark a self-check question,
  // so an interactive question reads as the same thing the collapsible ones
  // were. Decorative: the legend below carries the question for a reader.
  const header = document.createElement("div");
  header.className = "qdk-learning-quiz-header";
  const mark = appendTextElement(
    header,
    "span",
    "qdk-learning-quiz-mark",
    "\u2753",
  );
  mark.setAttribute("aria-hidden", "true");
  appendTextElement(
    header,
    "span",
    "qdk-learning-quiz-label",
    "Check your understanding",
  );
  root.appendChild(header);

  // Fieldset/legend keeps the answer controls grouped for screen readers.
  const fieldset = document.createElement("fieldset");
  fieldset.className = "qdk-learning-options";
  const legend = document.createElement("legend");
  legend.className = "qdk-learning-prompt";
  appendRichTextElement(legend, "span", "", payload.prompt);

  // Said out loud, and inside the legend so a screen reader hears it with the
  // question rather than after it. A learner who assumes one answer would stop
  // at the first correct option and be marked wrong for a question they
  // actually understood.
  if (payload.multiSelect) {
    appendTextElement(
      legend,
      "span",
      "qdk-learning-prompt-hint",
      "Select all that apply.",
    );
  }
  fieldset.appendChild(legend);

  const feedback = appendTextElement(root, "p", "qdk-learning-feedback", "");
  feedback.hidden = true;
  // Focusable but not tab-reachable: a right answer removes the button the
  // learner just pressed, and the verdict is where their attention goes next.
  feedback.tabIndex = -1;
  setLiveRegion(feedback);

  const controls = document.createElement("div");
  controls.className = "qdk-learning-controls";
  const onControlsKeyDown = (event: KeyboardEvent) => {
    // Let Enter activate the button without VS Code also focusing the cell editor.
    if (
      event.key === "Enter" &&
      !event.altKey &&
      !event.ctrlKey &&
      !event.metaKey &&
      !event.shiftKey
    ) {
      event.stopPropagation();
    }
  };
  controls.addEventListener("keydown", onControlsKeyDown);
  context.addDisposable(() =>
    controls.removeEventListener("keydown", onControlsKeyDown),
  );

  const actionList = document.createElement("div");
  actionList.className = "qdk-learning-action-list";
  actionList.hidden = true;

  // Include the payload id when available, plus a counter so two outputs never
  // share a radio group even if a notebook repeats an id.
  const groupName = `qdk-learning-${payload.payloadId ?? "output"}-${groupId++}`;
  const optionViews: OptionView[] = [];
  let interacted = false;
  for (const [index, option] of payload.options.entries()) {
    const letter = optionLetter(index);
    const label = document.createElement("label");
    label.className = "qdk-learning-option";

    const input = document.createElement("input");
    input.type = payload.multiSelect ? "checkbox" : "radio";
    input.name = groupName;
    input.value = option.id;

    // Selecting never grades. Arrow keys move between radios and fire
    // `change`, so grading here would submit whichever option a keyboard
    // user landed on first and disable the rest of the group.
    const onChange = () => {
      interacted = true;
      syncSelectedStates();
      updateCheckButton();
    };
    input.addEventListener("change", onChange);
    context.addDisposable(() => input.removeEventListener("change", onChange));

    const badge = document.createElement("span");
    badge.className = "qdk-learning-option-badge";
    badge.setAttribute("aria-hidden", "true");
    badge.textContent = letter;

    const verdict = document.createElement("span");
    verdict.className = "qdk-learning-verdict qdk-learning-sr-only";

    const body = document.createElement("span");
    body.className = "qdk-learning-option-body";

    appendRichTextElement(
      body,
      "span",
      "qdk-learning-option-text",
      option.text,
    );

    label.append(input, badge, body, verdict);
    fieldset.appendChild(label);
    optionViews.push({ option, input, label, badge, verdict, body, letter });
  }

  const checkButton = document.createElement("button");
  checkButton.type = "button";
  checkButton.textContent = "Check answer";
  checkButton.disabled = true;
  const onCheck = () => evaluateAnswer();
  checkButton.addEventListener("click", onCheck);
  context.addDisposable(() =>
    checkButton.removeEventListener("click", onCheck),
  );

  const tryAgainButton = document.createElement("button");
  tryAgainButton.type = "button";
  tryAgainButton.textContent = "Try again";
  const onTryAgain = () => resetAnswer();
  tryAgainButton.addEventListener("click", onTryAgain);
  context.addDisposable(() =>
    tryAgainButton.removeEventListener("click", onTryAgain),
  );

  // Built once, not per grading: a learner can cycle Check/Try again any number
  // of times, and creating a fresh button each time would retain a detached
  // node and its listener for the life of the output.
  //
  // Held across gradings so the action can name what was picked. The button
  // is only shown after a wrong answer, so this is always the graded set.
  let gradedSelection: string[] = [];
  const whyWrongButton = createActionButton("Why is that wrong?");
  const onWhyWrong = () => {
    // Ids only. The question and the option text are notebook content, and
    // prose from a notebook must not reach a prompt — but an id names the
    // same thing precisely enough for the agent to look it up.
    const posted = context.postMessage({
      type: "qdk-learning/action",
      rendererId: RENDERER_ID,
      actionId: "why-wrong",
      quizId: payload.payloadId,
      optionIds: gradedSelection,
    });

    if (!posted) {
      // Exported HTML has no extension channel, so replace the inert action.
      appendActionUnavailableNote(actionList);
    }
  };
  whyWrongButton.addEventListener("click", onWhyWrong);
  context.addDisposable(() =>
    whyWrongButton.removeEventListener("click", onWhyWrong),
  );

  controls.appendChild(checkButton);

  root.append(fieldset, feedback, controls, actionList);
  element.appendChild(root);

  function evaluateAnswer(submit = true): void {
    interacted = true;
    const selectedIds = new Set(
      optionViews
        .filter((view) => view.input.checked)
        .map((view) => view.option.id),
    );
    const isCorrect = isCorrectQuizAnswer(payload.options, [...selectedIds]);

    // Mark and explain only what the learner picked, until they get it right.
    // Marking an option they did not pick would hand them the answer, leaving
    // `Try again` nothing to offer.
    for (const view of optionViews) {
      const selected = selectedIds.has(view.option.id);
      view.label.dataset.selected = selected ? "true" : "false";
      if (selected) {
        setOptionState(view, view.option.correct ? "correct" : "incorrect");
      }

      if ((selected || isCorrect) && view.option.explanation !== undefined) {
        appendRichTextElement(
          view.body,
          "span",
          "qdk-learning-option-why",
          view.option.explanation,
        );
      }
      view.input.disabled = true;
    }

    feedback.hidden = false;
    feedback.dataset.state = isCorrect ? "correct" : "incorrect";
    feedback.textContent = isCorrect
      ? "Correct!"
      : incorrectMessage(selectedIds);

    actionList.replaceChildren();
    actionList.hidden = true;

    // A right answer ends this attempt. Rerunning the cell starts a fresh one.
    if (isCorrect) {
      controls.replaceChildren();
      controls.hidden = true;
    } else {
      controls.replaceChildren(tryAgainButton);
      showWhyWrongAction(selectedIds);
    }

    if (submit && isLearningId(payload.payloadId)) {
      context.postMessage({
        type: "qdk-learning/quiz-answered",
        rendererId: RENDERER_ID,
        quizId: payload.payloadId,
        optionIds: [...selectedIds],
      });
    }

    // Grading detached the focused Check button, which would otherwise drop
    // focus to the document. Move it to whatever replaced it.
    if (submit) {
      (isCorrect ? feedback : tryAgainButton).focus();
    }
  }

  function resetAnswer(): void {
    interacted = true;
    if (isLearningId(payload.payloadId)) {
      context.postMessage({
        type: "qdk-learning/quiz-retry",
        rendererId: RENDERER_ID,
        quizId: payload.payloadId,
      });
    }
    for (const view of optionViews) {
      view.input.checked = false;
      view.input.disabled = false;
      delete view.label.dataset.state;
      delete view.label.dataset.selected;
      view.badge.textContent = view.letter;
      view.verdict.textContent = "";
      for (const why of Array.from(
        view.body.querySelectorAll(".qdk-learning-option-why"),
      )) {
        why.remove();
      }
    }
    feedback.hidden = true;
    feedback.textContent = "";
    delete feedback.dataset.state;
    actionList.replaceChildren();
    actionList.hidden = true;
    checkButton.disabled = true;
    controls.replaceChildren(checkButton);
    controls.hidden = false;

    // Retrying detaches the Try again button, which is the element the learner
    // just activated, so focus would fall to the document. Send it to the first
    // answer instead: `Check answer` was disabled a line ago and a disabled
    // control cannot take focus, and the first option is where a retry starts
    // anyway. `:focus-within` paints the row, so the position stays visible.
    optionViews[0]?.input.focus();
  }

  function updateCheckButton(): void {
    checkButton.disabled = !optionViews.some((view) => view.input.checked);
  }

  /**
   * Say *how* the answer was wrong.
   *
   * On a multi-select, "having the right idea but missing one" and "picking a
   * wrong one" are different mistakes and deserve different nudges. On a
   * single-select there is only ever one way to be wrong, so the generic line
   * is the honest one.
   */
  function incorrectMessage(selectedIds: Set<string>): string {
    if (!payload.multiSelect) {
      return "Not quite. Review the marked choices, then try again.";
    }

    const missed = optionViews.filter(
      (view) => view.option.correct && !selectedIds.has(view.option.id),
    ).length;
    const wrong = optionViews.filter(
      (view) => !view.option.correct && selectedIds.has(view.option.id),
    ).length;

    if (missed > 0 && wrong === 0) {
      return missed === 1
        ? "Close — everything you picked is right, but one more applies."
        : `Close — everything you picked is right, but ${missed} more apply.`;
    }
    if (wrong > 0 && missed === 0) {
      return wrong === 1
        ? "Not quite — you found them all, but one choice doesn't apply."
        : `Not quite — you found them all, but ${wrong} choices don't apply.`;
    }
    return "Not quite. Review the marked choices, then try again.";
  }

  function syncSelectedStates(): void {
    for (const view of optionViews) {
      view.label.dataset.selected = view.input.checked ? "true" : "false";
    }
  }

  function showWhyWrongAction(selectedIds: Set<string>): void {
    gradedSelection = [...selectedIds];
    actionList.hidden = false;
    actionList.replaceChildren(whyWrongButton);
  }

  return {
    restoreAnswer(optionIds) {
      if (interacted || !canRestoreQuizAnswer(payload, optionIds)) {
        return;
      }
      for (const view of optionViews) {
        view.input.checked = optionIds.includes(view.option.id);
      }
      evaluateAnswer(false);
    },
  };
}

type OptionView = {
  option: MultipleChoicePayload["options"][number];
  input: HTMLInputElement;
  label: HTMLLabelElement;
  badge: HTMLSpanElement;
  verdict: HTMLSpanElement;
  body: HTMLSpanElement;
  letter: string;
};

type OptionState = "correct" | "incorrect";

function setOptionState(view: OptionView, state: OptionState): void {
  view.label.dataset.state = state;
  view.badge.textContent = state === "correct" ? "\u2713" : "\u2717";
  view.verdict.textContent =
    state === "correct" ? "Correct choice" : "Incorrect choice";
}

/**
 * A, B, C… for the option badges.
 *
 * Wraps back to A past 26 rather than carrying into AA: a question with that
 * many options is an authoring problem, not a labelling one.
 */
function optionLetter(index: number): string {
  return String.fromCharCode(65 + (index % 26));
}

function appendActionUnavailableNote(parent: HTMLElement): void {
  parent.replaceChildren();
  appendTextElement(
    parent,
    "span",
    "qdk-learning-action-note",
    "This Copilot action is only available in VS Code.",
  );
}
