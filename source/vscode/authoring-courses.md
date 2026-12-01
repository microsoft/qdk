# Authoring a QDK Learning course

A QDK Learning course is a collection of Jupyter notebooks arranged in a particular folder structure with a few support files.

The structure described below is what we've implemented in our prototype but can easily be updated based on feedback.

For a concrete example, see the
[Chemistry QPE course](resources/qdk-learning/courses/chemistry-qpe).

## Structure

```
resources/qdk-learning/courses/
└── chemistry-qpe/           folder name is the course ID
    ├── course.json          course metadata
    ├── requirements.txt     python requirements for the notebooks
    ├── _course_lib.py       utilities for validating exercises
    ├── _check_env.py        checks the learner's setup against `environment.importChecks`
    ├── _learning_output.py shared helpers for quizzes
    ├── 00-overview/
    │   ├── _unit.py         unit-specific helpers (mostly exercise registration)
    │   └── overview.ipynb   unit content (author copy)
    └── 01-energy-and-accuracy/
        ├── _unit.py         connects the unit notebook to the quiz helpers
        └── energy_and_accuracy.ipynb
```

Bundled courses live under the extension's `resources` folder.
A course can also be authored in a workspace under `qdk-learning/courses/`, which is where the extension copies bundled courses the first time a learner opens one.

`_course_lib.py` and `_check_env.py` contain utilities that you may find helpful, but aren't required. You can use the ones from an existing course as models.

_Note_: The folders in this example are numbered, but that's not required - the display order comes from `course.json`

## course.json

```json
{
  "schemaVersion": 1,
  "title": "Ground-State Molecular Energies with QPE",
  "shortDescription": "Estimate a molecule's ground-state energy using quantum phase estimation.",
  "units": [
    { "id": "overview", "title": "Tutorial Overview", "dir": "00-overview" },
    {
      "id": "energy-and-accuracy",
      "title": "Energy and Accuracy",
      "dir": "01-energy-and-accuracy"
    }
  ],
  "environment": {
    "importChecks": ["qdk_chemistry"]
  }
}
```

- `schemaVersion`: set to `1`.
- `title`: Display name of the course.
- `shortDescription`: Simple help/alt text about the course.
- `units`: An ordered list of units and where to find each.
- `environment.importChecks`: Optional. A list of imports that `_check_env.py` verifies before a unit starts.

## Exercises

Exercises are one of the main value-adds of the QDK Learning courses.
You can tag individual code cells as exercises and associate hints, solutions, and explanations with them.
Each exercise also has associated validation logic to tell a learner whether their solution is correct.
Progress reflects learner code cells, not just the cells tagged as exercises.
Each quiz cell contains one question and is one activity, complete after a
correct checked answer. Running its cell alone does not grant completion.
Cells tagged `quiz-check` are not progress activities.

An exercise code cell is preceded by a markdown cell giving the name of the exercise (as a header) and a brief description of what's to be accomplished.
The exercise code cell itself is tagged `exercise` using the `Add Cell Tag` functionality in VS Code (or by editing the JSON directly).

<div align="center">
  <img src="../../media/add-cell-tag.png" alt="Adding a cell tag from the notebook cell context menu">
</div>

The exercise code cell may optionally be followed by cells tagged `hint`, `solution`, or `explanation`, and there can be more than one of each.
`solution` goes on a code cell; `hint` and `explanation` go on markdown cells.
The contents of these cells will be available to the Copilot Agent guiding the learner, but not to the learner themselves.

## Exercise Validation

An exercise will generally take the form of an empty function with an `@exercise` decorator.
It will be the learner's job to fill in the function body.

```python
from _unit import exercise


@exercise
def forty_two():
    # ========================================================================
    # YOUR TASK: change the expression below so forty_two() returns 42.
    # ========================================================================
    return qsharp.eval("0")  # <-- edit this expression
```

In `_unit.py`, each exercise in the unit is "registered" by name, along with an associated validation function.
(There are some pre-rolled validation functions for things like asserting the output has a particular scalar value.)
When the cell is executed, the decorator will look up the validation function, run the student's implementation, and apply the validation logic.

```python
import sys
from pathlib import Path

_course_root = str(Path(__file__).resolve().parent.parent)
if _course_root not in sys.path:
    sys.path.insert(0, _course_root)

from _check_env import check as check_env  # noqa: E402, F401
from _course_lib import exercise, register_value_exercise  # noqa: E402, F401

ANSWER = register_value_exercise("forty_two", expected=42)
```

The `sys.path` preamble is what lets the notebook import `_course_lib.py` from the course root.
`register_value_exercise` covers the common case of checking the return value.
Use `register_exercise(name, validate, ...)` when a unit needs its own checking; `validate` returns an error message when the answer is wrong and `None` when it's right.

When validation fails, `_course_lib` shows the message and raises, so the cell errors out.
Once the cell runs successfully, the exercise will be considered to be complete.

## Quizzes

A quiz is a multiple-choice question the learner answers in the cell output.
Write one `quiz(...)` call in a code cell tagged `quiz`.
Run the cell in the author notebook to preview what learners see. Select your
answer and click **Check answer** for feedback. If it's wrong, click **Try
again** to make another selection.

Import `quiz` in the notebook's setup cell:

```python
from _unit import quiz
```

In the quiz cell:

```python
quiz(
    "grid-spacing",
    prompt="Which control changes the energy-grid spacing?",
    options=[
        ("bits", "The number of phase bits", True, "It sets how finely the interval is discretized."),
        ("shots", "The number of shots per bit", False, None),
    ],
)
```

Each choice is `(id, text, correct, explanation)`: use `True` for a correct
choice, `False` for an incorrect one, and `None` if there's no explanation.
Use non-blank text for the prompt and for each of the 2 to 8 choices.
Quiz IDs must be unique within the notebook and choice IDs within the quiz.
Use short IDs like `grid-spacing`: 1–64 lowercase letters, digits, or hyphens,
starting with a letter or digit.

Single-select quizzes require exactly one correct choice. Pass
`multi_select=True` for "Select all that apply"; the learner must select every
correct choice and no others. At least one choice must be correct. Options are
shuffled in a repeatable order by default; pass `shuffle=False` to keep the
written order.

Start the call with a plain quoted quiz ID. Write the arguments directly as
literal values, not variables or function calls, so the saved definition can
be read without executing the cell.

Bind the notebook once in `_unit.py`, after its course-root import preamble:

```python
from functools import partial
from pathlib import Path

from _learning_output import (
    find_author_notebook,
    quiz_for_notebook,
    validate_quizzes as _validate_quizzes,
)

_notebook = find_author_notebook(Path(__file__).resolve().parent)
quiz = quiz_for_notebook(_notebook)
validate_quizzes = partial(_validate_quizzes, _notebook)
```

The helper expects exactly one author notebook next to `_unit.py` and ignores
`*.workbook.ipynb` copies. This binding covers every quiz in the notebook.
Learner workbooks keep a call such as `quiz("grid-spacing")` and any saved
output. Rerunning the cell reads the definition from the saved author notebook.

### Author validation

Before publishing a quiz notebook, save it and run a final code cell tagged
`quiz-check`:

```python
# Save this notebook first: validation reads the saved file, not unsaved edits.
from _unit import validate_quizzes

validate_quizzes()
```

This checks the saved definitions and tags across the notebook, without
executing other cells or writing outputs. The course tests run this cell, so
don't tag it `skip-test`. It is removed from learner workbooks.
Use only one content-role tag per cell; for example, don't tag a quiz cell
`quiz-check` as well as `quiz`.

### Saved quiz outputs

Run the quiz cells and save the notebook so learners can answer on first open
without a kernel. The chemistry course also has a
[quiz-baking utility](./resources/qdk-learning/utils/chemistry-qpe/README.md#self-check-questions)
that refreshes or checks those outputs without executing notebook cells.
Validation alone doesn't save outputs.

These are self-checks, not secure assessments: the saved output includes the
answers. A correct answer earns completion. Reopening or rerunning a quiz
restores its last checked attempt if the question is unchanged. Clearing
outputs hides the card without clearing the attempt or completion. **Try again**
clears the checked attempt; **Reset Unit** clears attempts and earned completion
for the entire unit.

**Why is that wrong?** opens Learning chat. Copilot reads the selected quiz
and its checked choices through the Learning tools, without getting the answer
key for choices the learner hasn't picked.

## Editing a published course

Progress is tracked per cell, using the notebook's nbformat cell IDs.
Editing a cell's text is safe, but deleting a cell and adding a replacement gives it a new ID, so the old completion no longer matches.

The extension copies a bundled course into `qdk-learning/courses/` the first time a learner opens it, and skips the copy if that folder is already there.
So a learner who has already started the course won't pick up your changes when the extension updates - not even by resetting a unit, because reset rebuilds the working copy from the course copy already in their workspace.
Your changes reach learners who haven't started the course in that workspace yet; anyone else has to delete the course folder first.

When the course isn't bundled - say, one the learner cloned from a repo - they update the course copy themselves, so they'd pull your changes and then reset the unit to rebuild the working copy from them.

Where possible, prefer inline SVG over embedded images, because an SVG can adapt to the learner's UI theme.
An attachment is rendered as an `<img>`, which cannot read the notebook's stylesheet, so a light-background diagram stays light in a dark theme.
Putting the SVG markup directly in a markdown cell keeps it in the notebook's own DOM, where it can pick up `var(--vscode-*)` colours:

<!-- prettier-ignore -->
```html
<svg viewBox="0 0 120 40" role="img" aria-label="Example"><rect x="1" y="1" width="118" height="38" fill="none" stroke="var(--vscode-editor-foreground)"/><text x="60" y="25" text-anchor="middle" fill="var(--vscode-editor-foreground)">Example</text></svg>
```

The same SVG adapts its foreground to dark and light editor themes:

<div align="center">
  <img src="../../media/inline-svg-themes.png" alt="The inline SVG example rendered in light and dark editor themes">
</div>

Keep the markup on a single line - if it spans multiple lines, markdown splits it into separate paragraphs and it won't render.
Non-SVG images must be embedded as base64-encoded text.

## Environment

Setting up a Python environment can be tricky for new users and we want the focus to be on the course content, so we've added some helper functionality around installing and validating dependencies.

- The `QDK: Create a Microsoft Quantum Python virtual environment` command sets up an environment and prompts for the packages to install; the list it offers is specific to what QDK courses tend to need. If it already includes the packages you need, you can direct learners to the command palette for virtual environment setup.
- `course.json` lets you list imports you expect to work so they can be checked before the learner starts the unit (e.g. in case the learner selected the wrong notebook kernel), which the course's `_check_env.py` reads
- The course infrastructure depends on the Python and Jupyter VS Code extensions, so the learner will be prompted if those are absent

## Trying it out

Open a workspace folder in VS Code and navigate to the Microsoft Quantum extension panel (indicated by a Mobius strip).
If you've never used it before, it'll offer you a `Start Learning` button.
Use `Switch Course` in the tree view to select your new content.
Progress lives in `qdk-learning.json` at the workspace root: the current position, which activities are complete, the Python environment chosen per course, and whether a course has been picked yet.

When you switch to your course, temporary working copies of all the notebooks will be created (indicated by the `.workbook.ipynb` file extension).
These copies omit all the exercise hints, solutions, explanations, and `quiz-check`
cells and give the learner a notebook they can edit freely without worrying about
overwriting anything important.
If the working copy is already present, it won't be overwritten the next time the course is loaded, so if you based your course on a sample you'd previously run, delete any leftover `*.workbook.ipynb` files first.
Resetting a unit does overwrite that unit's working copy.
To return to the first-run state, delete `qdk-learning.json` and all `*.workbook.ipynb` files.

There are buttons and context menu items throughout the UI that connect the experience to the Copilot chat.
Exercises, in particular, offer hints and explanations.
Copilot's responses will be informed by the hints, solutions, and exercises provided in the original notebook.
