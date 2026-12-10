// Copyright (c) Microsoft Corporation.
// Licensed under the MIT License.

import { log } from "qsharp-lang";
import { getExerciseSources } from "qsharp-lang/katas-md";
import * as vscode from "vscode";
import { FullProgramConfig, getProgramForDocument } from "../programConfig.js";
import { getVenvInFolder } from "../pythonEnvs.js";
import {
  canRestoreQuizAnswer,
  isCorrectQuizAnswer,
  isLearningId,
  isQuizAnswerState,
  isQuizOptionIds,
  isRecord,
  MIME_TYPE,
  parseLearningPayload,
  type MultipleChoicePayload,
} from "../notebookRenderer/schema.js";
import { ProgramRunStatus, runProgram } from "../run.js";
import { EventType, sendTelemetryEvent } from "../telemetry.js";
import { createCourseProvider, toDescriptor } from "./courseProvider.js";
import {
  isNotebookCourse,
  notebookCellId,
  sourceNotebookUri,
  workbookUri,
} from "./courseLayout.js";
import { promptInstallPythonExtensions } from "./python/extensionUtils.js";
import {
  materializeCourseWorkbooks,
  rematerializeUnitWorkbook,
} from "./python/materialization.js";
import {
  KATAS_COURSE_ID,
  LEARNING_FILE,
  LEARNING_WORKSPACE_DETECTED_CONTEXT,
  LEARNING_WORKSPACE_FOLDER,
  LEARNING_WORKSPACE_RELATIVE_PATH,
} from "./constants.js";
import { ensureParentDir, uriExists } from "./fsUtils.js";
import { quizHelpContext } from "./quizHelp.js";
import type {
  ActionGroup,
  ActivityContent,
  ActivityLocation,
  ActivityProgress,
  CatalogCourse,
  CatalogExercise,
  CatalogActivity,
  CatalogUnit,
  CourseDescriptor,
  CurrentActivity,
  ExerciseContent,
  HintContext,
  LearningState,
  LessonExampleContent,
  LessonTextContent,
  NavigationResult,
  OverallProgress,
  PrimaryAction,
  ProgressFileData,
  RunResult,
  SolutionCheckResult,
  TelemetrySource,
  UnitProgress,
  UnitSummary,
  NotebookCatalogCourse,
  NotebookCatalogUnit,
  CodeCellContent,
  QuizContent,
} from "./types.js";

/**
 * How many times {@link LearningService.tryInitialize} will re-evaluate after
 * waiting on an in-flight attempt that couldn't satisfy it.
 *
 * Bounded so that a steady stream of detect-only probes can't keep a caller
 * that needs creation looping forever.
 */
const MAX_INIT_ATTEMPTS = 3;

/** Returns the first open workspace folder URI, or `undefined`. */
export function resolveNewWorkspaceRoot(): vscode.Uri | undefined {
  const folders = vscode.workspace.workspaceFolders;
  if (!folders || folders.length === 0) {
    return undefined;
  }
  return folders[0].uri;
}

/**
 * Detect an existing learning workspace by scanning all open workspace
 * folders for a `qdk-learning.json` file.
 *
 * Returns `undefined` if no learning workspace can be found.
 */
export async function detectLearningWorkspace(): Promise<
  LearningWorkspaceInfo | undefined
> {
  for (const folder of vscode.workspace.workspaceFolders ?? []) {
    const learningFile = vscode.Uri.joinPath(folder.uri, LEARNING_FILE);
    if (!(await uriExists(learningFile))) {
      continue;
    }

    const learningContentRoot = vscode.Uri.joinPath(
      folder.uri,
      LEARNING_WORKSPACE_RELATIVE_PATH,
    );
    return {
      workspaceRoot: folder.uri,
      learningContentRoot,
      learningFile,
    };
  }

  return undefined;
}

interface LearningWorkspaceInfo {
  /** The workspace folder that contains `qdk-learning.json`. */
  workspaceRoot: vscode.Uri;
  /** The learning content folder, resolved from the well-known folder name. */
  learningContentRoot: vscode.Uri;
  /** Path to `qdk-learning.json`. */
  learningFile: vscode.Uri;
}

/** All state that exists only while a learning workspace is loaded. */
interface WorkspaceState extends LearningWorkspaceInfo {
  /** Every course found at load time, keyed by course id. */
  courses: Map<string, CatalogCourse>;
  progressData: ProgressFileData;
}

export class LearningService {
  private workspace: WorkspaceState | undefined;

  private readonly _onDidChangeState = new vscode.EventEmitter<LearningState>();
  readonly onDidChangeState = this._onDidChangeState.event;

  private readonly _onDidChangeProgress = new vscode.EventEmitter<
    OverallProgress | undefined
  >();
  readonly onDidChangeProgress = this._onDidChangeProgress.event;

  private _progressFileWatcher: vscode.FileSystemWatcher | undefined;
  private _jupyterEnvSubscription: vscode.Disposable | undefined;
  private _writingProgress = false;
  private _writeQueue: Promise<void> = Promise.resolve();
  private _initPromise: Promise<boolean> | undefined;
  /** Whether {@link _initPromise} was started with `createIfMissing`. */
  private _initCreates = false;
  private _workbookSaveQueue: Promise<void> = Promise.resolve();
  private _closeStaleTabsRequest = 0;
  private readonly _disposables: vscode.Disposable[] = [];
  private _progressLoadingError: string | undefined;

  constructor(private readonly extensionUri: vscode.Uri) {
    // Navigating away from an activity leaves its file behind. Close those
    // tabs here rather than in the lesson panel, which isn't shown for every
    // course kind.
    this._disposables.push(
      this.onDidChangeState(() => {
        void this.closeStaleEditorTabs(this.getCurrentCodeFileUri());
      }),
    );
  }

  get initialized(): boolean {
    return this.workspace !== undefined;
  }

  /** Non-null when the progress file is corrupt and blocks initialization. */
  get progressLoadingError(): string | undefined {
    return this._progressLoadingError;
  }

  get learningContentRoot(): vscode.Uri {
    return this.requireWorkspace().learningContentRoot;
  }

  /** The workspace folder that owns the learning content. */
  get workspaceFolder(): vscode.Uri {
    return this.requireWorkspace().workspaceRoot;
  }

  async getJupyterEnvironmentPath(
    courseId: string,
  ): Promise<{ id: string; path: string } | undefined> {
    const ws = this.requireWorkspace();
    const saved = ws.progressData.pythonEnvironments[courseId];
    if (saved) {
      if (await uriExists(vscode.Uri.file(saved.path))) {
        return saved;
      }
      log.info(
        `Persisted venv at ${saved.path} no longer exists; falling back to discovery.`,
      );
    }
    return await getVenvInFolder(ws.workspaceRoot);
  }

  /**
   * Try to initialize the service. Returns `true` when ready, `false`
   * when no learning workspace could be found (or created).
   *
   * Detects an existing `qdk-learning.json` on disk. When
   * `createIfMissing` is set, bootstraps a new workspace in the first
   * open folder instead of returning `false`.
   *
   * Safe to call multiple times — concurrent calls are coalesced and
   * subsequent calls after success return immediately. Gives up after
   * {@link MAX_INIT_ATTEMPTS} rounds of waiting on other callers' attempts.
   */
  async tryInitialize(options?: {
    createIfMissing?: boolean;
  }): Promise<boolean> {
    const create = options?.createIfMissing === true;

    for (let attempt = 1; attempt <= MAX_INIT_ATTEMPTS; attempt++) {
      if (this.workspace) {
        return true;
      }

      const inFlight = this._initPromise;
      if (!inFlight) {
        const succeeded = await this.startInitialize(create);
        if (!succeeded && create) {
          log.warn(
            "Unable to create a QDK Learning workspace: no workspace folder is open.",
          );
        }
        return succeeded;
      }

      // Joining an in-flight attempt is only sound when that attempt is at
      // least as capable as what this caller needs. A detect-only attempt
      // can't satisfy a caller that asked for creation. Whoever started the
      // attempt reports its failure, so don't warn again here.
      if (this._initCreates || !create) {
        return await inFlight;
      }

      // Let the weaker attempt finish rather than starting a second one
      // alongside it, which would materialize the same files twice. Then loop:
      // by that point it may have found a workspace, or another caller may
      // have started a creating attempt worth joining. Re-evaluating is what
      // keeps concurrent callers from each launching their own attempt.
      await inFlight.catch(() => false);
      log.warn(
        `QDK Learning workspace initialization attempt ${attempt} of ` +
          `${MAX_INIT_ATTEMPTS} did not produce a workspace; retrying.`,
      );
    }

    log.warn(
      `Giving up on initializing a QDK Learning workspace after ` +
        `${MAX_INIT_ATTEMPTS} attempts.`,
    );
    return false;
  }

  /**
   * Begin the one and only in-flight initialization attempt, publishing it
   * so concurrent callers coalesce onto it instead of starting their own.
   */
  private startInitialize(create: boolean): Promise<boolean> {
    const attempt = this.detectAndLoadWorkspace({
      createIfMissing: create,
    }).finally(() => {
      // Only retract our own attempt: a later one may already have replaced it.
      if (this._initPromise === attempt) {
        this._initPromise = undefined;
        this._initCreates = false;
      }
    });
    this._initPromise = attempt;
    this._initCreates = create;
    return attempt;
  }

  dispose(): void {
    if (this.workspace) {
      this.saveProgress().catch((err) => {
        vscode.window.showWarningMessage(
          `Could not save learning progress: ${
            err instanceof Error ? err.message : String(err)
          }`,
        );
      });
    }
    this._onDidChangeState.dispose();
    this._onDidChangeProgress.dispose();
    this._progressFileWatcher?.dispose();
    this._jupyterEnvSubscription?.dispose();
    for (const d of this._disposables) {
      d.dispose();
    }
  }

  /** Force a fresh progress reload from disk. */
  async refresh(): Promise<void> {
    if (this.workspace) {
      await this.reloadProgress();
    }
  }

  /** The current position in the learning workspace. */
  get position(): ActivityLocation {
    return this.requireWorkspace().progressData.position;
  }

  /** Resolves the current position into a rich object with
   * titles and content for rendering. */
  getCurrentActivity(): CurrentActivity {
    const pos = this.position;
    const kata = this.findUnit(pos.unitId);
    const activity = kata.activities.find((s) => s.id === pos.activityId)!;
    return {
      location: pos,
      unitTitle: kata.title,
      activityTitle: activity.title,
      content: this.resolveActivityContent(pos, kata, activity),
    };
  }

  /** Full snapshot of position, available actions, and progress.
   * The payload sent to the webview. */
  getState(): LearningState {
    return {
      course: this.getActiveCourseInfo(),
      position: this.getCurrentActivity(),
      actions: this.getAvailableActions(),
      progress: this.getProgress(),
    };
  }

  async next(source: TelemetrySource): Promise<NavigationResult> {
    const ws = this.requireWorkspace();
    this.setCourseSelected();
    const currentPos = ws.progressData.position;
    const nextPos = this.nextActivity(currentPos);

    // Auto-mark lesson activities complete when moving forward
    const oldKata = this.findUnit(currentPos.unitId);
    const oldActivity = oldKata.activities.find(
      (s) => s.id === currentPos.activityId,
    );
    if (oldActivity?.type === "lesson") {
      this.markComplete(currentPos);
    }

    const hasNext = !!nextPos;

    if (hasNext) {
      ws.progressData.position = nextPos;
    }

    await this.saveProgress();
    this._onDidChangeState.fire(this.getState());
    this.sendActivityActionTelemetry("navigate", source);

    return { moved: hasNext };
  }

  async previous(source: TelemetrySource): Promise<NavigationResult> {
    const ws = this.requireWorkspace();
    this.setCourseSelected();
    const prevPos = this.previousActivity(ws.progressData.position);
    if (!prevPos) {
      return { moved: false };
    }

    ws.progressData.position = prevPos;
    await this.saveProgress();
    this._onDidChangeState.fire(this.getState());
    this.sendActivityActionTelemetry("navigate", source);
    return { moved: true };
  }

  async goTo(
    location: { unitId: string; activityId?: string }, // Specifically omits courseId - caller should handle
    source?: TelemetrySource,
  ): Promise<LearningState> {
    const ws = this.requireWorkspace();
    this.setCourseSelected();
    const course = this.activeCourse;
    const unit = course.units.find((u) => u.id === location.unitId);
    if (!unit || unit.activities.length === 0) {
      throw new Error(`Position not found: ${location.unitId}`);
    }
    const activity = location.activityId
      ? unit.activities.find((s) => s.id === location.activityId)
      : unit.activities[0];
    if (!activity) {
      throw new Error(
        `Position not found: ${location.unitId} activity ${location.activityId}`,
      );
    }
    ws.progressData.position = {
      courseId: course.id,
      unitId: location.unitId,
      activityId: activity.id,
    };
    await this.saveProgress();
    const state = this.getState();
    this._onDidChangeState.fire(state);
    if (source) {
      this.sendActivityActionTelemetry("navigate", source);
    }
    return state;
  }

  /**
   * Navigate to the activity backed by the given notebook cell.
   * Returns `true` when the cell belongs to an activity.
   * Only meaningful for python-notebook courses.
   *
   * Updates the position silently — does **not** fire the state-change
   * event, so the lesson panel won't pop up or rearrange the editor layout.
   */
  async goToActivityByCellId(
    cellId: string,
    source?: TelemetrySource,
  ): Promise<boolean> {
    if (!isNotebookCourse(this.activeCourse)) {
      return false;
    }
    const unit = this.findUnit(this.position.unitId);
    const activity = unit.activities.find((a) => a.id === cellId);
    if (!activity) {
      return false;
    }
    // Only move if we're not already on this exercise.
    if (this.position.activityId === activity.id) {
      return true;
    }

    const ws = this.requireWorkspace();
    ws.progressData.position = {
      courseId: this.activeCourse.id,
      unitId: unit.id,
      activityId: activity.id,
    };
    await this.saveProgress();
    if (source) {
      this.sendActivityActionTelemetry("navigate", source);
    }
    return true;
  }

  /**
   * Mark an execution-completed activity with the given cell ID as complete.
   * Quizzes complete only through {@link recordQuizAnswer}.
   * Returns `true` if the exercise was found and marked (or already complete).
   * Fires the state-change event so the treeview updates.
   */
  async markActivityCompleteByCellId(cellId: string): Promise<boolean> {
    if (!isNotebookCourse(this.activeCourse)) {
      return false;
    }
    const unit = this.findUnit(this.position.unitId);
    const exercise = unit.activities.find((e) => e.id === cellId);
    if (exercise?.type === "quiz") {
      return false;
    }
    if (!exercise) {
      log.warn(`Unable to find exercise corresponding to cell ${cellId}`);
      return false;
    }
    const location: ActivityLocation = {
      courseId: this.activeCourse.id,
      unitId: unit.id,
      activityId: exercise.id,
    };
    if (this.isComplete(location)) {
      return true;
    }
    this.markComplete(location);
    await this.saveProgress();
    this._onDidChangeState.fire(this.getState());
    return true;
  }

  /** Save the checked answer and complete the quiz-cell activity only if correct. */
  async recordQuizAnswer(
    workbook: vscode.NotebookDocument,
    quizId: string,
    optionIds: string[],
  ): Promise<boolean> {
    const matched = this.resolveWorkbookQuiz(workbook, quizId);
    if (!matched) {
      return false;
    }
    const { location, question } = matched;
    if (!canRestoreQuizAnswer(question, optionIds)) {
      log.warn(`Learning: ignoring invalid choices for quiz "${quizId}".`);
      return false;
    }
    const ws = this.requireWorkspace();
    ws.progressData.quizAnswers ??= {};
    ws.progressData.quizAnswers[this.completionKey(location)] = {
      quizId,
      optionIds: [...optionIds],
    };
    const correct = isCorrectQuizAnswer(question.options, optionIds);
    if (correct && !this.isComplete(location)) {
      this.markComplete(location);
    }
    // A checked answer can arrive after navigation has started. Save it
    // without moving the learner back to the sending workbook.
    const position = ws.progressData.position;
    if (
      vscode.window.activeNotebookEditor?.notebook === workbook &&
      position.courseId === location.courseId &&
      position.unitId === location.unitId
    ) {
      ws.progressData.position = location;
    }
    await this.saveProgress();
    this._onDidChangeState.fire(this.getState());
    return correct;
  }

  /** Read compatible checked choices without grading again for completion. */
  getQuizAnswer(
    workbook: vscode.NotebookDocument,
    quizId: string,
  ): string[] | undefined {
    const matched = this.resolveWorkbookQuiz(workbook, quizId);
    return matched
      ? this.readSavedQuizAnswer(matched.location, matched.question)
      : undefined;
  }

  /** Get chat context for the selected learner cell, without updating progress. */
  getQuizHelpContext(cell: vscode.NotebookCell) {
    const workbook = cell.notebook;
    if (workbook.isClosed) {
      return undefined;
    }
    const resolved = this.resolveWorkbookLocation(workbook.uri);
    const activity = resolved?.unit.activities.find(
      (entry) => entry.type === "quiz" && entry.id === cell.metadata.id,
    );
    if (!resolved || !activity) {
      return undefined;
    }
    const question = this.readQuizCellOutput(cell);
    if (!question) {
      return undefined;
    }
    const optionIds = this.readSavedQuizAnswer(
      {
        courseId: resolved.course.id,
        unitId: resolved.unit.id,
        activityId: activity.id,
      },
      question,
    );
    return optionIds ? quizHelpContext(question, optionIds) : undefined;
  }

  getWorkbookQuizCell(
    workbook: vscode.NotebookDocument,
    quizId: string,
  ): vscode.NotebookCell | undefined {
    return this.resolveWorkbookQuiz(workbook, quizId)?.cell;
  }

  private readSavedQuizAnswer(
    location: ActivityLocation,
    question: MultipleChoicePayload,
  ): string[] | undefined {
    const ws = this.requireWorkspace();
    const saved = ws.progressData.quizAnswers?.[this.completionKey(location)];
    if (saved === undefined) {
      return undefined;
    }
    if (
      !isQuizAnswerState(saved) ||
      saved.quizId !== question.payloadId ||
      !canRestoreQuizAnswer(question, saved.optionIds)
    ) {
      log.warn(
        `Learning: ignoring an incompatible saved answer for quiz "${question.payloadId}".`,
      );
      return undefined;
    }
    return [...saved.optionIds];
  }

  /** Try again discards the checked answer for the quiz in the sending workbook. */
  async retryQuiz(
    workbook: vscode.NotebookDocument,
    quizId: string,
  ): Promise<void> {
    const matched = this.resolveWorkbookQuiz(workbook, quizId);
    if (!matched) {
      return;
    }
    const answers = this.requireWorkspace().progressData.quizAnswers;
    const key = this.completionKey(matched.location);
    if (answers && key in answers) {
      delete answers[key];
      await this.saveProgress();
    }
  }

  private resolveWorkbookQuiz(
    workbook: vscode.NotebookDocument,
    quizId: string,
  ):
    | {
        location: ActivityLocation;
        question: MultipleChoicePayload;
        cell: vscode.NotebookCell;
      }
    | undefined {
    const resolved = this.workspace
      ? this.resolveWorkbookLocation(workbook.uri)
      : undefined;
    if (!resolved) {
      log.warn(
        "Learning: ignoring a quiz answer outside a loaded course workbook.",
      );
      return undefined;
    }
    const { course, unit } = resolved;
    let matched:
      | {
          cell: vscode.NotebookCell;
          activityId: string;
          question: MultipleChoicePayload;
        }
      | undefined;
    for (const cell of workbook.getCells()) {
      const activity = unit.activities.find(
        (entry) => entry.type === "quiz" && entry.id === cell.metadata.id,
      );
      if (!activity) {
        continue;
      }
      const question = this.readQuizCellOutput(cell);
      if (!question || question.payloadId !== quizId) {
        continue;
      }
      if (matched) {
        log.warn(
          `Learning: ignoring ambiguous quiz ID "${quizId}" in this workbook.`,
        );
        return undefined;
      }
      matched = { cell, activityId: activity.id, question };
    }
    if (!matched) {
      log.warn(
        `Learning: ignoring unknown quiz "${quizId}" in unit "${unit.id}".`,
      );
      return undefined;
    }
    const { activityId, cell, question } = matched;
    const location: ActivityLocation = {
      courseId: course.id,
      unitId: unit.id,
      activityId,
    };
    return { location, question, cell };
  }

  private readQuizCellOutput(
    cell: vscode.NotebookCell,
  ): MultipleChoicePayload | undefined {
    let question: MultipleChoicePayload | undefined;
    try {
      for (const output of cell.outputs) {
        for (const item of output.items) {
          if (item.mime !== MIME_TYPE) {
            continue;
          }
          const payload = parseLearningPayload(
            JSON.parse(new TextDecoder().decode(item.data)),
          );
          if (
            !isLearningId(payload.payloadId) ||
            question !== undefined ||
            payload.options.length < 2 ||
            !isQuizOptionIds(payload.options.map((option) => option.id))
          ) {
            throw new Error(
              "expected one quiz output with valid question and option IDs",
            );
          }
          question = payload;
        }
      }
    } catch (error) {
      log.warn(
        `Learning: ignoring malformed quiz outputs in cell ${cell.index + 1}: ${String(error)}`,
      );
      return undefined;
    }
    return question;
  }

  /**
   * Move the current position to the unit backing the given workbook URI,
   * so that unit-scoped UI (hint status bar items, notebook toolbar actions,
   * completion tracking) applies to the notebook the learner is looking at.
   *
   * Returns `true` when the URI belongs to a known course workbook, whether
   * or not the position actually had to move.
   */
  async syncToWorkbook(uri: vscode.Uri): Promise<boolean> {
    if (!this.workspace) {
      return false;
    }
    const resolved = this.resolveWorkbookLocation(uri);
    if (!resolved) {
      return false;
    }
    const { course, unit } = resolved;

    // Compare on the unit and never the activity: commands navigate to a
    // specific activity and *then* open its notebook, so re-deriving the
    // activity here would undo that. The guard is also what terminates the
    // open-notebook -> active-editor-change -> sync feedback loop.
    const pos = this.position;
    if (pos.courseId === course.id && pos.unitId === unit.id) {
      return true;
    }

    this.workspace.progressData.position = this.firstIncompleteInUnit(
      course,
      unit,
    );
    await this.saveProgress();
    this._onDidChangeState.fire(this.getState());
    return true;
  }

  /** True when the URI is one of the loaded course's learner workbooks. */
  isCourseWorkbook(uri: vscode.Uri): boolean {
    return (
      this.workspace !== undefined &&
      this.resolveWorkbookLocation(uri) !== undefined
    );
  }

  /**
   * Save a course workbook after any earlier save for the same document.
   * Returns false when the document is not a course workbook or could not save.
   */
  private async saveCourseWorkbook(
    notebook: vscode.NotebookDocument,
  ): Promise<boolean> {
    if (!this.isCourseWorkbook(notebook.uri)) {
      return false;
    }

    const previous = this._workbookSaveQueue.catch((e) => {
      log.warn(`Previous learning workbook save failed: ${String(e)}`);
    });
    let saved = true;
    const current = previous.then(async () => {
      // VS Code updates isDirty after notebook-change listeners return.
      await new Promise<void>((resolve) => setTimeout(resolve, 0));
      if (!notebook.isDirty) {
        return;
      }
      try {
        await notebook.save();
        saved = !notebook.isDirty;
        if (!saved) {
          log.warn(`Could not save learning workbook ${notebook.uri.fsPath}.`);
        }
      } catch (e) {
        saved = false;
        log.warn(
          `Could not save learning workbook ${notebook.uri.fsPath}: ${String(e)}`,
        );
      }
    });
    this._workbookSaveQueue = current;

    await current;
    return saved;
  }

  /**
   * Resolve a `*.workbook.ipynb` URI to the course and unit that own it.
   * Only python-notebook courses have workbooks.
   *
   * Purely in-memory: every course is already loaded by `loadWorkspace`,
   * so this is a handful of string comparisons and cheap enough to run on
   * every active-editor change.
   */
  private resolveWorkbookLocation(
    uri: vscode.Uri,
  ): { course: NotebookCatalogCourse; unit: NotebookCatalogUnit } | undefined {
    const target = uri.toString();
    for (const course of this.requireWorkspace().courses.values()) {
      if (!isNotebookCourse(course) || !course.sourceDir) {
        continue;
      }
      for (const unit of course.units) {
        const workbook = workbookUri(unit);
        if (workbook.toString() === target) {
          return { course, unit };
        }
      }
    }
    return undefined;
  }

  /**
   * The first activity in a unit that has not been completed, or the unit's
   * first activity when everything in it is already done.
   */
  private firstIncompleteInUnit(
    course: CatalogCourse,
    unit: CatalogUnit,
  ): ActivityLocation {
    for (const activity of unit.activities) {
      const location: ActivityLocation = {
        courseId: course.id,
        unitId: unit.id,
        activityId: activity.id,
      };
      if (!this.isComplete(location)) {
        return location;
      }
    }
    return {
      courseId: course.id,
      unitId: unit.id,
      activityId: unit.activities[0]?.id ?? "",
    };
  }

  /**
   * Returns `true` if the given cell ID corresponds to an activity in the
   * current unit (optionally, of a particular type).
   */
  isActivityCellId(cellId: string, type?: CatalogActivity["type"]): boolean {
    if (!isNotebookCourse(this.activeCourse)) {
      return false;
    }
    const unit = this.findUnit(this.position.unitId);
    return (
      unit.activities.some(
        (ex) => (!type || ex.type === type) && notebookCellId(ex) === cellId,
      ) ?? false
    );
  }

  /**
   * Build a CurrentActivity for the given notebook cell.
   */
  getLearningStateForCell(
    cellId: string,
    cellText: string,
    notebookUri: vscode.Uri,
  ): LearningState | undefined {
    const resolved = this.resolveWorkbookLocation(notebookUri);
    if (!resolved) {
      return undefined;
    }
    const { course, unit } = resolved;

    const activity = unit.activities.find((entry) => entry.id === cellId);

    let content: ActivityContent;
    if (activity?.type === "exercise") {
      content = {
        type: "exercise",
        id: cellId,
        title: activity.title,
        description: activity.description,
        filePath: `${notebookUri}#${cellId}`,
        isComplete: false,
        hasMultipleSolutions: activity.solutionCodes.length > 1,
      } satisfies ExerciseContent;
    } else if (activity?.type === "code-cell") {
      content = { type: "code-cell", id: cellId, title: activity.title };
    } else if (activity?.type === "quiz") {
      content = { type: "quiz", id: activity.id, title: activity.title };
    } else {
      content = {
        type: "lesson-text",
        content: cellText,
      } satisfies LessonTextContent;
    }

    const location: ActivityLocation = {
      courseId: course.id,
      unitId: unit.id,
      activityId: activity?.id ?? cellId,
    };

    const position = {
      location,
      unitTitle: unit.title,
      activityTitle: activity?.title ?? cellId,
      content,
    };

    const progress = this.getCourseProgress(course.id);

    return {
      course: { id: course.id, title: course.title, kind: course.kind },
      position,
      progress,
      actions: [], // Won't be consumed anyway
    };
  }

  /**
   * The notebook cell ID backing the current activity — the inverse of
   * {@link goToActivityByCellId}. `undefined` when the course isn't a
   * python-notebook course or the activity has no associated cell.
   */
  getCurrentExerciseCellId(): string | undefined {
    if (!isNotebookCourse(this.activeCourse)) {
      return undefined;
    }
    const { activity } = this.findCurrentActivity();
    return notebookCellId(activity);
  }

  /** Enumerate all available courses. */
  getCourses(): CourseDescriptor[] {
    return [...this.requireWorkspace().courses.values()].map(toDescriptor);
  }

  /** The id of the currently-active course. */
  getActiveCourseId(): string {
    // Don't do the extra work that this.activeCourse.id would require
    return this.requireWorkspace().progressData.position.courseId;
  }

  /** Compact info about the active course for serialization to chat tools. */
  getActiveCourseInfo(): Pick<CourseDescriptor, "id" | "title" | "kind"> {
    const course = this.activeCourse;
    return { id: course.id, title: course.title, kind: course.kind };
  }

  /** True once the user has explicitly picked a course. */
  hasUserSelectedCourse(): boolean {
    const ws = this.workspace;
    if (!ws) return false;
    // Missing field (legacy files) → treat as selected.
    return ws.progressData.courseSelected !== false;
  }

  /** Persist the fact that the user has engaged with a course. */
  async setCourseSelectedAndSave(): Promise<void> {
    const old = this.setCourseSelected();
    if (old === true) return;
    await this.saveProgress();
    this.emitProgress();
  }

  private setCourseSelected(): boolean | undefined {
    const ws = this.requireWorkspace();
    const old = ws.progressData.courseSelected;
    ws.progressData.courseSelected = true;
    return old;
  }

  /**
   * Switch the active course, creating its learner-editable files if they
   * don't exist yet, then move the position to the first incomplete
   * activity, persist, and fire change events.
   */
  async switchCourse(
    courseId: string,
    source?: TelemetrySource,
  ): Promise<LearningState> {
    const ws = this.requireWorkspace();
    const course = this.requireCourse(ws, courseId);
    this.setCourseSelected();
    // Idempotent: existing workbooks are left alone, so this only writes
    // files the first time the learner opens the course.
    // Note: if materializing fails, you basically have to reload the window.
    // That should be rare enough not to matter.
    await this.materializeCourse(ws, course);
    if (isNotebookCourse(course)) {
      await promptInstallPythonExtensions();
    }
    ws.progressData.position = this.firstIncompletePosition(course);
    await this.saveProgress();
    const state = this.getState();
    this._onDidChangeState.fire(state);
    if (source) {
      this.sendActivityActionTelemetry("navigate", source);
    }
    return state;
  }

  /**
   * The first activity in a course that has not been completed, or the
   * course's first activity when everything is already complete.
   */
  private firstIncompletePosition(course: CatalogCourse): ActivityLocation {
    for (const unit of course.units) {
      const location = this.firstIncompleteInUnit(course, unit);
      // We need to check this since firstIncompleteInUnit will return
      // the first activity if all activities are complete
      if (!this.isComplete(location)) {
        return location;
      }
    }
    const first = course.units[0];
    return {
      courseId: course.id,
      unitId: first?.id ?? "",
      activityId: first?.activities[0]?.id ?? "",
    };
  }

  listUnits(): UnitSummary[] {
    const course = this.activeCourse;
    let foundFirstIncomplete = false;

    return course.units.map((kata) => {
      const activityCount = kata.activities.length;
      let completedCount = 0;
      for (const activity of kata.activities) {
        if (
          this.findCompletion({
            courseId: course.id,
            unitId: kata.id,
            activityId: activity.id,
          })
        ) {
          completedCount++;
        }
      }

      let firstIncomplete = false;
      if (completedCount < activityCount && !foundFirstIncomplete) {
        foundFirstIncomplete = true;
        firstIncomplete = true;
      }

      return {
        id: kata.id,
        title: kata.title,
        activityCount,
        completedCount,
        firstIncomplete,
      };
    });
  }

  getProgress(): OverallProgress {
    return this.computeProgress(this.activeCourse);
  }

  /**
   * Compute progress for an arbitrary course. Does **not** change the active
   * course or position. Used to populate per-course progress badges in the
   * tree view.
   */
  getCourseProgress(courseId: string): OverallProgress {
    const ws = this.requireWorkspace();
    return this.computeProgress(this.requireCourse(ws, courseId));
  }

  private computeProgress(course: CatalogCourse): OverallProgress {
    const ws = this.requireWorkspace();
    let totalActivities = 0;
    let completedActivities = 0;

    const units: UnitProgress[] = course.units.map((k) => {
      const activities: ActivityProgress[] = k.activities.map((s) => {
        const completion = this.findCompletion({
          courseId: course.id,
          unitId: k.id,
          activityId: s.id,
        });
        return {
          id: s.id,
          title: s.title,
          type: s.type,
          isComplete: completion != null,
          completedAt: completion?.completedAt,
        };
      });
      const completed = activities.filter((a) => a.isComplete).length;
      totalActivities += activities.length;
      completedActivities += completed;
      return {
        id: k.id,
        title: k.title,
        total: activities.length,
        completed,
        activities,
      };
    });

    return {
      units,
      currentPosition:
        ws.progressData.position.courseId === course.id
          ? ws.progressData.position
          : this.firstIncompletePosition(course),
      stats: { totalActivities, completedActivities },
    };
  }

  /** Returns hints and solution explanation for the given exercise, or `undefined` if none exist. */
  getHintContext(
    location: ActivityLocation,
    source?: TelemetrySource,
  ): HintContext | undefined {
    const exercise = this.resolveExerciseAt(location);
    if (source) {
      // Inlined from sendActivityActionTelemetry
      sendTelemetryEvent(
        EventType.LearningActivityAction,
        { action: "hint", activityType: exercise.type, source },
        {},
      );
    }

    const hints = exercise.hints;
    const solutionExplanation = exercise.solutionExplanation;

    if (hints.length === 0 && solutionExplanation.length === 0) {
      return undefined;
    }

    return { hints, solutionExplanation };
  }

  getAllSolutions(
    location: ActivityLocation,
    source?: TelemetrySource,
  ): string[] {
    const exercise = this.resolveExerciseAt(location);
    if (source) {
      sendTelemetryEvent(
        EventType.LearningActivityAction,
        { action: "solution", activityType: exercise.type, source },
        {},
      );
    }

    return exercise.solutionCodes;
  }

  getExerciseFileUri(): vscode.Uri {
    const exercise = this.resolveExercise();
    return this.exerciseFileUri(this.position.unitId, exercise.id);
  }

  /** URI of the user's working copy of a specific exercise. */
  private exerciseFileUri(unitId: string, exerciseId: string): vscode.Uri {
    return vscode.Uri.joinPath(
      this.requireWorkspace().learningContentRoot,
      "exercises",
      unitId,
      `${exerciseId}.qs`,
    );
  }

  getExampleFileUri(): vscode.Uri {
    const { unit, activity } = this.findCurrentActivity();
    if (activity.type !== "lesson" || !activity.example) {
      throw new Error("Current activity is not an example");
    }
    return this.exampleFileUri(unit.id, activity.example.id);
  }

  /** URI of the user's working copy of a specific example. */
  private exampleFileUri(unitId: string, exampleId: string): vscode.Uri {
    return vscode.Uri.joinPath(
      this.requireWorkspace().learningContentRoot,
      "examples",
      unitId,
      `${exampleId}.qs`,
    );
  }

  async readUserCode(): Promise<string> {
    const uri = this.getCurrentCodeFileUri();
    if (!uri) {
      throw new Error("Current activity has no associated code file.");
    }
    await this.saveOpenDocument(uri);
    const bytes = await vscode.workspace.fs.readFile(uri);
    return new TextDecoder().decode(bytes);
  }

  /**
   * Save the document to disk if it's open and has unsaved edits. Returns
   * `false` if the document is still dirty afterwards (the save didn't
   * complete), so callers can avoid overwriting a file the editor would
   * clobber back.
   */
  private async saveOpenDocument(uri: vscode.Uri): Promise<boolean> {
    const doc = vscode.workspace.textDocuments.find(
      (d) => d.uri.toString() === uri.toString(),
    );
    if (!doc?.isDirty) {
      return true;
    }
    await doc.save();
    return !doc.isDirty;
  }

  async markExampleRun(): Promise<void> {
    const location = this.requireWorkspace().progressData.position;
    this.markComplete(location);
    await this.saveProgress();
    this._onDidChangeState.fire(this.getState());
  }

  getCurrentCodeFileUri(): vscode.Uri | undefined {
    // Python-notebook courses: the "code" is the notebook itself.
    const course = this.activeCourse;
    if (isNotebookCourse(course)) {
      const unit = this.findCourseUnit(course, this.position.unitId);
      return workbookUri(unit);
    }
    const { activity } = this.findCurrentActivity();
    if (activity.type === "exercise") {
      return this.getExerciseFileUri();
    }
    if (activity.type === "lesson" && activity.example) {
      return this.getExampleFileUri();
    }
    return undefined;
  }

  /**
   * Reset the current exercise to its original state and clear its
   * completion status. For python-notebook courses this restores just the
   * current cell.
   */
  async resetExercise(source?: TelemetrySource): Promise<void> {
    await this.resetExerciseAt(
      this.requireWorkspace().progressData.position,
      source,
    );
  }

  /**
   * Reset the exercise at {@link location} and clear its completion — one
   * `.qs` file for Q# courses, or one cell for notebook courses. Lets
   * editor-aware callers target the selected cell rather than the stored
   * position, mirroring {@link getHintContext} and {@link getAllSolutions}.
   * Notebook resets require the active workbook and use its normal saving behavior.
   */
  async resetExerciseAt(
    location: ActivityLocation,
    source?: TelemetrySource,
  ): Promise<void> {
    const ws = this.requireWorkspace();
    const course = this.requireCourse(ws, location.courseId);

    if (isNotebookCourse(course)) {
      const unit = this.findCourseUnit(course, location.unitId);
      const activity = unit.activities.find(
        (a) => a.id === location.activityId,
      );
      if (
        !activity ||
        (activity.type !== "exercise" && activity.type !== "code-cell")
      ) {
        throw new Error("The current activity has no code cell to reset.");
      }
      const notebook = vscode.window.activeNotebookEditor?.notebook;
      if (
        !notebook ||
        notebook.uri.toString() !== workbookUri(unit).toString()
      ) {
        throw new Error("Select the unit's notebook to reset an activity.");
      }

      const original = await vscode.workspace.openNotebookDocument(
        sourceNotebookUri(unit),
      );
      const authored = original
        .getCells()
        .find((cell) => cell.metadata?.id === location.activityId);
      if (!authored || authored.kind !== vscode.NotebookCellKind.Code) {
        throw new Error(
          "The current activity has no authored code cell to reset.",
        );
      }
      if (vscode.window.activeNotebookEditor?.notebook !== notebook) {
        throw new Error("The active notebook changed before the reset.");
      }
      const index = notebook
        .getCells()
        .findIndex((cell) => cell.metadata?.id === location.activityId);
      if (index < 0) {
        throw new Error("The current activity is not in the open notebook.");
      }

      const data = new vscode.NotebookCellData(
        authored.kind,
        authored.document.getText(),
        authored.document.languageId,
      );
      data.metadata = notebook.cellAt(index).metadata;
      const edit = new vscode.WorkspaceEdit();
      edit.set(notebook.uri, [
        vscode.NotebookEdit.replaceCells(
          new vscode.NotebookRange(index, index + 1),
          [data],
        ),
      ]);
      if (!(await vscode.workspace.applyEdit(edit))) {
        throw new Error("Could not apply the notebook activity reset.");
      }

      this.markIncomplete(location);
      await this.saveProgress();
      this._onDidChangeState.fire(this.getState());
      if (source) {
        this.sendActivityActionTelemetry("reset", source, activity.type);
      }
      return;
    }

    const exercise = this.resolveExerciseAt(location);
    const uri = this.exerciseFileUri(location.unitId, exercise.id);
    // Save any unsaved edits first so the editor is clean, then overwrite the
    // file on disk, the editor picks up the change because it's no longer
    // dirty. If the save didn't take, abort: a still-dirty editor would save
    // the user's old code back over the placeholder.
    if (!(await this.saveOpenDocument(uri))) {
      throw new Error(
        "Couldn't save your open file. Save or close it, then try again.",
      );
    }
    await vscode.workspace.fs.writeFile(
      uri,
      new TextEncoder().encode(exercise.placeholderCode),
    );
    this.markIncomplete(location);
    await this.saveProgress();
    this._onDidChangeState.fire(this.getState());
    if (source) {
      this.sendActivityActionTelemetry("reset", source, exercise.type);
    }
  }

  /**
   * Reset an entire unit: recopy its notebook from the course original and
   * clear completion for all of its activities. Notebook courses only — a Q#
   * unit is a folder of separate `.qs` files that are reset individually via
   * {@link resetExercise}. Defaults to the current unit.
   */
  async resetUnit(
    input?: { unitId?: string },
    source?: TelemetrySource,
  ): Promise<{ unitId: string; unitTitle: string }> {
    const course = this.activeCourse;
    if (!isNotebookCourse(course)) {
      throw new Error(
        "Resetting a whole unit is only supported for notebook courses. Reset Q# exercises one at a time instead.",
      );
    }
    const unitId = input?.unitId ?? this.position.unitId;
    const unit = this.findCourseUnit(course, unitId);
    // Close any open notebook tab first. If the learner cancels a
    // save-on-close prompt, abort — otherwise the still-open editor could
    // later save stale content back over the reset.
    if (!(await this.closeNotebookTab(workbookUri(unit)))) {
      throw new Error(
        "Couldn't close the open notebook. Save or close it, then try again.",
      );
    }
    await rematerializeUnitWorkbook(unit);
    this.markUnitIncomplete(course.id, unit);
    await this.saveProgress();
    this._onDidChangeState.fire(this.getState());
    if (source) {
      // A unit reset spans every activity in the unit, so record it as a
      // unit-level action rather than borrowing the current activity's type.
      this.sendActivityActionTelemetry("reset-unit", source, "unit");
    }
    return { unitId: unit.id, unitTitle: unit.title };
  }

  async run(
    shots: number = 1,
    source?: TelemetrySource,
  ): Promise<{ result: RunResult; state: LearningState }> {
    const { activity } = this.findCurrentActivity();
    if (activity.type === "exercise") {
      throw new Error("Exercises cannot be run. Use checkSolution() instead.");
    }

    if (activity.type === "lesson" && activity.example) {
      await this.markExampleRun();
    }

    if (source) {
      this.sendActivityActionTelemetry("run", source);
    }

    // Python-notebook courses use native VS Code notebook execution.
    if (isNotebookCourse(this.activeCourse)) {
      return {
        result: {
          success: false,
          messages: [],
          error:
            "This course uses native notebook execution. " +
            "Run cells directly in the notebook.",
        },
        state: this.getState(),
      };
    }

    const fileUri = this.getCurrentCodeFileUri();
    if (!fileUri) {
      throw new Error("Current activity cannot be run.");
    }

    const doc = await vscode.workspace.openTextDocument(fileUri);
    const programResult = await getProgramForDocument(doc);
    if (!programResult.success) {
      return {
        result: { success: false, messages: [], error: programResult.errorMsg },
        state: this.getState(),
      };
    }

    const result = await this.executeProgram(programResult.programConfig, {
      shots,
    });
    return { result, state: this.getState() };
  }

  async checkSolution(source?: TelemetrySource): Promise<{
    result: SolutionCheckResult;
    state: LearningState;
  }> {
    const { activity } = this.findCurrentActivity();
    if (activity.type !== "exercise") {
      throw new Error("Current activity is not an exercise.");
    }

    if (source) {
      this.sendActivityActionTelemetry("check", source);
    }

    // Python-notebook courses verify in the notebook itself: running an
    // exercise cell runs its checker, and the extension records completion
    // from the cell's execution result rather than through this method.
    if (isNotebookCourse(this.activeCourse)) {
      return {
        result: {
          passed: false,
          messages: [],
          error:
            "This course uses native notebook execution. " +
            "Run the exercise cell in the notebook — each cell that " +
            "succeeds marks that exercise complete.",
        },
        state: this.getState(),
      };
    }

    const exercise = this.resolveExercise();
    const userCode = await this.readUserCode();
    // Notebook courses carry their own verification sources inline; the
    // built-in katas resolve them from the bundled content by `sourceIds`.
    const exerciseSources = await getExerciseSources(
      // CatalogExercise is structurally incompatible with Exercise (different
      // description/solution shapes), but getExerciseSources only reads sourceIds.
      exercise as any,
    );

    // Build a synthetic program config combining the user's solution
    // with the exercise verification sources from the katas bundle.
    const programConfig: FullProgramConfig = {
      projectName: "exercise-check",
      projectUri: "",
      packageGraphSources: {
        root: {
          sources: [
            ["solution", userCode],
            ...exerciseSources.map(
              (code, i) => [String(i), code] as [string, string],
            ),
          ],
          languageFeatures: [],
          dependencies: {},
          packageType: "exe",
        },
        packages: {},
        hasManifest: false,
      },
      lints: [],
      errors: [],
      projectType: "qsharp",
      profile: "unrestricted",
    };

    const execResult = await this.executeProgram(programConfig, {
      entry: "Kata.Verification.CheckSolution()",
      suppressResultOutput: true,
    });

    const passed = execResult.success && execResult.result === "true";

    if (passed) {
      await this.markExerciseComplete(
        this.requireWorkspace().progressData.position,
      );
    }

    return {
      result: {
        passed,
        messages: execResult.messages,
        error: passed
          ? undefined
          : (execResult.error ??
            (execResult.messages.length === 0
              ? "Solution check failed."
              : undefined)),
      },
      state: this.getState(),
    };
  }

  sendActivityActionTelemetry(
    action:
      | "navigate"
      | "run"
      | "check"
      | "hint"
      | "solution"
      | "reset"
      | "reset-unit",
    source: TelemetrySource,
    activityType: CatalogActivity["type"] | "unit" = this.findCurrentActivity()
      .activity.type,
  ): void {
    sendTelemetryEvent(
      EventType.LearningActivityAction,
      { action, activityType, source },
      {},
    );
  }

  // ─── Private: execution ───

  private async executeProgram(
    programConfig: FullProgramConfig,
    options?: {
      entry?: string;
      shots?: number;
      suppressResultOutput?: boolean;
    },
  ): Promise<RunResult> {
    const messages: string[] = [];

    try {
      const runResult = await runProgram(this.extensionUri, programConfig, {
        entry: options?.entry,
        shots: options?.shots ?? 1,
        suppressResultOutput: options?.suppressResultOutput,
        onConsoleOut: (msg) => {
          messages.push(msg);
        },
      });

      if (runResult.status === ProgramRunStatus.CompilationErrors) {
        return {
          success: false,
          messages,
          error:
            runResult.errors
              .map((e) => e.diagnostic?.message ?? String(e))
              .join("\n") || "Compilation failed.",
        };
      }

      const success = runResult.status === ProgramRunStatus.AllShotsDone;
      let result: string | undefined;
      if (success) {
        const shot = runResult.shotResults.at(-1);
        if (shot && !Array.isArray(shot) && shot.success) {
          result = shot.result;
        }
      }

      return {
        success,
        messages,
        result,
        error: success
          ? undefined
          : `Program ended with status: ${runResult.status}.`,
      };
    } catch (err: unknown) {
      return {
        success: false,
        messages: [],
        error: err instanceof Error ? err.message : String(err),
      };
    }
  }

  // ─── Private: initialization ───

  private async detectAndLoadWorkspace(options?: {
    createIfMissing?: boolean;
  }): Promise<boolean> {
    const detected = await detectLearningWorkspace();

    if (detected) {
      try {
        await this.loadWorkspace(
          detected.workspaceRoot,
          detected.learningContentRoot,
        );
      } catch (err) {
        const progressError = this._progressLoadingError;
        if (progressError) {
          vscode.window.showErrorMessage(progressError);
          return false;
        }
        throw err;
      }
      this.startWatcher();
      sendTelemetryEvent(
        EventType.LearningSessionStarted,
        { isFirstTime: "false" },
        {},
      );
      // Surfaces registered before initialization (notebook cell status bar
      // items, the lesson panel) need a nudge to re-query now that there is
      // state to read.
      this._onDidChangeState.fire(this.getState());
      return true;
    }

    if (!options?.createIfMissing) {
      return false;
    }

    // No existing workspace — bootstrap in the first open folder.
    const workspaceRoot = resolveNewWorkspaceRoot();
    if (!workspaceRoot) {
      return false;
    }
    const katasRoot = vscode.Uri.joinPath(
      workspaceRoot,
      LEARNING_WORKSPACE_FOLDER,
    );

    await this.loadWorkspace(workspaceRoot, katasRoot);
    this._writingProgress = true;
    try {
      await this.saveProgress();
    } finally {
      this._writingProgress = false;
    }
    this.startWatcher();
    sendTelemetryEvent(
      EventType.LearningSessionStarted,
      { isFirstTime: "true" },
      {},
    );
    this._onDidChangeState.fire(this.getState());
    return true;
  }

  private async loadWorkspace(
    workspaceRoot: vscode.Uri,
    katasRoot: vscode.Uri,
  ): Promise<void> {
    const learningFile = vscode.Uri.joinPath(workspaceRoot, LEARNING_FILE);

    const courseProvider = createCourseProvider(
      workspaceRoot,
      this.extensionUri,
    );

    // Load every course up front so the tree view can show unit counts and
    // progress badges, and so a saved position naming any course resolves.
    const courses = new Map<string, CatalogCourse>();
    for (const course of await courseProvider.listCourses()) {
      courses.set(course.id, course);
    }

    // Build workspace state; assigned to this.workspace only after all
    // async setup succeeds so that `initialized` stays false on failure.
    const ws: WorkspaceState = {
      workspaceRoot,
      learningContentRoot: katasRoot,
      learningFile,
      courses,
      progressData: this.defaultProgressData(courses),
    };

    await this.loadProgress(ws);

    // Publish the workspace before materializing so that methods relying on
    // `requireWorkspace()` can resolve.
    this.workspace = ws;
    this.syncContextKey();

    // Q# files are cheap to write, so materialize those courses up front.
    // Notebook workbooks are only created for the course the learner is on;
    // the rest wait until `switchCourse`.
    const activeCourseId = ws.progressData.position.courseId;
    for (const course of courses.values()) {
      if (course.kind !== "qsharp" && course.id !== activeCourseId) {
        continue;
      }
      try {
        await this.materializeCourse(ws, course);
      } catch {
        // A failure here should not block workspace initialization.
        log.warn(`Failed to materialize course ${course.title}`);
      }
    }
  }

  private requireWorkspace(): WorkspaceState {
    if (!this.workspace) {
      throw new Error(
        "No active learning workspace. Call tryInitialize() before using this method.",
      );
    }
    return this.workspace;
  }

  /** The currently-active course, resolved from the progress position. */
  private get activeCourse(): CatalogCourse {
    const ws = this.requireWorkspace();
    return this.requireCourse(ws, ws.progressData.position.courseId);
  }

  private requireCourse(ws: WorkspaceState, courseId: string): CatalogCourse {
    const course = ws.courses.get(courseId);
    if (!course) {
      throw new Error(`Course not loaded: ${courseId}`);
    }
    return course;
  }

  private syncContextKey(): void {
    void vscode.commands.executeCommand(
      "setContext",
      LEARNING_WORKSPACE_DETECTED_CONTEXT,
      this.workspace !== undefined,
    );
  }

  /** The default action: "check" or "run" if incomplete, "next" once done. */
  private getPrimaryAction(): PrimaryAction {
    const { activity } = this.findCurrentActivity();
    if (activity.type === "exercise") {
      return this.isComplete(this.position) ? "next" : "check";
    }
    if (activity.type === "lesson" && activity.example) {
      return this.isComplete(this.position) ? "next" : "run";
    }
    return "next";
  }

  /** Builds the button groups shown in the webview toolbar for the current activity. */
  private getAvailableActions(): ActionGroup[] {
    const { activity } = this.findCurrentActivity();

    const primary = this.getPrimaryAction();

    const primaryLabel: Record<PrimaryAction, string> = {
      next: "Next",
      run: "Run",
      check: "Check",
    };

    const primaryGroup: ActionGroup = [
      {
        key: "space",
        label: primaryLabel[primary],
        action: primary,
        primary: true,
      },
    ];

    const navGroup: ActionGroup = [{ key: "b", label: "Back", action: "back" }];

    if (activity.type === "exercise") {
      // When completed, keep Check available so users can re-validate.
      // When incomplete, offer a Hint button instead.
      const isComplete = this.isComplete(this.position);
      const extraGroups: ActionGroup[] = isComplete
        ? [
            [
              { key: "c", label: "Check", action: "check" },
              { key: "r", label: "Reset", action: "reset" },
            ],
          ]
        : [
            [
              {
                key: "h",
                label: "Hint",
                action: "hint-chat",
                codicon: "sparkle",
              },
              { key: "r", label: "Reset", action: "reset" },
            ],
          ];
      return [primaryGroup, ...extraGroups, navGroup].filter(
        (g) => g.length > 0,
      );
    }

    // Lesson (text or example) or code cell
    const codeTools: ActionGroup =
      activity.type === "lesson" && activity.example && primary !== "run"
        ? [{ key: "r", label: "Run", action: "run" }]
        : [];
    const aiGroup: ActionGroup = [
      {
        key: "e",
        label: "Explain",
        action: "explain-chat",
        codicon: "sparkle",
      },
    ];
    return [primaryGroup, codeTools, aiGroup, navGroup].filter(
      (g) => g.length > 0,
    );
  }

  /** Find every open text or notebook tab whose URI matches the predicate. */
  private findTabs(
    predicate: (uri: vscode.Uri, tab: vscode.Tab) => boolean,
  ): vscode.Tab[] {
    const matches: vscode.Tab[] = [];
    for (const group of vscode.window.tabGroups.all) {
      for (const tab of group.tabs) {
        const input = tab.input;
        const tabUri =
          input instanceof vscode.TabInputText ||
          input instanceof vscode.TabInputNotebook
            ? input.uri
            : undefined;
        if (tabUri && predicate(tabUri, tab)) {
          matches.push(tab);
        }
      }
    }
    return matches;
  }

  /**
   * Close every open text or notebook tab whose URI matches {@link predicate}.
   * Tabs backed by any other input kind (diff views, webviews, terminals) are
   * skipped, since they have no single URI to match against. Returns `false`
   * if a matching tab could not be closed (e.g. the user cancelled a
   * save-on-close prompt).
   */
  private async closeTabs(
    predicate: (uri: vscode.Uri, tab: vscode.Tab) => boolean,
  ): Promise<boolean> {
    const matches = this.findTabs(predicate);
    if (matches.length === 0) {
      return true;
    }
    return vscode.window.tabGroups.close(matches);
  }

  /**
   * Close any open editor or notebook tabs under the QDK Learning root that
   * don't match {@link keepUri}. When {@link keepUri} is undefined, all such
   * tabs are closed.
   */
  async closeStaleEditorTabs(keepUri: vscode.Uri | undefined): Promise<void> {
    if (!this.workspace) {
      return;
    }
    const request = ++this._closeStaleTabsRequest;
    const learningRoot = this.learningContentRoot.toString();
    const keepStr = keepUri?.toString();
    const staleTabs = this.findTabs((uri) => {
      const uriStr = uri.toString();
      return uriStr.startsWith(learningRoot) && uriStr !== keepStr;
    });
    const tabsToClose: vscode.Tab[] = [];

    for (const tab of staleTabs) {
      const input = tab.input;
      if (
        input instanceof vscode.TabInputNotebook &&
        this.isCourseWorkbook(input.uri)
      ) {
        const uri = input.uri.toString();
        const notebook = vscode.workspace.notebookDocuments.find(
          (document) => document.uri.toString() === uri,
        );
        if (notebook && !(await this.saveCourseWorkbook(notebook))) {
          continue;
        }
      }
      tabsToClose.push(tab);
    }

    // A newer navigation may have made one of these tabs current again.
    if (request !== this._closeStaleTabsRequest) {
      return;
    }

    const openTabs = new Set(
      vscode.window.tabGroups.all.flatMap((group) => group.tabs),
    );
    const openTabsToClose = tabsToClose.filter((tab) => openTabs.has(tab));
    if (openTabsToClose.length > 0) {
      await vscode.window.tabGroups.close(openTabsToClose);
    }
  }

  /** Turns a catalog activity into the typed content payload. */
  private resolveActivityContent(
    location: ActivityLocation,
    kata: CatalogUnit,
    activity: CatalogActivity,
  ): ActivityContent {
    const ws = this.requireWorkspace();

    if (activity.type === "exercise") {
      const fileUri = isNotebookCourse(this.activeCourse)
        ? ""
        : vscode.Uri.joinPath(
            ws.learningContentRoot,
            "exercises",
            kata.id,
            `${activity.id}.qs`,
          );
      return {
        type: "exercise",
        id: activity.id,
        title: activity.title,
        description: activity.description,
        filePath: fileUri.toString(),
        isComplete: this.isComplete(location),
        hasMultipleSolutions: activity.solutionCodes.length > 1,
      } satisfies ExerciseContent;
    }

    if (activity.type === "code-cell" || activity.type === "quiz") {
      return {
        type: activity.type,
        id: activity.id,
        title: activity.title,
      } satisfies CodeCellContent | QuizContent;
    }

    // Lesson with a code example
    if (activity.example) {
      const fileUri = vscode.Uri.joinPath(
        ws.learningContentRoot,
        "examples",
        kata.id,
        `${activity.example.id}.qs`,
      );
      return {
        type: "lesson-example",
        id: activity.example.id,
        code: activity.example.code,
        filePath: fileUri.toString(),
        contentBefore: activity.contentBefore,
        contentAfter: activity.contentAfter,
      } satisfies LessonExampleContent;
    }

    // Text-only lesson
    return {
      type: "lesson-text",
      content: activity.content ?? "",
    } satisfies LessonTextContent;
  }

  private findCurrentActivity(): {
    unit: CatalogUnit;
    activity: CatalogActivity;
  } {
    const pos = this.position;
    const unit = this.findUnit(pos.unitId);
    const activity = unit.activities.find((s) => s.id === pos.activityId);
    if (!activity) {
      throw new Error(`Activity not found: ${pos.activityId}`);
    }
    return { unit, activity };
  }

  private resolveExercise(): CatalogExercise {
    const { activity } = this.findCurrentActivity();
    if (activity.type !== "exercise") {
      throw new Error("Current activity is not an exercise");
    }
    return activity;
  }

  private resolveExerciseAt(location: ActivityLocation): CatalogExercise {
    const ws = this.requireWorkspace();
    const course = this.requireCourse(ws, location.courseId);
    const unit = this.findCourseUnit(course, location.unitId);
    const activity = unit.activities.find((a) => a.id === location.activityId);
    if (!activity || activity.type !== "exercise") {
      throw new Error("Specified activity is not an exercise");
    }
    return activity;
  }

  /** Returns the next activity in catalog order, or `undefined` at the end. */
  private nextActivity(
    location: ActivityLocation,
  ): ActivityLocation | undefined {
    const course = this.activeCourse;
    let found = false;
    for (const unit of course.units) {
      for (const a of unit.activities) {
        if (found) {
          return {
            courseId: course.id,
            unitId: unit.id,
            activityId: a.id,
          };
        }
        if (unit.id === location.unitId && a.id === location.activityId) {
          found = true;
        }
      }
    }
    return undefined;
  }

  /** Returns the previous activity in catalog order, or `undefined` at the start. */
  private previousActivity(
    location: ActivityLocation,
  ): ActivityLocation | undefined {
    const course = this.activeCourse;
    let prev: ActivityLocation | undefined;
    for (const unit of course.units) {
      for (const a of unit.activities) {
        if (unit.id === location.unitId && a.id === location.activityId) {
          return prev;
        }
        prev = {
          courseId: course.id,
          unitId: unit.id,
          activityId: a.id,
        };
      }
    }
    return undefined;
  }

  private findUnit(unitId: string): CatalogUnit {
    return this.findCourseUnit(this.activeCourse, unitId);
  }

  private findCourseUnit<Unit extends CatalogUnit>(
    course: { units: Unit[] },
    unitId: string,
  ): Unit {
    const kata = course.units.find((k) => k.id === unitId);
    if (!kata) {
      throw new Error(`Unit not found: ${unitId}`);
    }
    return kata;
  }

  private async markExerciseComplete(
    location: ActivityLocation,
  ): Promise<void> {
    this.markComplete(location);
    await this.saveProgress();
    this._onDidChangeState.fire(this.getState());

    const units = this.activeCourse.units;
    const unitIndex = units.findIndex((u) => u.id === location.unitId);
    const unit = unitIndex >= 0 ? units[unitIndex] : undefined;
    const exercises =
      unit?.activities.filter((s) => s.type === "exercise") ?? [];
    const exerciseIndex = exercises.findIndex(
      (e) => e.id === location.activityId,
    );
    sendTelemetryEvent(
      EventType.LearningExerciseCompleted,
      {
        courseKind: this.activeCourse.kind,
      },
      {
        unitNumber: unitIndex + 1,
        exerciseNumber: exerciseIndex + 1,
        totalExercises: exercises.length,
      },
    );
  }

  private async loadProgress(ws: WorkspaceState): Promise<void> {
    let bytes: Uint8Array;
    try {
      bytes = await vscode.workspace.fs.readFile(ws.learningFile);
    } catch {
      // In this case, leave ws (and, in particular, ws.progressData)
      // untouched, since it's either the last known state or the default.
      return;
    }

    // File exists — parse and validate.
    let parsed: any;
    try {
      parsed = JSON.parse(new TextDecoder().decode(bytes));
    } catch {
      this._progressLoadingError =
        "The qdk-learning.json file contains invalid JSON. Fix or delete the file to continue.";
      throw new Error(this._progressLoadingError);
    }

    if (!parsed || typeof parsed !== "object") {
      this._progressLoadingError =
        "The qdk-learning.json file is corrupt (not a JSON object). Fix or delete the file to continue.";
      throw new Error(this._progressLoadingError);
    }

    if (parsed.version !== 1) {
      this._progressLoadingError = `The qdk-learning.json file has an unsupported version (${JSON.stringify(parsed.version)}). Fix or delete the file to continue.`;
      throw new Error(this._progressLoadingError);
    }

    if (
      typeof parsed.completions !== "object" ||
      parsed.completions === null ||
      Array.isArray(parsed.completions)
    ) {
      this._progressLoadingError =
        'The qdk-learning.json file is missing or has an invalid "completions" field. Fix or delete the file to continue.';
      throw new Error(this._progressLoadingError);
    }

    if (
      typeof parsed.position !== "object" ||
      parsed.position === null ||
      Array.isArray(parsed.position)
    ) {
      this._progressLoadingError =
        'The qdk-learning.json file is missing or has an invalid "position" field. Fix or delete the file to continue.';
      throw new Error(this._progressLoadingError);
    }

    if (parsed.quizAnswers !== undefined && !isRecord(parsed.quizAnswers)) {
      this._progressLoadingError =
        'The qdk-learning.json file has an invalid "quizAnswers" field. Fix or delete that field to continue.';
      throw new Error(this._progressLoadingError);
    }

    ws.progressData = parsed as ProgressFileData;
    ws.progressData.pythonEnvironments ??= {};

    // Validate saved position references a known course, unit, and activity.
    // Accept the passed-in default if they're not valid.
    const course = ws.courses.get(ws.progressData.position.courseId);
    if (course && course.units.length > 0) {
      const unit = course.units.find(
        (k) => k.id === ws.progressData.position.unitId,
      );
      const activityValid =
        unit &&
        unit.activities.some(
          (s) => s.id === ws.progressData.position.activityId,
        );
      if (!activityValid) {
        // Keep the learner as close to where they left off as the catalog
        // still allows: stay in their unit when it survived and only the
        // activity is gone, and fall back to the start of the course only
        // when the unit itself is no longer there.
        const fallbackUnit = unit ?? course.units[0];
        ws.progressData.position = {
          courseId: course.id,
          unitId: fallbackUnit.id,
          activityId: fallbackUnit.activities[0]?.id ?? "",
        };
      }
    }
  }

  /** The default course for a workspace (built-in katas, else the first loaded). */
  private defaultCourse(
    courses: Map<string, CatalogCourse>,
  ): CatalogCourse | undefined {
    return courses.get(KATAS_COURSE_ID) ?? courses.values().next().value;
  }

  /**
   * A fresh progress file, positioned at the start of the default course.
   *
   * This is the single definition of "no progress yet". {@link WorkspaceState}
   * is seeded with it, so {@link loadProgress} only has to handle the case
   * where a saved file *is* readable.
   */
  private defaultProgressData(
    courses: Map<string, CatalogCourse>,
  ): ProgressFileData {
    const course = this.defaultCourse(courses);
    return {
      version: 1,
      position: {
        courseId: course?.id ?? "",
        unitId: course?.units[0]?.id ?? "",
        activityId: course?.units[0]?.activities[0]?.id ?? "",
      },
      completions: {},
      startedAt: new Date().toISOString(),
      pythonEnvironments: {},
      courseSelected: false,
    };
  }

  private async saveProgress(): Promise<void> {
    await this.writeProgressFile();
    this.emitProgress();
  }

  private async writeProgressFile(): Promise<void> {
    // Chain writes so only one is in flight at a time. Each call
    // re-serializes progressData when its turn comes, so the last
    // writer always captures every preceding in-memory mutation.
    const prev = this._writeQueue;
    const task = (async () => {
      await prev;
      const ws = this.requireWorkspace();
      const json = JSON.stringify(ws.progressData, null, 2);
      this._writingProgress = true;
      try {
        await vscode.workspace.fs.writeFile(
          ws.learningFile,
          new TextEncoder().encode(json),
        );
      } catch (err) {
        log.error(
          `Failed to save learning progress: ${
            err instanceof Error ? err.message : String(err)
          }`,
        );
      } finally {
        this._writingProgress = false;
      }
    })();
    this._writeQueue = task;
    await task;
  }

  async reloadProgress(): Promise<void> {
    const ws = this.requireWorkspace();
    await this.loadProgress(ws);
    this.emitProgress();
    this._onDidChangeState.fire(this.getState());
  }

  private completionKey(location: ActivityLocation): string {
    return `${location.courseId}__${location.unitId}__${location.activityId}`;
  }

  private findCompletion(
    location: ActivityLocation,
  ): { completedAt: string } | undefined {
    return this.requireWorkspace().progressData.completions[
      this.completionKey(location)
    ];
  }

  private isComplete(location: ActivityLocation): boolean {
    return this.findCompletion(location) != null;
  }

  private markComplete(location: ActivityLocation): void {
    const key = this.completionKey(location);
    const completions = this.requireWorkspace().progressData.completions;
    if (!(key in completions)) {
      completions[key] = {
        completedAt: new Date().toISOString(),
      };
    }
  }

  private markIncomplete(location: ActivityLocation): void {
    const key = this.completionKey(location);
    delete this.requireWorkspace().progressData.completions[key];
  }

  /** Clear completion for every activity in the given unit. */
  private markUnitIncomplete(courseId: string, unit: CatalogUnit): void {
    for (const activity of unit.activities) {
      const location = {
        courseId,
        unitId: unit.id,
        activityId: activity.id,
      };
      this.markIncomplete(location);
      const answers = this.requireWorkspace().progressData.quizAnswers;
      if (answers) {
        delete answers[this.completionKey(location)];
      }
    }
  }

  private startWatcher(): void {
    if (this._progressFileWatcher) {
      return;
    }

    const ws = this.requireWorkspace();
    const pattern = new vscode.RelativePattern(ws.workspaceRoot, LEARNING_FILE);
    this._progressFileWatcher =
      vscode.workspace.createFileSystemWatcher(pattern);

    const onDelete = () => {
      if (this._writingProgress) {
        return;
      }
      // File removed externally — tear down all workspace state.
      this.workspace = undefined;
      this.syncContextKey();
      this._onDidChangeProgress.fire(undefined);
    };

    this._progressFileWatcher.onDidCreate(() => {
      if (!this.workspace) {
        void this.tryInitialize();
      }
    });
    this._progressFileWatcher.onDidDelete(onDelete);

    this.emitProgress();
    void this.startJupyterEnvWatcher();
  }

  private async startJupyterEnvWatcher(): Promise<void> {
    if (this._jupyterEnvSubscription) {
      return;
    }
    try {
      const jupyter = vscode.extensions.getExtension("ms-toolsai.jupyter");
      const api = await jupyter?.activate();
      if (!api?.onDidChangePythonEnvironment || !api?.getPythonEnvironment) {
        return;
      }
      this._jupyterEnvSubscription = api.onDidChangePythonEnvironment(
        (uri: vscode.Uri) => {
          void this.onJupyterEnvChanged(api, uri);
        },
      );
    } catch {
      log.info("Jupyter extension not available; skipping kernel watch.");
    }
  }

  private async onJupyterEnvChanged(
    jupyterApi: {
      getPythonEnvironment(
        uri: vscode.Uri,
      ): { id: string; path: string } | undefined;
    },
    uri: vscode.Uri,
  ): Promise<void> {
    if (!this.workspace) {
      return;
    }
    const resolved = this.resolveWorkbookLocation(uri);
    if (!resolved) {
      return;
    }
    const env = jupyterApi.getPythonEnvironment(uri);
    if (!env) {
      return;
    }
    const { id, path } = env;
    // The Jupyter API is undocumented; guard against shape changes.
    if (typeof id !== "string" || typeof path !== "string" || !id || !path) {
      return;
    }
    const { course } = resolved;
    const existing = this.workspace.progressData.pythonEnvironments[course.id];
    if (existing?.id === id && existing?.path === path) {
      return;
    }
    this.workspace.progressData.pythonEnvironments[course.id] = { id, path };
    await this.writeProgressFile();
  }

  private emitProgress(): void {
    if (!this.workspace) {
      this._onDidChangeProgress.fire(undefined);
      return;
    }
    this._onDidChangeProgress.fire(this.getProgress());
  }

  /**
   * Close any open editor tabs whose URI matches the given notebook URI.
   * Returns `false` if a matching tab could not be closed.
   */
  private async closeNotebookTab(uri: vscode.Uri): Promise<boolean> {
    const uriStr = uri.toString();
    return this.closeTabs(
      (tabUri, tab) =>
        tab.input instanceof vscode.TabInputNotebook &&
        tabUri.toString() === uriStr,
    );
  }

  /**
   * Create the learner-editable files for a course: workbooks for
   * python-notebook courses, exercise placeholders and example code for Q#
   * courses. Existing files are left alone, so this is safe to re-run.
   */
  private async materializeCourse(
    ws: WorkspaceState,
    course: CatalogCourse,
  ): Promise<void> {
    if (isNotebookCourse(course)) {
      // Copy the course's notebooks into the workspace working copy so the
      // learner edits a stable location, then surface any missing tooling.
      await materializeCourseWorkbooks(course);
      return;
    }
    if (course.kind !== "qsharp") {
      return;
    }
    for (const kata of course.units) {
      for (const activity of kata.activities) {
        if (activity.type === "exercise") {
          const fileUri = vscode.Uri.joinPath(
            ws.learningContentRoot,
            "exercises",
            kata.id,
            `${activity.id}.qs`,
          );
          if (await uriExists(fileUri)) {
            continue;
          }
          await ensureParentDir(fileUri);
          await vscode.workspace.fs.writeFile(
            fileUri,
            new TextEncoder().encode(activity.placeholderCode),
          );
        } else if (activity.type === "lesson" && activity.example) {
          const fileUri = vscode.Uri.joinPath(
            ws.learningContentRoot,
            "examples",
            kata.id,
            `${activity.example.id}.qs`,
          );
          await ensureParentDir(fileUri);
          await vscode.workspace.fs.writeFile(
            fileUri,
            new TextEncoder().encode(activity.example.code),
          );
        }
      }
    }
  }
}
