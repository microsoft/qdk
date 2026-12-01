// Copyright (c) Microsoft Corporation.
// Licensed under the MIT License.

import { log } from "qsharp-lang";
import * as vscode from "vscode";
import type { QuizStateMessage } from "../notebookRenderer/schema.js";
import {
  isRendererToExtensionMessage,
  RENDERER_ID,
} from "../notebookRenderer/schema.js";
import type { LearningService } from "./service.js";

/**
 * Bridges the QDK learning notebook renderer to the extension host.
 *
 * A renderer webview can't execute VS Code commands, so `createRendererMessaging`
 * is the channel out. Everything arriving here is authored notebook content and
 * therefore untrusted: the renderer may request an allowlisted action or send
 * bounded quiz/option IDs for attempt messages. Completion is graded against
 * the loaded question. No notebook prose is forwarded into a chat prompt.
 */
export function registerNotebookRendererMessaging(
  context: vscode.ExtensionContext,
  service: LearningService,
): void {
  const messaging = vscode.notebooks.createRendererMessaging(RENDERER_ID);

  context.subscriptions.push(
    messaging.onDidReceiveMessage(async (event) => {
      const message: unknown = event.message;
      if (!isRendererToExtensionMessage(message)) {
        log.warn(
          "Learning: discarding malformed message from the notebook renderer.",
        );
        return;
      }

      try {
        // Detect only — never `createIfMissing`. This runs on a message a
        // notebook asked for, and `notebookSync.ts` already sets the rule: a
        // notebook-driven event must not materialize a learning workspace
        // behind the learner's back. Authorizing the sender needs a loaded
        // course, so an unstarted workspace simply means "not trusted".
        if (!service.initialized) {
          await service.tryInitialize();
        }

        // Any notebook can carry an output of this MIME type, so a message is
        // only as trustworthy as the file it came from. This proves the file
        // sits where a loaded course says its workbook lives — not that this
        // extension wrote it, since a workspace that already contained a
        // `qdk-learning` folder is loaded as a course. Treat what follows as
        // untrusted either way.
        if (
          !service.initialized ||
          !service.isCourseWorkbook(event.editor.notebook.uri)
        ) {
          log.warn(
            "Learning: ignoring a renderer message from a notebook outside the loaded course.",
          );
          return;
        }

        if (message.type === "qdk-learning/quiz-answered") {
          await service.recordQuizAnswer(
            event.editor.notebook,
            message.quizId,
            message.optionIds,
          );
          return;
        }

        if (message.type === "qdk-learning/quiz-retry") {
          await service.retryQuiz(event.editor.notebook, message.quizId);
          return;
        }

        if (message.type === "qdk-learning/quiz-state-request") {
          await messaging.postMessage(
            {
              type: "qdk-learning/quiz-state",
              rendererId: RENDERER_ID,
              quizId: message.quizId,
              requestId: message.requestId,
              optionIds: await service.getQuizAnswer(
                event.editor.notebook,
                message.quizId,
              ),
            } satisfies QuizStateMessage,
            event.editor,
          );
          return;
        }

        const editor = event.editor;
        if (vscode.window.activeNotebookEditor !== editor) {
          log.debug("Learning: ignoring quiz help from an inactive editor.");
          return;
        }
        const cell = service.getWorkbookQuizCell(
          editor.notebook,
          message.quizId,
        );
        if (!cell) {
          return;
        }
        // Output focus and notebook selection need not arrive together.
        // Match Hint and Explain's current-cell lookup without reopening a tab.
        if (editor.selection.start !== cell.index) {
          editor.selection = new vscode.NotebookRange(
            cell.index,
            cell.index + 1,
          );
        }
        await vscode.commands.executeCommand("workbench.action.chat.open", {
          query: "/qdk-learning Why is that wrong?",
        });
      } catch (e) {
        log.error(`Learning: renderer message "${message.type}" failed`, e);
      }
    }),
  );
}
