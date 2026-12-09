# QDK Changelog

## v1.35.0

The 1.35 release of the QDK adds interactive quizzes and a quantum error correction course to QDK Learning. It also introduces native measurement operations and earlier diagnostics for repeated qubits, along with improvements to circuit visualization, resource estimation, compiler performance, and simulator reliability.

### Interactive quizzes in QDK Learning

The Chemistry QPE course now includes interactive quizzes. Learners can select one or more answers, check their choices, and get feedback directly in the notebook. Correct answers mark the quiz complete in the Learning tree, and selections and feedback are saved when reopening the notebook.

To try the quizzes, open a new folder in VS Code. Select the **Microsoft Quantum** icon in the Activity Bar, then select **Start learning**. Open **Ground-State Molecular Energies with QPE** in the **Learning** view, select a unit, then select a quiz within that unit.

⚠️ **Note:** Existing workspace copies of the course are not updated automatically.

### Quantum error correction course in QDK Learning

We've expanded QDK Learning with "Develop and Test a QEC Protocol with QDK", an 11-unit notebook course on quantum error correction, with course content developed by Adam Paetznick ([@apaetz](https://github.com/apaetz)) and Matt Zanner ([@mzanner](https://github.com/mzanner)).

Learners can define stabilizer codes, build and audit QEC protocols, compile logical experiments from Q# and OpenQASM, and simulate them under noise. Hands-on exercises include hints and progress tracking, leading to a capstone with custom gadgets and hardware noise.

To get started, open a new folder in VS Code. Select the **Microsoft Quantum** icon in the Activity Bar, then select **Start learning**. Open **Develop and Test a QEC Protocol with QDK** in the **Learning** view.

**Full Changelog**: <https://github.com/microsoft/qdk/compare/v1.34.0...v1.35.0>

## v1.32.0

The 1.32 release of the QDK is packed with new features and capabilities, along with numerous bug fixes and performance improvements. Highlights include new interactive learning content for quantum chemistry, a Bloch sphere visualizer, QDK-Stim support, non-Clifford stabilizer simulation, the new Q# `parallel` keyword, improved circuit rendering, and more.

### QDK Learning Chemistry notebooks

We've expanded our learning content with a new **Ground-state molecular energies with quantum phase estimation** tutorial for the [qdk-chemistry](https://microsoft.github.io/qdk-chemistry/) library. The course consists of several notebooks that are tightly integrated with advanced VS Code and GitHub Copilot features. (See the docs at <https://aka.ms/qdk>, or the walkthrough videos at <https://aka.ms/qdk.install> and <https://aka.ms/qdk.copilot>, for details on setting up VS Code, Python, and GitHub Copilot).

To get started, open a directory in VS Code where you'd like to save your progress, and ensure you have a Python environment with the `qdk-chemistry` package installed. (The new **QDK Python environment creation** command, described below, can help with this). Then go to the **Microsoft Quantum** area in the Activity Bar and select **Start Learning**. This adds both the Katas and Chemistry courses to your workspace, ready for you to work through at your own pace.

<img width="1020" alt="image" src="https://raw.githubusercontent.com/microsoft/qdk/main/media/qdk-chemistry-course.webp" />

### QDK Python environment creation command

Setting up a Python environment for the QDK is now easier. A new VS Code command creates a virtual environment named `.venv` in the current workspace and installs the QDK packages you select. This is especially useful for setting up the QDK Chemistry learning experience described above - just make sure `qdk-chemistry[jupyter]` is selected.

From the Command Palette, select **QDK: Create a Microsoft Quantum Python virtual environment**:

<img width="600" alt="image" src="https://raw.githubusercontent.com/microsoft/qdk/main/media/qdk-env-command.webp" />

Then choose the Python packages you want to install. The packages selected by default are shown below:

<img width="600" alt="image" src="https://raw.githubusercontent.com/microsoft/qdk/main/media/qdk-env-libraries.webp" />

If a virtual environment named `.venv` already exists, the command will offer to update it instead.

### Bloch sphere visualizer

This release also introduces an interactive **Bloch sphere visualizer**, providing a new way to explore and understand single-qubit states and operations. In VS Code, launch it from the Command Palette using **QDK: Bloch sphere**. In Jupyter notebooks, use the `BlochSphere` widget.

<img width="782" alt="image" src="https://raw.githubusercontent.com/microsoft/qdk/main/media/bloch-sphere.webp" />

The Bloch sphere animates rotations as gates are applied and can also show a trace of the state vector updates as unitary matrices are applied.

Rotations can be applied directly or through **rotation synthesis**, using a sequence of Hadamard and T gates.

<img width="254" alt="image" src="https://raw.githubusercontent.com/microsoft/qdk/main/media/bloch-decomp.webp" />

In either the VS Code visualizer or Jupyter widget, you can specify a sequence of gates using a string. For example:

```python
from qdk.widgets import BlochSphere
display(BlochSphere('H T H'))
```

### QDK-Stim

This release introduces experimental support for **QDK-Stim**, a Stim-like language in the QDK. QDK-Stim supports the instruction set made popular by Stim, additional non-Clifford operations similar to those supported by [Cliftt](https://github.com/unitaryfoundation/clifft) and [tsim](https://github.com/QuEraComputing/tsim), and several QDK-specific instructions as described below.

QDK-Stim programs are compiled to QIR and can then run on any of our simulators that accept QIR, including the CPU and GPU state-vector simulators, stabilizer decomposition simulator, and density matrix simulator.

Additional instructions unique to QDK-Stim include:

- `SELECT / REQUIRE / NOTLEAKED` for post-selection or repeat-until-success patterns based on parity measurements and qubit-loss checks.
- `PEEK_LOSS / LOSS_ERROR` for additional qubit-loss modeling and handling.

See the notebook at `samples/notebooks/qdk_stim.ipynb` for more details and usage examples.

**Note:** QDK-Stim is currently experimental, and its features will continue to be expanded and refined. Please log an issue if you encounter a problem or would like to request a feature.

### Q\# `parallel` keyword

Q# now includes the `parallel` keyword, which can be used as a prefix on expressions to control the space/time trade-off in generated code. As a simple example, consider the following `for` loop:

```qsharp
operation Main() : Result[] {
    mutable results = [];
    for i in 1..4 {
        use q = Qubit();
        results += [MResetX(q)];
    }
    results
}
```

By default, the compiler tries to minimize qubit requirements. In this example, it reuses the qubit allocated within the loop, resulting in the circuit below. This requires only one qubit, at the expense of serializing the operations and therefore taking more time:

<img width="580" alt="image" src="https://raw.githubusercontent.com/microsoft/qdk/main/media/parallel-before.webp" />

Prefixing the loop with the `parallel` keyword tells the compiler to try to run iterations in parallel where possible. In this case, it uses a distinct qubit for each iteration — requiring more qubits, but reducing execution time:

```qsharp
operation Main() : Result[] {
    mutable results = [];
    parallel for i in 1..4 {
        use q = Qubit();
        results += [MResetX(q)];
    }
    results
}
```

<img width="380" alt="image" src="https://raw.githubusercontent.com/microsoft/qdk/main/media/parallel-after.webp" />

See PRs [#3298](https://github.com/microsoft/qdk/pull/3298) and [#3588](https://github.com/microsoft/qdk/pull/3588) for more details.

### Stabilizer decomposition (non-Clifford simulation)

The QDK's stabilizer simulator has always been able to scale to large numbers of qubits, but until now it was limited to Clifford operations. This release adds **stabilizer branching**, enabling the simulator to handle circuits containing a small number of non-Clifford operations while retaining the scalability of stabilizer simulation.

The required state space grows exponentially with the number of non-Clifford operations, so shot throughput decreases significantly as more non-Clifford operations are added. See `samples/notebooks/stabilizer_branching.ipynb` for an example of a 111-qubit OpenQASM circuit containing 10 non-Clifford operations, which can still achieve a few hundred shots per second on a typical laptop.

### Circuit rendering options

You can now control how a circuit for a Q# operation is rendered by adding the `@CircuitRenderingOptions` attribute to the operation definition.

The following options are currently supported:

- `hideBox` (`true` or `false`): If `true`, the operation's group box is omitted and its contents are rendered directly in the containing scope.
- `inputSizes` (array of positive integers): Specifies the lengths of qubit-array arguments (`Qubit[]`, `Qubit[][]`, etc.) used to render the operation. Values apply to inputs in declaration order and to each input's dimensions from outermost to innermost. Missing values default to 2, and extra values are ignored.

For example:

```qsharp
@CircuitRenderingOptions(hideBox=true, inputSizes=[3,4])
operation Foo(a: Qubit[], b: Qubit[]) : Unit {
    for q in a { X(q); }
    for q in b { H(q); }
}
```

### Pretty-printed circuit angles

Circuit diagrams are now easier to read, with common rotation angles rendered in a more natural mathematical form instead of as decimal floating-point values. For example, the image below shows the before-and-after rendering of a rotation by π/4:

<img width="280" alt="image" src="https://raw.githubusercontent.com/microsoft/qdk/main/media/friendly-angles.webp" />

### Deprecation of the `qsharp` Python package

The [qsharp](https://pypi.org/project/qsharp/) Python package is now deprecated and will no longer receive updates. Install the QDK using the [qdk](https://pypi.org/project/qdk/) Python package instead, and update imports to use `qdk` and its submodules.

## Other noteable changes

- Circuit-Editor and Visualization Re-Architecting and Tests by @ScottCarda-MS in [#3425](https://github.com/microsoft/qdk/pull/3425)
- Fix multiplatform pipeline error for macos-latest by @joao-boechat in [#3543](https://github.com/microsoft/qdk/pull/3543)
- Enable source maps in source/npm/qsharp/src by @amcasey in [#3542](https://github.com/microsoft/qdk/pull/3542)
- Allow overriding github deps with local deps using env variables by @fedimser in [#3541](https://github.com/microsoft/qdk/pull/3541)
- Use a `+json` mimetype for the Q# config output so executed notebooks stay nbformat-valid by @ScottCarda-MS in [#3555](https://github.com/microsoft/qdk/pull/3555)
- Bloch Sphere Widget - Command and Dev Playground by @ScottCarda-MS in [#3306](https://github.com/microsoft/qdk/pull/3306)
- Drop redundant document updates in the LS by @amcasey in [#3534](https://github.com/microsoft/qdk/pull/3534)
- Delay squiggles by @amcasey in [#3545](https://github.com/microsoft/qdk/pull/3545)
- Unified GPU shaders by @billti in [#3483](https://github.com/microsoft/qdk/pull/3483)
- Allow dynamic constant values to coerce to static across callable boundaries in RCA by @swernli in [#3502](https://github.com/microsoft/qdk/pull/3502)
- Reject recursive user-defined types at type-check time by @idavis in [#3546](https://github.com/microsoft/qdk/pull/3546)
- Remove CPU Full State Noiseless Simulator by @joao-boechat in [#3565](https://github.com/microsoft/qdk/pull/3565)
- Prevent code meant only for simulation from leaking into generated quantum programs and analysis by @idavis in [#3540](https://github.com/microsoft/qdk/pull/3540)
- Emitted ir functions now have internal linkage by @idavis in [#3571](https://github.com/microsoft/qdk/pull/3571)
- New `parallel` expression in Q# by @swernli in [#3298](https://github.com/microsoft/qdk/pull/3298)
- Support emission of locally constant arrays with dynamic contents by @swernli in [#3537](https://github.com/microsoft/qdk/pull/3537)
- Fix spec & perf issues, rename and decouple the OpenQASM crate (`qdk_openqasm_parser` -> `qdk_openqasm`) by @idavis in [#3553](https://github.com/microsoft/qdk/pull/3553)
- Drop `qsharp` Python Package by @ScottCarda-MS in [#3579](https://github.com/microsoft/qdk/pull/3579)
- Fix OpenQASM file includes on Windows while preserving valid Unix paths by @idavis in [#3590](https://github.com/microsoft/qdk/pull/3590)
- Introduce Python Notebook learning experience prototype by @amcasey in [#3526](https://github.com/microsoft/qdk/pull/3526)
- [QRE] Build trace from Q# program by @fedimser in [#3421](https://github.com/microsoft/qdk/pull/3421)
- Fix learning notebook tree navigation by @amcasey in [#3601](https://github.com/microsoft/qdk/pull/3601)
- [STIM] Support Generalized Pauli Product Gates by @joao-boechat in [#3556](https://github.com/microsoft/qdk/pull/3556)
- Introduce command and tools for venv creation by @amcasey in [#3554](https://github.com/microsoft/qdk/pull/3554)
- add the chemistry active space notebook course by @HABER7789 in [#3568](https://github.com/microsoft/qdk/pull/3568)
- Support readout noise in simulators and stim compiler by @joao-boechat in [#3581](https://github.com/microsoft/qdk/pull/3581)
- Optimize execution graph with expression specific nodes by @swernli in [#3603](https://github.com/microsoft/qdk/pull/3603)
- Add language samples for `parallel`, update notebooks by @swernli in [#3588](https://github.com/microsoft/qdk/pull/3588)
- Fix calculated compute properties for callables invoked from `parallel` exprs by @swernli in [#3592](https://github.com/microsoft/qdk/pull/3592)
- Guide the learning agent away from switching courses by @amcasey in [#3613](https://github.com/microsoft/qdk/pull/3613)
- [STIM] Support readout noise for MPP by @joao-boechat in [#3608](https://github.com/microsoft/qdk/pull/3608)
- Use relative import in QRE cirq interop to fix pyright by @swernli in [#3625](https://github.com/microsoft/qdk/pull/3625)
- [QRE] Show errors in case when resource estimation has no results. by @fedimser in [#3615](https://github.com/microsoft/qdk/pull/3615)
- Improve build build times by @idavis in [#3622](https://github.com/microsoft/qdk/pull/3622)
- Use mapped qubit ids in constant arrays to respect `Relabel` by @swernli in [#3626](https://github.com/microsoft/qdk/pull/3626)
- Circuit-Editor Multi-Target Gate Support by @ScottCarda-MS in [#3426](https://github.com/microsoft/qdk/pull/3426)
- Circuit-Editor Classical-Control Support by @ScottCarda-MS in [#3596](https://github.com/microsoft/qdk/pull/3596)
- Use theme aware SVG diagrams in the chemistry QPE course by @HABER7789 in [#3631](https://github.com/microsoft/qdk/pull/3631)
- Add python widget for Bloch Sphere by @ScottCarda-MS in [#3595](https://github.com/microsoft/qdk/pull/3595)
- RCA Perf: Remove early termination check in `analyze_expr_while` by @swernli in [#3623](https://github.com/microsoft/qdk/pull/3623)
- Skip loop normalization when package uses no loop control by @swernli in [#3628](https://github.com/microsoft/qdk/pull/3628)
- RCA Perf: Perform aggregation in-place rather than returning new instances. by @swernli in [#3619](https://github.com/microsoft/qdk/pull/3619)
- Fix panic in `source/language_service/src/name_locator.rs` by @swernli in [#3636](https://github.com/microsoft/qdk/pull/3636)
- Add stabilizer branching for non-Clifford simulation by @billti in [#3594](https://github.com/microsoft/qdk/pull/3594)
- Add the `qdk.openqasm` parser and semantic analysis Python API by @idavis in [#3580](https://github.com/microsoft/qdk/pull/3580)
- [STIM] Support peek_loss by @joao-boechat in [#3550](https://github.com/microsoft/qdk/pull/3550)
- Use only cirq-core in integration tests by @swernli in [#3642](https://github.com/microsoft/qdk/pull/3642)
- Enable user friendly angles in circuits by @idavis in [#3599](https://github.com/microsoft/qdk/pull/3599)
- Stop expr ty errors from cascading in gate operands during OpenQASM lowering by @idavis in [#3644](https://github.com/microsoft/qdk/pull/3644)
- [STIM] Introduce non-Clifford gates to qdk-stim by @joao-boechat in [#3643](https://github.com/microsoft/qdk/pull/3643)
- Fix panic caused by using wrong offset in trace logging by @amcasey in [#3648](https://github.com/microsoft/qdk/pull/3648)
- Fix OpenQASM errors when editing unsaved files by @idavis in [#3650](https://github.com/microsoft/qdk/pull/3650)
- [Circuit renderer] Add attribute to hide wrapper operations from circuit diagrams by @fedimser in [#3630](https://github.com/microsoft/qdk/pull/3630)
- Open notebooks at the top when switching courses or resetting a unit by @HABER7789 in [#3654](https://github.com/microsoft/qdk/pull/3654)
- Use `PackageSpan` in Capability Errors to fix panic by @swernli in [#3656](https://github.com/microsoft/qdk/pull/3656)
- Handle binop with dynamic constant `BigInt` values by @swernli in [#3660](https://github.com/microsoft/qdk/pull/3660)
- Pin ipykernel to 6.x to avoid Jupyter kernel startup hangs by @HABER7789 in [#3661](https://github.com/microsoft/qdk/pull/3661)
- Fix dynamic result bugs in GPU simulator by @joao-boechat in [#3663](https://github.com/microsoft/qdk/pull/3663)
- Add unit to unit navigation links to Chemistry QPE notebooks by @HABER7789 in [#3646](https://github.com/microsoft/qdk/pull/3646)
- Add Samples for Physical Qubit Addressing Mode by @ScottCarda-MS in [#3657](https://github.com/microsoft/qdk/pull/3657)
- Fixed errors in teleportation kata by @filipw in [#3651](https://github.com/microsoft/qdk/pull/3651)
- [QRE] Automatic error analysis for empty resource estimates by @fedimser in [#3659](https://github.com/microsoft/qdk/pull/3659)
- Course authoring guide for QDK Learning courses by @HABER7789 in [#3655](https://github.com/microsoft/qdk/pull/3655)
- [STIM] Finalize non-Clifford support by @joao-boechat in [#3647](https://github.com/microsoft/qdk/pull/3647)
- [Circuit renderer] Support user-provided input sizes for circuit rendering by @fedimser in [#3658](https://github.com/microsoft/qdk/pull/3658)

**Full Changelog**: <https://github.com/microsoft/qdk/compare/v1.31.0...v1.32.0>

## v1.31.0

Below are some of the highlights for the 1.31 release of the QDK.

### Break & Continue

With this release, we have added support for the `break` and `continue` keywords to Q# and OpenQASM. This doesn't unlock any new runtime capabilities (as equivalent logic is expressible with existing loop and conditional constructs) but it does allow for much more concise and natural-looking code. For example in OpenQASM,

```qasm
int[32] i = 0;

while (i < 10) {
    i += 1;
    // continue to the next loop iteration
    if (i == 2) {
        continue;
    }

    // some program

    // break out of loop
    if (i == 4) {
        break;
    }

    // more program
}
```

And in Q#,

```qsharp
operation Foo(q : Qubit[], stopAt : Int) : Unit {
    let n = Length(q);

    // Break and continue act on the innermost enclosing loop body
    // They can also appear in while and repeat bodies.
    for i in 1..n-2 {
        if i == stopAt {
            break;
        }
        if i % 2 == 0 {
            continue;
        }
        CX(q[0], q[i+1]);
    }
}
```

### Running Q# tests from Python

Q# supports writing unit tests (as operations annotated with `@Test`). Previously, these were only runnable within the VS Code UI. Now you can use the `qdk.test_utils.run_tests` Python API to run all unit tests in your Q# package.

```python
from qdk import qsharp
from qdk.test_utils import run_tests

qsharp.eval("""
import Std.Diagnostics.Fact;

@Test()
operation MyTest() : Unit {
    Fact(2 + 2 == 4, "assertion failed");
}
""")

run_tests()
```

### Compile-time configuration

You can now specify a compile-time configuration (as a Python dictionary passed to `qsharp.init` or the `qdk.Context` constructor) and access it in Q# code using `Std.Core.ConfigValue`. Calls to `Std.Core.ConfigValue` will be replaced with the provided values at compilation time.

```python
from qdk import qsharp, code

qsharp.init(qdk_config={"size": 10, "angle": 2.0})

qsharp.eval("""
import Std.Core.ConfigValue;

operation Foo() : Result[] {
    let size = ConfigValue("size", 1);
    let angle = ConfigValue("angle", 0.0);

    use qs = Qubit[size];

    for q in qs {
        Rx(angle, q);
    }
    MResetEachZ(qs)
}
""")

code.Foo()
```

See the <https://github.com/microsoft/qdk/tree/main/source/qdk_package#configuration-map> documentation for more details.

### New Arithmetic library

A new library for advanced quantum arithmetic operations has been added. The library is available at <https://github.com/microsoft/qdk/tree/main/library/arithmetic>, and can be used by Q# projects as outlined in <https://learn.microsoft.com/en-us/azure/quantum/how-to-work-with-qsharp-projects#configure-the-manifest-files>.

### Determine if running under Resource Estimation

You can now determine whether code is being executed in resource estimation mode via the new `Std.ResourceEstimation.IsResourceEstimating` API. This can be useful if you want different behavior for resource estimation versus running code on a simulator or quantum hardware.

For example, if you have a loop, you can use `Std.ResourceEstimation.RepeatEstimates` in resource estimation mode, and a `for` loop otherwise.

### Classical arithmetic functions

When working on arithmetic algorithms, it can be useful to define an operation that applies a function to a quantum register without implementing it.

Now you can do this in Q# using `Std.ArithmeticTestUtils.ApplyClassicalFunction`. It takes an `n`-qubit quantum register and a Q# function `f : (BigInt) -> BigInt` that represents a bijection on `0..2^n-1`. The effect of this operation is equivalent to applying a unitary operation that maps `|x>` to `|f(x)>`.

We also provide a multi-register version (`Std.ArithmeticTestUtils.ApplyClassicalFunctionN`).

For example, you can represent in-place addition (equivalent to `Std.Arithmetic.IncByLE`) as follows:

```qsharp
import Std.ArithmeticTestUtils.ApplyClassicalFunctionN;
operation IncByLE(xs : Qubit[], ys : Qubit[]) : Unit is Ctl {
    let mod = 1L << Length(ys);
    ApplyClassicalFunctionN(a -> [a[0], (a[0]+a[1])%mod], [xs, ys]);
}
```

### Arithmetic test helpers

When writing tests for arithmetic operations, we typically allocate registers, write inputs to them, apply an operation, and read the outputs. We added a helper `Std.ArithmeticTestUtils.TestArithmeticOp` to do all that, which can be used in Q# unit tests.

We also added a convenient Python wrapper around `TestArithmeticOp`, called `ArithmeticOpTester`, that allows you to write unit tests for arithmetic operations in Python. For example, this is how to write a test for `Std.Arithmetic.IncByLE` that checks this operation on 5 random inputs:

```python
import random
from qdk.test_utils import ArithmeticOpTester
n = 10
tester = ArithmeticOpTester("Std.Arithmetic.IncByLE", [n, n])
for _ in range(5):
    x, y = random.randint(0, 2**n - 1), random.randint(0, 2**n - 1)
    assert tester.run([x, y]) == [x, (x + y) % (2**n)]
```

This feature is intended for developing and testing quantum algorithms and is currently supported only by the sparse simulator.

## Other notable changes

- Implement `PostSelectZ` for Clifford simulation by @swernli in [3335](https://github.com/microsoft/qdk/pull/3335)
- Move openqasm parser out of the compiler by @idavis in [3387](https://github.com/microsoft/qdk/pull/3387)
- Document Std.Random callables as simulation-only by @amcasey in [3450](https://github.com/microsoft/qdk/pull/3450)
- Standardize error codes with "Qdk." prefix by @joao-boechat in [3420](https://github.com/microsoft/qdk/pull/3420)
- Fix Typo in "|0〉, |+〉 or Inconclusive?" Kata by @Advay17 in [3457](https://github.com/microsoft/qdk/pull/3457)
- Fix unexpected loop variables in partial eval by falling back to static values by @swernli in [3456](https://github.com/microsoft/qdk/pull/3456)
- Type checking for Python code by @fedimser in [3382](https://github.com/microsoft/qdk/pull/3382)
- Update prepare/select scoping rules in stim by @joao-boechat in [3454](https://github.com/microsoft/qdk/pull/3454)
- Send telemetry for wasm panics by @amcasey in [3443](https://github.com/microsoft/qdk/pull/3443)
- Move VS Code AI files into special folder by @amcasey in [3468](https://github.com/microsoft/qdk/pull/3468)
- Updated TM grammar by @filipw in [3444](https://github.com/microsoft/qdk/pull/3444)
- Add Python type annotations by @fedimser in [3467](https://github.com/microsoft/qdk/pull/3467)
- Paulimer upgrade by @orpuente-MS in [3465](https://github.com/microsoft/qdk/pull/3465)
- [Context] Use \_get_context_or_default in global APIs by @fedimser in [3429](https://github.com/microsoft/qdk/pull/3429)
- Running Q# tests from Python by @fedimser in [3423](https://github.com/microsoft/qdk/pull/3423)
- Arithmetic test utils by @fedimser in [3400](https://github.com/microsoft/qdk/pull/3400)
- Support negated targets in stim collapsing gates by @joao-boechat in [3455](https://github.com/microsoft/qdk/pull/3455)
- Handle loss in stim control flow by @joao-boechat in [3459](https://github.com/microsoft/qdk/pull/3459)
- fix deprecated assign update expression for nested expressions by @HABER7789 in [3482](https://github.com/microsoft/qdk/pull/3482)
- update deq language by @yuewuo in [3466](https://github.com/microsoft/qdk/pull/3466)
- Handle corrupt kata progress by @amcasey in [3472](https://github.com/microsoft/qdk/pull/3472)
- Katas use Auto if Haiku 4.5 unavailable by @amcasey in [3473](https://github.com/microsoft/qdk/pull/3473)
- Add Std.ResourceEstimation.IsResourceEstimating intrinsic by @fedimser in [3132](https://github.com/microsoft/qdk/pull/3132)
- switch OpenQASM grammar from variable length to fixed length lookbehind by @filipw in [3480](https://github.com/microsoft/qdk/pull/3480)
- Avoid spurious out-of-bounds error on iterating over empty array by @swernli in [3490](https://github.com/microsoft/qdk/pull/3490)
- allow repeat-until loops in functions by @HABER7789 in [3489](https://github.com/microsoft/qdk/pull/3489)
- Std.Core.ConfigValue by @fedimser in [3486](https://github.com/microsoft/qdk/pull/3486)
- docs: added link to playground by @dibrinsofor in [3475](https://github.com/microsoft/qdk/pull/3475)
- Recursive HOF specialization remaps self call to specialization by @idavis in [3458](https://github.com/microsoft/qdk/pull/3458)
- Add classical output recording to QIR simulators by @orpuente-MS in [3435](https://github.com/microsoft/qdk/pull/3435)
- Raise Python type checking level to Standard by @fedimser in [3496](https://github.com/microsoft/qdk/pull/3496)
- Prevent divergent types from flowing out of loop and conjugate exprs by @swernli in [3507](https://github.com/microsoft/qdk/pull/3507)
- Allow blocks in interpolated string expressions by @HABER7789 in [3503](https://github.com/microsoft/qdk/pull/3503)
- [Stim] Optimize noise intrinsic emission and support more noise instructions by @joao-boechat in [3484](https://github.com/microsoft/qdk/pull/3484)
- [STIM] SELECT block improvements + support for REPEAT by @joao-boechat in [3499](https://github.com/microsoft/qdk/pull/3499)
- Fix a bug in Compiler::new by @fedimser in [3509](https://github.com/microsoft/qdk/pull/3509)
- Support qdk_config in qsharp.init (and rename qsharp_config to qdk_config) by @fedimser in [3504](https://github.com/microsoft/qdk/pull/3504)
- Update grammar file by @ScottCarda-MS in [3508](https://github.com/microsoft/qdk/pull/3508)
- npm fixes by @billti in [3519](https://github.com/microsoft/qdk/pull/3519)
- Switch from fat to thin lto by @joao-boechat in [3524](https://github.com/microsoft/qdk/pull/3524)
- Break and continue support by @idavis in [3451](https://github.com/microsoft/qdk/pull/3451)
- Add arithmetic library by @fedimser in [3523](https://github.com/microsoft/qdk/pull/3523)
- Reference test_utils in documentation. by @fedimser in [3527](https://github.com/microsoft/qdk/pull/3527)

## New Contributors

- @Advay17 made their first contribution in [3457](https://github.com/microsoft/qdk/pull/3457)
- @HABER7789 made their first contribution in [3482](https://github.com/microsoft/qdk/pull/3482)
- @dibrinsofor made their first contribution in [3475](https://github.com/microsoft/qdk/pull/3475)

**Full Changelog**: <https://github.com/microsoft/qdk/compare/v1.30.0...v1.31.0>

## v1.30.0

Below are some of the highlights for the 1.30 release of the QDK.

### Adaptive profile capabilities

[QIR](https://github.com/microsoft/qdk/wiki/QIR) is the industry standard format that the QDK compiles programs into from various quantum languages (Q\#, OpenQASM, Qiskit, etc), and is how programs are sent to quantum computers for execution, such as through Azure Quantum. It is also the format some of the QDK simulators use, such as the Stabilizer and GPU state vector simulators.

QIR specifies different `profiles` that dictate what instructions it may contain, and the profile may contain [optional features](https://github.com/qir-alliance/qir-spec/blob/main/specification/profiles/Adaptive_Profile.md#optional-capabilities). In this release, we have added a number of these "optional" features in the code generation for the "Adaptive" profile.

Several of these features don't directly affect what your code can express, but they can significantly impact performance. For example, by being able to directly express loops (rather than having to unroll them) and calls (rather than having to inline them) compilation time can be greatly reduced and compiled program size significantly decreased. In the most notable cases internally, we observed both improve by orders of magnitude.

One concrete example of a newly supported capability is unbounded loops, such as the "repeat-until-success" pattern. The below is a contrived but minimal example of a "repeat-until-success" loop that now compiles to QIR. (Previously, this would have given a "cannot have a loop with a dynamic condition" error).

```qsharp
@EntryPoint(Adaptive)
operation Main() : Int {
    mutable iterations = 0;
    use qubit = Qubit();

    // Loop until the measurement of the qubit in the Z basis returns One
    repeat {
        iterations += 1;
        Rx(0.1, qubit);
    } until MResetZ(qubit) == One;

    // Return the number of iterations it took to measure the desired state
    iterations
}
```

The `Adaptive` capabilities are a work in progress. Please check the wiki page at <https://github.com/microsoft/qdk/wiki/QIR> for the latest capabilities, limitations, and known issues. As always, please log an issue at <https://github.com/microsoft/qdk/issues> for any bugs, questions, or feature requests.

### New quick-fixes

Several new Quick Fixes have been added this release. The first is to add missing import statements.

<video src="https://raw.githubusercontent.com/microsoft/qdk/main/media/import-quickfix.mp4" autoplay loop muted playsinline></video>

Another common coding error is to pass a single qubit where a qubit array was expected, such as in Controlled functors.
For example, the code `Controlled SX(qs[0], qs[1]);` gives an error of "type error: expected Qubit[], found Qubit", and the "Convert to single element array" Quick Fix will change the code to be `Controlled SX([qs[0]], qs[1]);`, resolving the error.

### Simulator loss policies

The [noise model](https://learn.microsoft.com/en-us/azure/quantum/qdk-simulator-noise-models) that can be applied to quantum simulations now support specifying a "loss policy", which describes the behavior of a two-qubit gate when one of the qubits is lost.

Previously the behavior was always to skip the two-qubit operation if one qubit is marked as "lost". This makes sense, for example, if mathematically you treat a lost qubit as being in the $\ket{0}$ state, then gates such as CX and CZ are effectively no-ops if one qubit is lost. On some quantum machines, the effect of a two-qubit gate may differ. The "loss policy" can now specify the desired behavior, for example:

```python
from qdk.simulation import NoiseConfig, LossPolicy, run_qir
qir = ... # get the compiled program

noise = NoiseConfig()
noise.cz.on_loss   = LossPolicy.SKIP               # if one of the qubits is lost, skip the unitary
noise.cx.on_loss   = LossPolicy.PROPAGATE          # if one of the qubits is lost, lose the other one also
noise.rxx.on_loss  = LossPolicy.DEGRADE            # degrade to a single qubit gate, i.e. rx on the remaining qubit
noise.ryy.on_loss  = LossPolicy.RESIDUAL_S_DAGGER  # apply an S_DAG to the remaining qubits
noise.swap.on_loss = LossPolicy.APPLY_ANYWAY       # if swap is implemented as a relabel, then it still applies

# Works with all simulator types, in any profile.
run_qir(qir, shots=100, noise=noise, type="clifford")
```

## Other notable changes

- Support --editable flag by @billti in [3224](https://github.com/microsoft/qdk/pull/3224)
- Bump rand by @billti in [3239](https://github.com/microsoft/qdk/pull/3239)
- Add correlated noise sample by @orpuente-MS in [3264](https://github.com/microsoft/qdk/pull/3264)
- Fix stale selection in Learning panel by @amcasey in [3265](https://github.com/microsoft/qdk/pull/3265)
- Add some tests to validate the qsharp API surface by @ScottCarda-MS in [3270](https://github.com/microsoft/qdk/pull/3270)
- Handle missing rparen on call by @amcasey in [3279](https://github.com/microsoft/qdk/pull/3279)
- Add `frem`, `fptoui`, `uitofp` instructions to QIR simulators by @orpuente-MS in [3268](https://github.com/microsoft/qdk/pull/3268)
- Updates to qubit models by @msoeken in [3257](https://github.com/microsoft/qdk/pull/3257)
- Add default `dim=2` to Cirq QRE qubit manager `qalloc` APIs by @fedimser with @Copilot in [3293](https://github.com/microsoft/qdk/pull/3293)
- Gray out excluded code by @sorin-bolos in [3295](https://github.com/microsoft/qdk/pull/3295)
- Add auto-import quickfix for unresolved names by @sorin-bolos in [3294](https://github.com/microsoft/qdk/pull/3294)
- feat: supported openqasm support to the playground along with its ast, hir and rir by @Gmin2 in [3289](https://github.com/microsoft/qdk/pull/3289)
- Surface multiple solutions for katas that have them by @amcasey in [3275](https://github.com/microsoft/qdk/pull/3275)
- Update error span for call argument type mismatch by @amcasey in [3287](https://github.com/microsoft/qdk/pull/3287)
- feat(python): load visual circuits directly in Context by @tzh476 in [3291](https://github.com/microsoft/qdk/pull/3291)
- add deq language syntax highlight by @yuewuo in [3316](https://github.com/microsoft/qdk/pull/3316)
- Update Python API to avoid private types in public signatures by @ScottCarda-MS in [3278](https://github.com/microsoft/qdk/pull/3278)
- Fix panic in call expr type inference by @amcasey in [3314](https://github.com/microsoft/qdk/pull/3314)
- Rename `Adaptive_RIFLA` to just `Adaptive` by @swernli in [3338](https://github.com/microsoft/qdk/pull/3338)
- Add a code fix for should-have-been-array by @amcasey in [3330](https://github.com/microsoft/qdk/pull/3330)
- Track dynamic constants across call boundaries in RCA by @swernli in [3349](https://github.com/microsoft/qdk/pull/3349)
- Add initial support for simple IR functions in QIR by @idavis in [3344](https://github.com/microsoft/qdk/pull/3344)
- Add a helper to get action of an operation on a state by @fedimser in [3300](https://github.com/microsoft/qdk/pull/3300)
- Update service.ts to so that pressing next on the last kata works by @xhaidendsouza in [3354](https://github.com/microsoft/qdk/pull/3354)
- Fix for reading `qdk.qir.profile` pragma in playground by @swernli in [3371](https://github.com/microsoft/qdk/pull/3371)
- Stim compiler by @joao-boechat in [3305](https://github.com/microsoft/qdk/pull/3305)
- Added (Majorana) fermions to basic operator types. by @brad-lackey in [3360](https://github.com/microsoft/qdk/pull/3360)
- Simplify M to intrinsic def by @idavis in [3381](https://github.com/microsoft/qdk/pull/3381)
- Add code fix for double literal without dot by @amcasey in [3352](https://github.com/microsoft/qdk/pull/3352)
- Have RCA reject unsafe qubit release from dynamic context by @swernli in [3395](https://github.com/microsoft/qdk/pull/3395)
- Add Adaptive target profile completions and OpenQASM pragma/annotation completions by @idavis in [3396](https://github.com/microsoft/qdk/pull/3396)
- Update default profile selection. by @idavis in [3399](https://github.com/microsoft/qdk/pull/3399)
- Increase adaptive GPU shader max registers by @orpuente-MS in [3402](https://github.com/microsoft/qdk/pull/3402)
- Fix pauli noise on qubit registers by @orpuente-MS in [3405](https://github.com/microsoft/qdk/pull/3405)
- Add tests for the Stim compiler by @orpuente-MS in [3376](https://github.com/microsoft/qdk/pull/3376)
- Workspace links by @billti in [3404](https://github.com/microsoft/qdk/pull/3404)
- Fix QIR generation panic on mutable qubit variables by @swernli in [3411](https://github.com/microsoft/qdk/pull/3411)
- Types for target modeling (qubit, QECStrategy, Target) and tests by @msoeken in [3414](https://github.com/microsoft/qdk/pull/3414)
- Add support for PREPARE block in stim by @joao-boechat in [3409](https://github.com/microsoft/qdk/pull/3409)
- Allow adaptive `NeutralAtomDevice` simulation by @orpuente-MS in [3413](https://github.com/microsoft/qdk/pull/3413)
- Syntax Highlighting for Stim Grammar by @ScottCarda-MS in [3385](https://github.com/microsoft/qdk/pull/3385)
- Support classically controlled gates in Stim by @joao-boechat in [3417](https://github.com/microsoft/qdk/pull/3417)
- Add loss policies to `NoiseConfig` to express different kinds of behavior on lost qubits by @orpuente-MS in [3302](https://github.com/microsoft/qdk/pull/3302)
- Fallback to profile used in init if any during openqasm.compile @swernli in [3436](https://github.com/microsoft/qdk/pull/3436)

## New Contributors

- @sorin-bolos made their first contribution in [3295](https://github.com/microsoft/qdk/pull/3295)
- @Gmin2 made their first contribution in [3289](https://github.com/microsoft/qdk/pull/3289)
- @tzh476 made their first contribution in [3291](https://github.com/microsoft/qdk/pull/3291)
- @yuewuo made their first contribution in [3316](https://github.com/microsoft/qdk/pull/3316)
- @xhaidendsouza made their first contribution in [3354](https://github.com/microsoft/qdk/pull/3354)

**Full Changelog**: <https://github.com/microsoft/qdk/compare/v1.29.0...v1.30.0>

## v1.29.0

### QDK Learning experience

This release introduces a new learning experience that tightly integrates the QDK developer tools with GitHub Copilot.

With learning content now in the same rich environment used to develop quantum programs, backed by the latest AI models and editor integration from VS Code and GitHub Copilot, you can rapidly switch between learning, experimenting, and developing.

To get started, navigate to the new _Microsoft Quantum_ icon on the activity bar (see next section), and click on _Start learning_. Copilot will then create a folder structure in your current workspace to track progress, bring up a list of lessons to work through, and help guide you through exercises, answer questions, or explore concepts further.

<video src="https://raw.githubusercontent.com/microsoft/qdk/main/media/kata.mp4" autoplay loop muted playsinline></video>

If you need help getting GitHub Copilot configured in VS Code, see the docs at <https://code.visualstudio.com/docs/copilot/setup>.

This is a new feature and we will continue iterating on the experience. As always, if you have any suggestions or encounter any issues, please log them at <https://github.com/microsoft/qdk/issues> .

### New Microsoft Quantum icon in the VS Code activity bar

In this release we have added a _Microsoft Quantum_ area to the VS Code Activity Bar, identified by the Möbius strip icon. This area contains the new _QDK Learning_ experience outlined above, and is the new home for the _Quantum Workspaces_ container for connecting to Azure Quantum that previously lived in the _Explorer_ view.

<img width="360" alt="image" src="https://raw.githubusercontent.com/microsoft/qdk/main/media/activity-bar.webp" />

### Deprecation of the qsharp Python package

With this release we have moved the Python implementation out of the `qsharp` package and into the `qdk` package, and marked the `qsharp` package as deprecated. If you import directly from the `qsharp` package in Python you will get a warning to use the `qdk` package and its submodules instead.

Besides the warning, there should be no change in functionality during the transition. We encourage you to update any code that imports directly from `qsharp` to use this new pattern, as the deprecated package will stop shipping in a future release.

### Clifford simulation

When using the Python APIs `qdk.qsharp.run` or `qdk.openqasm.run` to run a quantum simulation, you may now pass a `type="clifford"` argument to indicate that the simulation should run on the Clifford simulator rather than the default sparse simulator.

Clifford simulation scales to a much higher number of qubits, but only supports a restricted set of quantum operations. See the page at <https://learn.microsoft.com/en-us/azure/quantum/simulators-overview-qdk> for more details.

### Isolated Python context

Previously when evaluating or running Q# or QASM code in a Python environment, all interactions occurred in a single global interpreter. This reliance on global state was less than ideal for code that expected a clean environment. This release includes a new `qdk.Context` API to create a separate quantum interpreter from the global one. The returned context has an API similar to the top level API, e.g.

```python
import qdk

ctx = qdk.Context()
ctx.eval("operation Main() : Result { use q = Qubit(); X(q); MResetZ(q) }")
assert ctx.run("Main()", 2) == [qdk.Result.One, qdk.Result.One]
```

See the PR at [3208](https://github.com/microsoft/qdk/pull/3208) for more details.

### Custom parameters for job submission via VS Code

The Python API to submit jobs to the Azure Quantum service has always had the ability to attach custom parameters with job submission. With this release, we've added the ability to set per-target custom parameters in VS Code, which will then be attached to any job submitted via the Quantum Workspaces tree view or GitHub Copilot tools.

See the PR at [3222](https://github.com/microsoft/qdk/pull/3222) for more details.

### Update Python API documentation

The Python API documentation has been cleaned up and refreshed for this release. The improvements should be noticeable both in the Python code editor via IntelliSense, as well as the online documentation at <https://learn.microsoft.com/en-us/python/qdk/qdk>

## Other notable changes

- Provide lhs_span to binop errors when necessary by @joao-boechat in [3185](https://github.com/microsoft/qdk/pull/3185)
- Enable Clifford simulation in `qsharp.run` by @swernli in [3164](https://github.com/microsoft/qdk/pull/3164)
- Optimize H/Rx/Ry in sparse sim by @swernli in [3196](https://github.com/microsoft/qdk/pull/3196)
- Fix azure error logging by @joao-boechat in [3197](https://github.com/microsoft/qdk/pull/3197)
- Fix debugger error formatting in circuit panel by @joao-boechat in [3191](https://github.com/microsoft/qdk/pull/3191)
- Move contents of `qsharp` python package to `qdk` python package by @ScottCarda-MS in [3192](https://github.com/microsoft/qdk/pull/3192)
- Compute runtime of a trace by @msoeken in [3209](https://github.com/microsoft/qdk/pull/3209)
- QREv3 neutral atom models by @msoeken in [3211](https://github.com/microsoft/qdk/pull/3211)
- Replace deprecated Microsoft.Quantum._ namespace references with Std._ in library tests by @Copilot in [3161](https://github.com/microsoft/qdk/pull/3161)
- Added 8T->CCX and cultivation models by @msoeken in [3212](https://github.com/microsoft/qdk/pull/3212)
- Add Context API by @fedimser in [3208](https://github.com/microsoft/qdk/pull/3208)
- Add array support to QIR bytecode by @orpuente-MS in [3219](https://github.com/microsoft/qdk/pull/3219)
- Custom Job Params for Targets by @ScottCarda-MS in [3222](https://github.com/microsoft/qdk/pull/3222)
- Improve performance of `OutputRecordingPass` when processing QIR simulation results by @swernli in [3235](https://github.com/microsoft/qdk/pull/3235)
- Make prereqs.py specific about rust version by @amcasey in [3231](https://github.com/microsoft/qdk/pull/3231)
- Fix output processing on failed simulation by @swernli in [3237](https://github.com/microsoft/qdk/pull/3237)
- Add interactive Quantum Katas learning experience to VS Code extension by @minestarks in [3228](https://github.com/microsoft/qdk/pull/3228)
- Manual Memory-Compute qubits by @fedimser in [3204](https://github.com/microsoft/qdk/pull/3204)
- Learning panel: click-to-navigate, exercise reset, and layout cleanup by @minestarks in [3249](https://github.com/microsoft/qdk/pull/3249)
- Updated source, docstrings, and tests for qdk.magnets.trotter by @brad-lackey in [3226](https://github.com/microsoft/qdk/pull/3226)
- Update Python API Doc Strings by @ScottCarda-MS in [3225](https://github.com/microsoft/qdk/pull/3225)

## New Contributors

- @amcasey made their first contribution in https://github.com/microsoft/qdk/pull/3231

**Full Changelog**: <https://github.com/microsoft/qdk/compare/v1.28.0...v1.29.0>

## v1.28.0

Below are some of the highlights for the 1.28 release of the QDK.

### Resource Estimation v3

The Quantum Resource Estimation feature has been significantly rewritten to be far more capable of modeling and estimating quantum resource requirements across languages, frameworks, architectures, and modalities.

The new implementation is being rolled out in phases, and this initial release includes the Python APIs. The old QRE Python APIs and the VS Code `Estimate` CodeLens experience are now marked as deprecated.

For more details on the new APIs and examples of their usage, see the [QREv3 wiki page](https://aka.ms/qdk.QREv3).

### Improved simulator capabilities

In this release, we have exposed Python APIs to run QIR directly on the underlying simulators (the CPU state vector, Clifford, and density matrix simulators, and the GPU state vector simulator). The simulators have also been updated to handle programs generated for the _"QIR Adaptive Profile"_, meaning the quantum programs they run may contain mid-circuit measurements, conditional branching, loops, etc.

See the [QDK Simulators wiki page](https://github.com/microsoft/qdk/wiki/QDK-Python-Simulators) for more details.

### VS Code extension hosting

The [VS Code extension hosting](https://code.visualstudio.com/api/advanced-topics/extension-host) has been updated from being purely a [web extension](https://code.visualstudio.com/api/extension-guides/web-extensions) to being run in the local Node.js host when running on a desktop VS Code instance. This fixes issues that could be encountered when running in [remote configurations](https://code.visualstudio.com/api/advanced-topics/remote-extensions), such as when using WSL. This also lays the groundwork for future work on more agentic flows that require interacting with other local Node.js or Python processes (such as MCP Agents).

### Debugger "Break on entry"

The integrated quantum debugger for Q\# and OpenQASM used to always break on the first statement when launched. This now defaults to `false`. This can be configured via `launch.json` in VS Code, e.g.

```json
{
  "name": "Debug Q# file",
  "type": "qsharp",
  "request": "launch",
  "program": "${workspaceFolder}/samples/algorithms/Grover.qs",
  "stopOnEntry": true
}
```

## Other notable changes

- Simplify debugger breaking by @joao-boechat in [#3034](https://github.com/microsoft/qdk/pull/3034)
- Introduce QIR v2.1 Profile `Adaptive_RIFLA` by @swernli in [#3037](https://github.com/microsoft/qdk/pull/3037)
- Improvements to Q# library documentation by @filipw in [#3083](https://github.com/microsoft/qdk/pull/3083)
- Optimize `PreparePureStateD` by @swernli in [#3048](https://github.com/microsoft/qdk/pull/3048)
- Add loop emission to `Adaptive_RIFLA` by @swernli in [#3038](https://github.com/microsoft/qdk/pull/3038)
- Ignore dynamic `Fact` by @swernli in [#3098](https://github.com/microsoft/qdk/pull/3098)
- Bump wgpu by @billti in [#3100](https://github.com/microsoft/qdk/pull/3100)
- add `DecomposeCcxPass` to `run_qir_cpu` by @orpuente-MS in [#3107](https://github.com/microsoft/qdk/pull/3107)
- Enable running the VS Code extension host on the workspace (Node.js) by default by @joao-boechat in [#3093](https://github.com/microsoft/qdk/pull/3093)
- Use separate browser/node entrypoints instead of runtime environment detection by @minestarks in [#3121](https://github.com/microsoft/qdk/pull/3121)
- Bump quantum-sparse-sim to v0.9.4 by @fedimser in [#3122](https://github.com/microsoft/qdk/pull/3122)
- RIFLA: Support emission of loops over constant arrays by @swernli in [#3101](https://github.com/microsoft/qdk/pull/3101)
- Sccarda/python docs update by @ScottCarda-MS in [#3131](https://github.com/microsoft/qdk/pull/3131)
- Copy sparse simulator into QDK by @swernli in [#3137](https://github.com/microsoft/qdk/pull/3137)
- Upgrade pyqir to v0.12.3 by @orpuente-MS in [#3130](https://github.com/microsoft/qdk/pull/3130)
- RIFLA: Support iteration over arrays of qubits by @swernli in [#3103](https://github.com/microsoft/qdk/pull/3103)
- QRE Update by @msoeken in [#3090](https://github.com/microsoft/qdk/pull/3090)
- Update Python Docs for `qdk` package by @ScottCarda-MS in [#3144](https://github.com/microsoft/qdk/pull/3144)
- Copilot skill file updates by @minestarks in [#3154](https://github.com/microsoft/qdk/pull/3154)
- Remove legacy Jupyter CodeMirror Q# syntax highlighting injection by @Copilot in [#3140](https://github.com/microsoft/qdk/pull/3140)
- Fix run command hanging on compile errors for OpenQASM and Q# programs by @minestarks in [#3155](https://github.com/microsoft/qdk/pull/3155)
- Re-export python simulators from `qdk.simulation` by @orpuente-MS in [#3145](https://github.com/microsoft/qdk/pull/3145)
- Default to OpenQASM semantics on compile by @swernli in [#3167](https://github.com/microsoft/qdk/pull/3167)
- Align gpu and cpu loss behavior by @orpuente-MS in [#3129](https://github.com/microsoft/qdk/pull/3129)
- Adaptive Profile support for CPU-full-state and Clifford simulators by @orpuente-MS in [#3086](https://github.com/microsoft/qdk/pull/3086)
- Sample notebooks for QRE update by @msoeken in [#3110](https://github.com/microsoft/qdk/pull/3110)
- Add orbital entanglement diagram widget by @nabbelbabbel in [#2974](https://github.com/microsoft/qdk/pull/2974)
- Add deprecation messages for current QRE by @msoeken in [#3170](https://github.com/microsoft/qdk/pull/3170)

## New Contributors

- @nabbelbabbel made their first contribution in https://github.com/microsoft/qdk/pull/2974

**Full Changelog**: <https://github.com/microsoft/qdk/compare/v1.27.0...v1.28.0>

## v1.27.0

Below are some of the highlights for the 1.27 release of the QDK.

### Local neutral atom simulation for Cirq and Qiskit

You can now run your Cirq and Qiskit circuits on the local neutral atom simulator. The new `NeutralAtomSampler` (for Cirq) and `NeutralAtomBackend` (for Qiskit) let you submit circuits and simulate noisy neutral atom hardware locally, including qubit loss modeling.

For Cirq, the sampler implements `cirq.Sampler`, so it integrates seamlessly with existing Cirq workflows. Results include both a standard Cirq-compatible view (with loss shots filtered out) and raw data with loss markers for more detailed analysis:

```python
from qdk.cirq import NeutralAtomSampler
from qdk.simulation import NoiseConfig

noise = NoiseConfig()
noise.rz.loss = 0.08
result = NeutralAtomSampler(noise=noise, seed=42).run(circuit, repetitions=1000)
```

For Qiskit, the backend provides a `NeutralAtomTarget` and transpiles circuits into the native gate set (`rz`, `sx`, `cz`):

```python
from qdk.simulation import NeutralAtomBackend, NoiseConfig

backend = NeutralAtomBackend()
native_circuit = transpile(circuit, backend=backend)
job = backend.run(native_circuit, shots=1000, noise=NoiseConfig())
```

See the [neutral atom simulator sample notebook](https://github.com/microsoft/qdk/blob/main/samples/python_interop/neutral_atom_simulator.ipynb) for a walkthrough.

### Updated samples for circuit compatibility

Many of the [built-in samples](https://github.com/microsoft/qdk/tree/main/samples) have been updated so they can now generate circuit diagrams and be submitted to Azure Quantum. Previously, some samples used patterns that were incompatible with circuit generation, such as `Message` calls with dynamic values. These checks have been relaxed, and the samples have been restructured so that `Main()` is circuit-compatible while validation logic lives in separate `@Test()` operations. See [#2999](https://github.com/microsoft/qdk/pull/2999) for details.

### `PostSelectZ` operation

A new operation, `Std.Diagnostics.PostSelectZ`, allows a program to force the collapse of a given qubit to a specified state in the computational basis. This is useful in simulation (including simulation for circuit generation) and resource estimation. It is ignored during QIR code generation, so it does not affect hardware execution. See [#3017](https://github.com/microsoft/qdk/pull/3017) for details.

### Circuit visualization improvements

Classically controlled gate groups can now be expanded and collapsed in circuit diagrams, matching the behavior of other expandable groups. This provides a more consistent interaction model when exploring circuits with complex classical control flow. See [#2985](https://github.com/microsoft/qdk/pull/2985) for details.

## Other notable changes

- Add support for Adaptive_RIFL QIR programs in GPU simulator by @orpuente-MS in [#3039](https://github.com/microsoft/qdk/pull/3039)
- Support `NoiseConfig` for Q# and OpenQASM on sparse simulation by @swernli in [#3062](https://github.com/microsoft/qdk/pull/3062)
- Support explicit seed in `qsharp.run` by @swernli in [#3065](https://github.com/microsoft/qdk/pull/3065)
- Add `qdk-programming` Copilot skill for Q#, OpenQASM and Python by @minestarks in [#3058](https://github.com/microsoft/qdk/pull/3058)
- Add Optional Data Overlay for MoleculeViewer by @wavefunction91 in [#3059](https://github.com/microsoft/qdk/pull/3059)
- RCA: Allow updates to mutable variables within a dynamic scope if the variable is also defined within that scope by @swernli in [#3053](https://github.com/microsoft/qdk/pull/3053)
- OpenQASM: Fix const propagation in bitarray-to-int promotion by @minestarks in [#3030](https://github.com/microsoft/qdk/pull/3030)
- Add `IntAsDouble` and `Truncate` support in QIR by @swernli in [#3024](https://github.com/microsoft/qdk/pull/3024)
- Fix collapse/expand issue by @ScottCarda-MS in [#3016](https://github.com/microsoft/qdk/pull/3016)
- Refactor RCA by @swernli in [#2835](https://github.com/microsoft/qdk/pull/2835), [#3015](https://github.com/microsoft/qdk/pull/3015)

**Full Changelog**: <https://github.com/microsoft/qdk/compare/v1.26.1...v1.27.0>

## v1.26.0

Below are some of the highlights for the 1.26 release of the QDK.

### Conditional branches in circuit diagrams

With this release, branches based on measurement results (e.g., `if (M(q) == One) { ... }`) are now shown in circuit diagrams as classically controlled operations, with a label indicating the measurement result that triggers the branch. This makes it easier to understand the structure of algorithms that involve mid-circuit measurements and classical control flow.

Note that the expression in the condition may result from complex processing on multiple measurement results, and the circuit will trace and correctly show the results involved in the condition, for example:

```qsharp
import Std.Math.PI;
operation Main() : Result {
    use q = Qubit();
    use reg = Qubit[2];

    ApplyToEach(H, reg);
    let num = MeasureInteger(reg);

    if num == 3 {
        Y(q);
    } else {
        Rx(PI() / 4.0, q);
    }

    MResetZ(q)
}
```

<img width="668" alt="image" src="https://raw.githubusercontent.com/microsoft/qdk/main/media/conditional_circuit.webp" />

As with other circuit operations or gates, clicking on the box for a conditional branch will navigate to the corresponding source code location.

### Quantum state visualizer in the circuit editor

The [Quantum Circuit Editor](https://learn.microsoft.com/en-us/azure/quantum/qdk-circuit-editor) now includes a state visualizer panel that shows the resulting quantum state from running the circuit, with live updates as the circuit is edited. It visualizes the probability density and phase for each basis state. The panel may be collapsed or expanded by clicking on the vertical divider.

<img width="833" alt="image" src="https://raw.githubusercontent.com/microsoft/qdk/main/media/editor_state_visualizer.webp" />

### Python improvements for language interop

You can now import OpenQASM code and use it directly as a Q# operation via `import_openqasm`:

```python
from qdk.openqasm import import_openqasm
from qdk import qsharp

import_openqasm("""
    include "stdgates.inc";
    qubit[2] qs;
    h qs[0];
    cx qs[0], qs[1];
""", name="Entangle")

qsharp.eval("{ use qs = Qubit[2]; Entangle(qs); MResetEachZ(qs) }")
# [One, One]
```

The QDK now also supports passing Q# callables across the Python boundary, enabling advanced coding patterns for composable code. Continuing from the sample above, we can define a Q# operation that takes another operation as an argument, and pass the code we imported from OpenQASM:

```python
qsharp.eval("""
operation TestAntiCorrelation(entangler : Qubit[] => Unit) : Result[] {
    use qs = Qubit[2];
    X(qs[1]);
    entangler(qs);
    MResetEachZ(qs)
}
""")

from qsharp.code import Entangle, TestAntiCorrelation

TestAntiCorrelation(Entangle)
# [Zero, One]
```

### Support for doc comments on struct fields

Doc comments on struct fields are now shown in the hover text for the field in VS Code. See the description in the PR at [#2891](https://github.com/microsoft/qdk/pull/2891) for details.

### New Table Lookup sample

We added a [Hypercube Lookup](https://github.com/microsoft/qdk/pull/2910/changes) sample demonstrating usage of the recently added [table lookup library](https://github.com/microsoft/qdk/tree/main/library/table_lookup). See the extensive comments in the sample's [Main.qs](https://github.com/microsoft/qdk/blob/main/samples/algorithms/HypercubeLookup/src/Main.qs) file for details.

## Other notable changes

- Use 'build' package to build wheels by @idavis in [#2822]<https://github.com/microsoft/qdk/pull/2822>
- Introduce a new lint: avoid block namespace by @filipw in [#2862]<https://github.com/microsoft/qdk/pull/2862>
- Fix copilot histogram display by @billti in [#2886]<https://github.com/microsoft/qdk/pull/2886>
- Show doc comments on hover of struct fields by @swernli in [#2891]<https://github.com/microsoft/qdk/pull/2891>
- Creating an explicit namespace with the same name as a callable breaks Python interop by @swernli in [#2896]<https://github.com/microsoft/qdk/pull/2896>
- Unresolved names in call expression avoid ambiguous type error by @swernli in [#2892]<https://github.com/microsoft/qdk/pull/2892>
- Fix issue with shadowing in `qsharp.code` by @swernli in [#2908]<https://github.com/microsoft/qdk/pull/2908>
- CSS updates by @billti in [#2899]<https://github.com/microsoft/qdk/pull/2899>
- Fix `**kwargs` typehints by @orpuente-MS in [#2884]<https://github.com/microsoft/qdk/pull/2884>
- Combine kernels for op application by @billti in [#2898]<https://github.com/microsoft/qdk/pull/2898>
- Better feedback on incorrect syntax for qubit allocation by @swernli in [#2897]<https://github.com/microsoft/qdk/pull/2897>
- Table lookup sample by @DmitryVasilevsky in [#2910]<https://github.com/microsoft/qdk/pull/2910>
- Add QIR noise intrinsic by @orpuente-MS in [#2915]<https://github.com/microsoft/qdk/pull/2915>
- Pointing to windows-2025 image on SDLSources stage by @igormasson in [#2918]<https://github.com/microsoft/qdk/pull/2918>
- Ket Labels on Results from Azure by @ScottCarda-MS in [#2917]<https://github.com/microsoft/qdk/pull/2917>
- Deprecate `borrow` keyword with Lint and Code-Action by @ScottCarda-MS in [#2929]<https://github.com/microsoft/qdk/pull/2929>
- [VSCode] Update to latest Quantum DP and CP api-version by @xinyi-joffre in [#2922]<https://github.com/microsoft/qdk/pull/2922>
- Atom visualizer improvements by @billti in [#2935]<https://github.com/microsoft/qdk/pull/2935>
- Add `load_csv_dir` method to `NoiseConfig` class by @orpuente-MS in [#2928]<https://github.com/microsoft/qdk/pull/2928>
- Added CY gate to GPU, CPU and Clifford simulators by @DmitryVasilevsky in [#2927]<https://github.com/microsoft/qdk/pull/2927>
- Circuit Editor State Visualization Panel by @ScottCarda-MS in [#2870]<https://github.com/microsoft/qdk/pull/2870>
- Allow Passing of Q# callables and closures in Python by @swernli in [#2940]<https://github.com/microsoft/qdk/pull/2940>
- Use tagged aggregates in QIR by @swernli in [#2964]<https://github.com/microsoft/qdk/pull/2964>
- Change `import_openqasm` to hoist qubits into the arguments of the generated Q# operation by @swernli in [#2920]<https://github.com/microsoft/qdk/pull/2920>
- Sign vsix before publishing by @idavis in [#2967]<https://github.com/microsoft/qdk/pull/2967>
- Get VSCode Extension, Manifest, and Signature files for Publishing by @idavis in [#2969]<https://github.com/microsoft/qdk/pull/2969>
- Reset gate and MZ in addition to MResetZ in GPU simulator by @DmitryVasilevsky in [#2939]<https://github.com/microsoft/qdk/pull/2939>
- Remove container creation when retrieving linked storage account from the service by @rigidit in [#2968]<https://github.com/microsoft/qdk/pull/2968>
- Update azure-quantum Python dependency by @swernli in [#2976]<https://github.com/microsoft/qdk/pull/2976>
- [Circuit Diagrams] 1 - RIR debug metadata by @minestarks in [#2942]<https://github.com/microsoft/qdk/pull/2942>
- [Circuit Diagrams] 2 - ASCII art changes to render conditionals and complex groups by @minestarks in [#2944]<https://github.com/microsoft/qdk/pull/2944>
- [Circuit Diagrams] 3 - SVG rendering changes for classically controlled circuits by @minestarks in [#2945]<https://github.com/microsoft/qdk/pull/2945>
- [Circuit diagrams] 4 - Show conditionals in circuits based on RIR debug metadata by @minestarks in [#2943]<https://github.com/microsoft/qdk/pull/2943>
- Fix zoom behavior in circuit diagrams by @minestarks in [#2979]<https://github.com/microsoft/qdk/pull/2979>

## New Contributors

- @igormasson made their first contribution in https://github.com/microsoft/qdk/pull/2918
- @rigidit made their first contribution in https://github.com/microsoft/qdk/pull/2968

**Full Changelog**: <https://github.com/microsoft/qdk/compare/v1.25.1...v1.26.0>

## v1.25.1

Below are some of the highlights for the 1.25 release of the QDK.

### Branding update

The QDK has been updated to reflect Microsoft's branding for quantum computing, including updating the name of the VS Code extension to "Microsoft Quantum Development Kit" and updating the extension logo to the Mobius strip design.

<img width="128" alt="mobius" src="https://raw.githubusercontent.com/microsoft/qdk/main/media/mobius_logo.webp" />

### New simulators

This release includes two new quantum simulators designed to provide high-performance noisy simulation and the ability to model qubit loss, which is an important "noise" consideration for neutral atom quantum hardware.

- The **Clifford simulator** efficiently simulates circuits composed of Clifford operations, and can scale to thousands of qubits and run thousands of shots in seconds. This simulator is ideal for simulating error correction codes or other research involving Clifford circuits.

- The **GPU simulator** uses GPU acceleration to simulate shots in parallel with high fidelity noise models. By leveraging the parallel processing power of modern GPUs, this simulator can handle wider (up to 27 qubits) and deeper circuits while modeling realistic noise and provide an order of magnitude speed-up over other simulators for certain challenging circuit types. By using a cross-platform GPU library, this simulator works on Windows, macOS, and Linux systems with compatible GPUs. (It will fall back to CPU simulation if no compatible GPU is found.)

Both simulators are currently exposed via the new `NeutralAtomDevice` Python class, and the noise models can be specified via the `NoiseConfig` class, both available in the `qdk.simulators` module. See the [Benzene](https://github.com/microsoft/qdk/tree/main/samples/notebooks/benzene_molecule) and [Carbon](https://github.com/microsoft/qdk/tree/main/samples/notebooks/carbon_error_correction) sample notebooks for examples of using these simulators.

When running the simulators with qubit loss configured, lost qubits will be indicated in the measurement results with the special `Loss` result value when using _raw_ labels, or with a `-` character when using _ket_ labels.

<img width="588" alt="NoiseConfig" src="https://raw.githubusercontent.com/microsoft/qdk/main/media/noise_with_loss.webp" />

### Neutral Atom device visualizer

The `NeutralAtomDevice` class includes a `show_trace` method that takes the compiled program and visualizes the execution on an animated representation of a neutral atom device. This allows users to see how qubits are manipulated over time, including gate operations, measurements, and movement. This visualization can help with understanding the unique characteristics of neutral atom hardware, and how programs map to operations on the physical device. See the notebooks mentioned in the prior section for example usage.

<video src="https://raw.githubusercontent.com/microsoft/qdk/main/media/atom_circuit.mp4" autoplay loop muted playsinline></video>

### Circuit visualization improvements

In circuit diagrams, loops (`for`, `while`, etc.) from the source code are now represented as expandable components. This makes for a more compact and readable diagram, especially for iterative algorithms.

This release also includes other usability improvements to circuit diagrams, including labels at the top of expanded components, the ability to navigate to the call site of an operation by clicking on the corresponding component in the circuit diagram, and automatic expansion of trivial components.

<video src="https://raw.githubusercontent.com/microsoft/qdk/main/media/circuit_groups.mp4" autoplay loop muted playsinline></video>

### Molecule visualizer

A `MoleculeViewer` class has been added to the collection of widgets (`from qdk.widgets import MoleculeViewer`) that can display 3D visualizations of molecules using data in `.xyz` and `.cube` formats. This is most useful when used in conjunction with the new [qdk-chemistry](https://pypi.org/project/qdk-chemistry/) package, which provides advanced tools for quantum chemistry exploration.

<img width="600" alt="MoleculeViewer" src="https://raw.githubusercontent.com/microsoft/qdk/main/media/molecule_widget.webp" />

### TableLookup library

A `Table Lookup` library has been implemented that provides efficient quantum implementations of table lookup operations. This library can be used to implement oracles for algorithms such as Grover's search, or to load classical data into quantum states for other algorithms. See <https://github.com/microsoft/qdk/tree/main/library/table_lookup> for the source, and the [Configure Q# projects as external dependencies](https://learn.microsoft.com/en-us/azure/quantum/how-to-work-with-qsharp-projects?tabs=tabid-qsharp%2Ctabid-qsharp-run#configure-q-projects-as-external-dependencies) documentation for how to reference libraries in your Q# projects.

## Other notable changes

- Update the pip install commands in notebook samples for qdk by @ScottCarda-MS in [#2811](https://github.com/microsoft/qdk/pull/2811)
- Split OpenQASM into parser and compiler crates by @idavis in [#2804](https://github.com/microsoft/qdk/pull/2804)
- Removing deps that are no longer needed by @idavis in [#2814](https://github.com/microsoft/qdk/pull/2814)
- Update PyO3 to v0.27.2 by @orpuente-MS in [#2816](https://github.com/microsoft/qdk/pull/2816)
- Propagating missing information in logical counts by @msoeken in [#2817](https://github.com/microsoft/qdk/pull/2817)
- Add debugger visualization for arrays by @idavis in [#2812](https://github.com/microsoft/qdk/pull/2812)
- Add optional `prune_classical_qubits` setting for circuit generation by @swernli in [#2802](https://github.com/microsoft/qdk/pull/2802)
- Updated comment to trig functions to mention radians by @DmitryVasilevsky in [#2825](https://github.com/microsoft/qdk/pull/2825)
- Update RIR reindex pass to avoid using extra qubits due to initial resets by @swernli in [#2829](https://github.com/microsoft/qdk/pull/2829)
- Circuit diagrams: Show source code links for grouped operations by @minestarks in [#2826](https://github.com/microsoft/qdk/pull/2826)
- Panic in Language Service: unexpected expr type in assignment by @swernli in [#2833](https://github.com/microsoft/qdk/pull/2833)
- Prohibit return statements in apply block by @swernli in [#2839](https://github.com/microsoft/qdk/pull/2839)
- Panic in QIR generation: "only some primitive types are supported" by @swernli in [#2831](https://github.com/microsoft/qdk/pull/2831)
- Add functor constraint pass to OpenQASM compiler by @orpuente-MS in [#2838](https://github.com/microsoft/qdk/pull/2838)
- Circuit diagrams: auto-expand all single nested operations by @minestarks in [#2842](https://github.com/microsoft/qdk/pull/2842)
- Fixed angle adjustment size bug by @filipw in [#2845](https://github.com/microsoft/qdk/pull/2845)
- Circuit diagrams: Group loops by @minestarks in [#2827](https://github.com/microsoft/qdk/pull/2827)
- First version of table lookup library by @DmitryVasilevsky in [#2834](https://github.com/microsoft/qdk/pull/2834)
- Circuit diagrams: Enable group_by_scope by default by @minestarks in [#2848](https://github.com/microsoft/qdk/pull/2848)
- Circuit diagrams: Add label above expanded groups by @minestarks in [#2843](https://github.com/microsoft/qdk/pull/2843)
- Support QDK_PYTHON_TELEMETRY environment variable by @minestarks in [#2858](https://github.com/microsoft/qdk/pull/2858)
- Update branding to Microsoft Quantum by @minestarks in [#2857](https://github.com/microsoft/qdk/pull/2857)
- Change logo to mobius strip by @billti in [#2860](https://github.com/microsoft/qdk/pull/2860)
- Move theme logic by @billti in [#2861](https://github.com/microsoft/qdk/pull/2861)
- Add sims and widgets by @billti in [#2863](https://github.com/microsoft/qdk/pull/2863)

**Full Changelog**: <https://github.com/microsoft/qdk/compare/v1.23.0...v1.25.1>

## v1.23.0

Below are some of the highlights for the 1.23 release of the QDK.

### Full Qiskit 2 support

The `qdk` python package has been updated to support Qiskit 2 circuit submission to the Azure Quantum service. This is done via the `AzureQuantumProvider` class to get a backend object that can run both Qiskit v1 and v2 circuits. This allows for a simpler submission of Qiskit circuits to Azure as compared to the older approach that required manual QIR compilation before submission. The resulting job objects also handle parsing of the Qiskit output format. The pattern will look similar to:

```python
provider = AzureQuantumProvider(workspace)
backend = provider.get_backend(target_name)
job = backend.run(circuit, shots, job_name)
counts = job.result().get_counts(circuit)
```

See [the updated Qiskit submission sample notebook](https://github.com/microsoft/qdk/blob/main/samples/python_interop/submit_qiskit_circuit_to_azure.ipynb) for the new supported method of Azure submission with Qiskit 2.

To make sure you get the updated `qdk` package with this support, please use the command `pip install "qdk[azure,qiskit]" --upgrade`

### Interactive Circuit Diagrams with Source Code Navigation

Circuit diagrams now display clickable source code locations for gates and qubits in VS Code. Click on any operation box to jump directly to where it was called in your Q# or QASM code, or on a qubit label to jump to its declaration site. In Python Jupyter notebooks, source locations can be enabled via `qsharp.circuit(source_locations=True)` to display hover text with code locations.

![20251208-2316-58 9845681](https://github.com/user-attachments/assets/bd4dc646-4416-4928-90a5-28a1b54da3e9)

### Program output in VS Code Terminal

When running a Q# program in VS Code, the output is now displayed in the Terminal instead of the Debug Console, which is more consistent with other VS Code experiences. (When debugging, the output will still be displayed in the Debug Console.)

### Fix display of job results listing

Previously, the job results listing in the VS Code "Quantum Workspaces" explorer view was not displaying correctly if the workspace contained a large number of jobs. This has now been fixed.

### Minimum Python version is 3.10

The minimum Python version for the QDK packages has been updated to 3.10, as Python 3.9 is now end of life and no longer receiving updates.

### Architecture specific macOS packages

With this release we have switched from publishing one Universal wheel for macOS, to shipping two architecture specific wheels (`x86_64` and `arm64`). This should have no visible impact (other than smaller package sizes), but let us know if you encounter any issues.

**Full Changelog**: https://github.com/microsoft/qdk/compare/v1.22.0...v1.23.0

## v1.22.0

Below are some of the highlights for the 1.22 release of the QDK.

### Python `qdk` package is out of preview

With this release, the `qdk` package on PyPI is now considered stable and out of preview, and is the recommended way to install the QDK for Python users. The package includes a number of 'extras' to add optional functionality, such as Jupyter Notebook support, Azure Quantum integration, and Qiskit interop. For example, to install the QDK with Qiskit, Jupyter and Azure Quantum support:

    pip install "qdk[qiskit,jupyter,azure]"

As a shortcut to install all optional functionality, you can also do:

    pip install "qdk[all]"

See <https://pypi.org/project/qdk/> for more details.

### Qiskit 2 support

With this release, the QDK supports both Qiskit 1.x and 2.x releases for converting a Qiskit circuit into QIR and submitting as a job to the Azure Quantum service.

> Note that this **does not** yet support using Azure Quantum `Backends` directly from Qiskit 2.x; that functionality is planned for a future release of the [azure-quantum](https://pypi.org/project/azure-quantum) Python package.

For an example of submitting a Qiskit circuit by first converting to QIR, see the first sample notebook in the next section.

### Sample notebooks for submitting Qiskit, Cirq, and PennyLane programs to Azure Quantum

We have added sample Jupyter Notebooks demonstrating how to submit quantum programs written in Qiskit, Cirq, and PennyLane to the Azure Quantum service. These samples use the `qdk` Python package to convert the circuits into QIR format, and then submit them as jobs to Azure Quantum.

- [Submit Qiskit Circuit to Azure](https://github.com/microsoft/qdk/blob/main/samples/python_interop/submit_qiskit_circuit_to_azure.ipynb)
- [Circ submission to Azure](https://github.com/microsoft/qdk/blob/main/samples/python_interop/cirq_submission_to_azure.ipynb)
- [PennyLane submission to Azure](https://github.com/microsoft/qdk/blob/main/samples/python_interop/pennylane_submission_to_azure.ipynb)

### Spec compliant QIR code generation

In this release we have updated the QIR code generation to be compliant with the [QIR specification](https://github.com/qir-alliance/qir-spec/tree/main/specification). This has been tested with the quantum targets available on Azure Quantum, and you should see no difference in behavior when submitting jobs. However if you are using the generated QIR in other toolchain, you may be impacted. See the PR at [#2590](https://github.com/microsoft/qdk/pull/2590) for details.

### Code action to create parameterless wrappers

A new Code Action has been added to wrap an existing operation in a new operation that takes no parameters. The new operation can be edited to prepare the parameters before calling the existing operation. This allows for easy circuit generation, execution, debugging, etc. via the CodeLens actions on the new operation, as well as quickly turning the wrapper into a unit test.

![wrapper](https://github.com/user-attachments/assets/c35bc7e5-bea3-4a9a-bcf1-9e2e0bd8cdd7)

### Azure Quantum job cancellation

Jobs submitted to the Azure Quantum service that have not yet completed can now be cancelled directly from the VS Code "Quantum Workspaces" explorer view. As shown below, when a job is in the `Waiting` or `Running` state, a "Cancel Azure Quantum Job" icon is available to the right of the job name. Clicking this icon will prompt for confirmation, and then submit a cancellation request to Azure Quantum.

<img width="575" alt="cancel job" src="https://github.com/user-attachments/assets/9baca94b-38fc-4bd6-b312-1ba6117335ba" />

## Other notable changes

- Emit spec compliant QIR by @swernli in [#2590](https://github.com/microsoft/qdk/pull/2590)
- Improved adjoint Select implementation by @DmitryVasilevsky in [#2729](https://github.com/microsoft/qdk/pull/2729)
- Code Action for Parameterless Wrappers by @ScottCarda-MS in [#2731](https://github.com/microsoft/qdk/pull/2731)
- Housekeeping: Tidy up spelling by @ConradJohnston in [#2734](https://github.com/microsoft/qdk/pull/2734)
- Fix a bug in trivial 1-to-1 distillation unit by @msoeken in [#2736](https://github.com/microsoft/qdk/pull/2736)
- Enable implementation of `prune_error_budget` in custom estimation API by @msoeken in [#2737](https://github.com/microsoft/qdk/pull/2737)
- Better `compile` error when missing call to `init` by @swernli in [#2735](https://github.com/microsoft/qdk/pull/2735)
- Sample Notebook for Submitting Qiskit to Azure Quantum using `qdk` python by @ScottCarda-MS in [#2739](https://github.com/microsoft/qdk/pull/2739)
- Replace Quantinuum H1 with H2 in samples by @swernli in [#2747](https://github.com/microsoft/qdk/pull/2747)
- Fix Webview and Circuit Editor Left Padding by @ScottCarda-MS in [#2748](https://github.com/microsoft/qdk/pull/2748)
- Array error messages for comma issues by @joesho112358 in [#2744](https://github.com/microsoft/qdk/pull/2744)
- Fix OpenQASM `cu` target by @swernli in [#2752](https://github.com/microsoft/qdk/pull/2752)
- Remove `dump_circuit` from top-level `qdk` python module by @ScottCarda-MS in [#2753](https://github.com/microsoft/qdk/pull/2753)
- Cirq Sample Notebook for Azure Submission by @ScottCarda-MS in [#2751](https://github.com/microsoft/qdk/pull/2751)
- Removed References to the QDK Package being "preview" by @ScottCarda-MS in [#2756](https://github.com/microsoft/qdk/pull/2756)
- Circuit diagram snapshot tests (includes Node.js upgrade) by @minestarks in [#2743](https://github.com/microsoft/qdk/pull/2743)
- Add lint warning for ambiguous if-statement followed by unary operator by @swernli in [#2759](https://github.com/microsoft/qdk/pull/2759)
- Automatic estimation of overhead in memory/compute architecture by @msoeken in [#2760](https://github.com/microsoft/qdk/pull/2760)
- Enable Qiskit 2.0 support by @idavis in [#2754](https://github.com/microsoft/qdk/pull/2754)
- Job cancallation by @billti in [#2763](https://github.com/microsoft/qdk/pull/2763)
- PennyLane Sample Notebook for Azure Submission by @ScottCarda-MS in [#2758](https://github.com/microsoft/qdk/pull/2758)
- Unit test for over-large address in Select/Unselect by @DmitryVasilevsky in [#2765](https://github.com/microsoft/qdk/pull/2765)

## New Contributors

- @ConradJohnston made their first contribution in https://github.com/microsoft/qdk/pull/2734
- @joesho112358 made their first contribution in https://github.com/microsoft/qdk/pull/2744

**Full Changelog**: https://github.com/microsoft/qdk/compare/v1.21.0...v1.22.0

## v1.21.0

Below are some of the highlights for the 1.21 release of the QDK.

### QDK Python package

With this release we are also publishing a `qdk` package to PyPI (see <https://pypi.org/project/qdk/>). This is still in the 'preview' stage as we lock down the API, but the goal is that going forward the QDK will be installed in Python via `pip install qdk`, with any optional extras needed (e.g. `pip install "qdk[jupyter,azure,qiskit]"` to add the Jupyter Notebooks, Azure Quantum, and Qiskit integration). Once installed, import from the necessary submodules (e.g. `from qdk.openqasm import compile`)

Please give it a try and open an issue if you have any feedback.

### Complex literals

The Q\# language added support for complex literals. For example,

```qsharp
function GetComplex() : Complex {
    3. + 4.i
}
```

Additionally, Complex values can now be used in arithmetic expressions directly:

```qsharp
let x = 2.0 + 3.0i;
let y = x + (4.0 - 5.0i);
```

## Other notable changes

- Update to latest simulator, new benchmark by @swernli in https://github.com/microsoft/qdk/pull/2690
- Updated wording in 'complex numbers' kata by @DmitryVasilevsky in https://github.com/microsoft/qdk/pull/2694
- Fix decomposition for controlled Rxx/Ryy by @swernli in https://github.com/microsoft/qdk/pull/2699
- Fix panic in RCA when using tuple variables as arguments to a lambda by @swernli in https://github.com/microsoft/qdk/pull/2701
- Support Complex literals, arithmetic operations by @swernli in https://github.com/microsoft/qdk/pull/2709
- Fix panic when interpreter has unbound names in Adaptive/Base by @swernli in https://github.com/microsoft/qdk/pull/2691
- [OpenQASM]: Properly detect zero step in const ranges by @orpuente-MS in https://github.com/microsoft/qdk/pull/2715
- Short-circuiting expressions produce divergent types that propagate too far by @swernli in https://github.com/microsoft/qdk/pull/2700
- Initial QDK Python Package by @ScottCarda-MS in https://github.com/microsoft/qdk/pull/2707
- Extract logical resource counts from a Q# program by @msoeken in https://github.com/microsoft/qdk/pull/2717
- Fix panic in loop unification pass for short-circuiting expressions by @swernli in https://github.com/microsoft/qdk/pull/2723
- Support partial evaluation of `IndexRange` calls by @swernli in https://github.com/microsoft/qdk/pull/2727

**Full Changelog**: <https://github.com/microsoft/qdk/compare/v1.20.0...v1.21.0>

## v1.20.0

Below are some of the highlights for the 1.20 release of the QDK.

### QIR target profile selection redesign

In previous releases, the target QIR profile setting for code generation in VS Code was a global setting, and if switching between projects with different target profiles the user would need to remember to change the editor setting each time. This was cumbersome and a common source of confusion.

With this release, the target profile can be set per project. If working on a multi-file project with a `qsharp.json` manifest file, the target profile can be specified in the manifest file via the `"targetProfile"` property.

If working in a standalone Q# or OpenQASM file, the target profile can be specified via the `@EntryPoint` attribute in Q# files, or the `qdk.qir.profile` pragma in OpenQASM files. For example, to target a Q# file for `base profile` code generation:

```qsharp
@EntryPoint(Base)
operation Main() : Result[] {
    // ...
}
```

If submitting a job to the Azure Quantum service, upon submission the target profile will default to the capabilities of the target hardware if not otherwise specified.

See the [QDK Profile Selection](https://github.com/microsoft/qsharp/wiki/QDK-Profile-Selection) wiki page for more details and examples.

### OpenQASM improvements

- Arrays and complex numbers can now be passed as input and output.
- Qubit aliases and array concatenation are now supported.
- In VS Code, OpenQASM files now support:
  - Rename symbol (F2) for user-defined identifiers, gates, functions, etc; built-ins are not renameable.
  - Go to Definition (F12) and Find All References (Shift+F12).
- The GitHub Copilot tools for the QDK now support OpenQASM (.qasm) files as well as Q#. You can simulate your program, generate a circuit diagram and generate resource estimates for Q# and OpenQASM programs right from the chat panel.

### Python interop improvements

In addition to primitive types, arrays, and tuples, users can now pass [Q# structs](https://github.com/microsoft/qsharp/wiki/Q%23-Structs). For example, the following shows passing a python object to a Q# operation that takes struct:

<img width="899" src="https://github.com/user-attachments/assets/b711a19e-3814-44bc-9df7-cefca2830609" />

Complex numbers are also supported, allowing the passing of Python complex literals and variables directly to Q# callables, e.g.

```python
import qsharp

qsharp.eval("""
    import Std.Math.Complex;

    function SwapComponents(c: Complex) : Complex {
        new Complex { Real = c.Imag, Imag = c.Real }
    }
    """)

from qsharp.code import SwapComponents
assert SwapComponents(2 + 3j) == 3 + 2j
```

For more details on Python and Q# interop see our [wiki page](https://github.com/microsoft/qsharp/wiki/Invoking-Q%23-callables-from-Python).

### Richer Copilot help for Q# APIs

In this release, we added a new Copilot tool that can access the documentation generated by all the APIs available in the current project (included the standard library and referenced libraries). This lets Copilot see up-to-date information on the Q# libraries available and how to use them, improving Copilot's working knowledge of Q#. From generated Q# snippets to answering questions about available APIs, Copilot can use this to provide more accurate and up-to-date information.

<img width="723" src="https://github.com/user-attachments/assets/005cf3f5-7364-4ef4-ac00-b558d2d953c8" />

### Language service improvements

Numerous improvements to the language service have been made for correctness and completeness, especially around import and export declarations. The language service now also provides better diagnostics for QIR generation errors. Please log issues if you encounter any problems!

## Other notable changes

- Profile Selection Redesign by [@ScottCarda-MS](https://github.com/ScottCarda-MS) in [#2636](https://github.com/microsoft/qsharp/pull/2636)
- Import and export resolution improvements by [@minestarks](https://github.com/minestarks) in [#2638](https://github.com/microsoft/qsharp/pull/2638)
- Fix parsing of OPENQASM version statement by [@orpuente-MS](https://github.com/orpuente-MS) in [#2650](https://github.com/microsoft/qsharp/pull/2650)
- Fix completions for import and exports by [@minestarks](https://github.com/minestarks) in [#2640](https://github.com/microsoft/qsharp/pull/2640)
- Python - Q# UDT interop by [@orpuente-MS](https://github.com/orpuente-MS) in [#2635](https://github.com/microsoft/qsharp/pull/2635)
- Fix off-by-one error in stack traces by making line and column numbers 1-based for user display by [@Copilot](https://github.com/Copilot) in [#2628](https://github.com/microsoft/qsharp/pull/2628)
- Allow recursive calls to operations that return `Unit` by [@swernli](https://github.com/swernli) in [#2654](https://github.com/microsoft/qsharp/pull/2654)
- Fix panic when running .qsc circuit file by [@orpuente-MS](https://github.com/orpuente-MS) in [#2666](https://github.com/microsoft/qsharp/pull/2666)
- OpenQASM language service: add rename/definition/references, semantic passes, and VS Code wiring by [@idavis](https://github.com/idavis) in [#2656](https://github.com/microsoft/qsharp/pull/2656)
- Add support for qubit alias decls by [@idavis](https://github.com/idavis) in [#2665](https://github.com/microsoft/qsharp/pull/2665)
- Remove Azure Quantum Credits deprecation message from VS Code extension by [@Copilot](https://github.com/Copilot) in [#2668](https://github.com/microsoft/qsharp/pull/2668)
- Support numpy arrays in the Python interop layer by [@orpuente-MS](https://github.com/orpuente-MS) in [#2671](https://github.com/microsoft/qsharp/pull/2671)
- Definition, References, Hover, Rename for import/export decls by [@minestarks](https://github.com/minestarks) in [#2641](https://github.com/microsoft/qsharp/pull/2641)
- Nicer error messages for QIR generation by [@minestarks](https://github.com/minestarks) in [#2664](https://github.com/microsoft/qsharp/pull/2664)
- Improve interface and output for Submit Job Copilot tool by [@minestarks](https://github.com/minestarks) in [#2673](https://github.com/microsoft/qsharp/pull/2673)
- Lower duration and stretch by [@idavis](https://github.com/idavis) in [#2611](https://github.com/microsoft/qsharp/pull/2611)
- OpenQASM support for Copilot tools by [@minestarks](https://github.com/minestarks) in [#2675](https://github.com/microsoft/qsharp/pull/2675)
- Add support for array concatenation in OpenQASM by [@orpuente-MS](https://github.com/orpuente-MS) in [#2676](https://github.com/microsoft/qsharp/pull/2676)
- Copilot Reads Summaries from DocGen Tool by [@ScottCarda-MS](https://github.com/ScottCarda-MS) in [#2672](https://github.com/microsoft/qsharp/pull/2672)
- OpenQASM input and output interop by [@idavis](https://github.com/idavis) in [#2678](https://github.com/microsoft/qsharp/pull/2678)
- Better symbol resolution for OpenQASM LS support by [@idavis](https://github.com/idavis) in [#2679](https://github.com/microsoft/qsharp/pull/2679)

**Full Changelog**: [v1.19.0...v1.20.0](https://github.com/microsoft/qsharp/compare/v1.19.0...v1.20.0)

## v1.19.0

Below are some of the highlights for the 1.19 release of the QDK.

### Simulating qubit loss

Simulation in the QDK can now model qubit loss, which can occur with some probability on some modalities.

For simulations run directly in VS Code, such as using the 'Histogram' CodeLens, this can be controlled via a VS Code setting. The screenshot below shows setting qubit loss to 0.5% and running a Bell pair simulation. For convenience, the VS Code setting is easily accessible from a link on the histogram window (shown in a red circle below).

<img width="1000" alt="image" src="https://github.com/user-attachments/assets/298250b8-bdda-4529-aa40-804b787153b0" />

The qubit loss probability can also be specified if running a simulation via the Python API.

```python
result = qsharp.run("BellPair()", 100, qubit_loss=0.5)
display(qsharp_widgets.Histogram(result))
```

There is also a new Q# API for detecting a loss result:

```qsharp
operation CheckForLoss() : Unit {
    use q = Qubit();
    H(q);
    let res = MResetZ(q);
    if IsLossResult(res) {
        // Handle qubit loss here
    } else {
        // Handle Zero or One result
    }
}
```

You can find more details in the sample Jupyter Notebook at <https://github.com/microsoft/qsharp/blob/main/samples/notebooks/noise.ipynb>.

### Debugger improvements

When debugging, previously if you navigated up the call stack using the area circled below, the `Locals` view would not change context to reflect the state of the variables in the selected stack frame. This has now been implemented.

<img width="1000" alt="image" src="https://github.com/user-attachments/assets/971ef5f7-d4f3-49dd-b002-923a63fca65b" />

Call stacks reported when a runtime error occurs now also show the source location for each frame in the call stack.

### OpenQASM improvements

We have continued to improve support for OpenQASM. For example, you can now use `readonly` arrays as arguments to subroutines and the builtin `sizeof` function, which allows you to query the size of arrays.

```qasm
def static_array_example(readonly array[int, 3, 4] a) {
    // The returned value for static arrays is const.
    const uint dim_1 = sizeof(a, 0);
    const uint dim_2 = sizeof(a, 1);
}

def dyn_array_example(readonly array[int, #dim = 2] a) {
    // The 2nd argument is inferred to be 0 if missing.
    uint dim_1 = sizeof(a);
    uint dim_2 = sizeof(a, 1);
}
```

This release also adds many other built-in functions, as well as pragmas to specify the semantics and code generation for `box` statements.

For more examples of the OpenQASM support see the samples at <https://github.com/microsoft/qsharp/tree/main/samples/OpenQASM> or the Jupyter Notebook at <https://github.com/microsoft/qsharp/blob/main/samples/notebooks/openqasm.ipynb>.

### Test improvements

A challenge when writing tests for code intended to run on hardware was that the test code would also be restricted to what could run on hardware. For example, if the target profile is set to `base` then mid-circuit measurements and result comparisons are not possible, which limits the validation a test can do. Trying to verify a measurement result in a test would previously result in errors such as `using a bool value that depends on a measurement result is not supported by the configured target profile`.

In this release we have relaxed the checks performed on code marked with the `@Test` attribute, so such code is valid regardless of the target hardware profile:

<img width="977" alt="image" src="https://github.com/user-attachments/assets/dd81c8e4-e957-4e99-9e0e-1ec6f10b5e73" />

### Azure Quantum job reporting

When submitting jobs to Azure using the VS Code "Quantum Workspaces" explorer view, previously jobs would use the v1 reporting format, which does not include details for each shot's results. The default format for job submission in this release is now v2, which includes the results of each shot.

We also added an additional icon beside successfully completed jobs so the results may be shown as a histogram or as the raw text. The below screenshot shows fetching both formats from a completed job.

<img width="1000" alt="image" src="https://github.com/user-attachments/assets/c19bf68e-401c-40b9-bd50-d765217d2323" />

### Other notable changes

- Show local variables of selected frame when debugging. by [@orpuente-MS](https://github.com/orpuente-MS) in [#2572](https://github.com/microsoft/qsharp/pull/2572)
- When an error occurs show line/col info for each frame in the stack by [@orpuente-MS](https://github.com/orpuente-MS) in [#2573](https://github.com/microsoft/qsharp/pull/2573)
- Upgrade rust edition to 2024 by [@orpuente-MS](https://github.com/orpuente-MS) in [#2577](https://github.com/microsoft/qsharp/pull/2577)
- Update to mimalloc v2.2.4 by [@idavis](https://github.com/idavis) in [#2579](https://github.com/microsoft/qsharp/pull/2579)
- Support for qubit loss by [@swernli](https://github.com/swernli) in [#2567](https://github.com/microsoft/qsharp/pull/2567)
- Allow unrestricted capabilities in `@Test` callables by [@swernli](https://github.com/swernli) in [#2584](https://github.com/microsoft/qsharp/pull/2584)
- Upgrade the rust version to 1.88 by [@orpuente-MS](https://github.com/orpuente-MS) in [#2583](https://github.com/microsoft/qsharp/pull/2583)
- Add sizeof bultin to qasm by [@orpuente-MS](https://github.com/orpuente-MS) in [#2586](https://github.com/microsoft/qsharp/pull/2586)
- Adding box pragma support to QASM compiler by [@idavis](https://github.com/idavis) in [#2571](https://github.com/microsoft/qsharp/pull/2571)
- Making MapPauliAxis public with updates to functionality and comments by [@DmitryVasilevsky](https://github.com/DmitryVasilevsky) in [#2585](https://github.com/microsoft/qsharp/pull/2585)
- Improve runtime error debugging by [@swernli](https://github.com/swernli) in [#2592](https://github.com/microsoft/qsharp/pull/2592)
- Show downloaded results as histograms by [@billti](https://github.com/billti) in [#2595](https://github.com/microsoft/qsharp/pull/2595)
- Changelog View Added by [@ScottCarda-MS](https://github.com/ScottCarda-MS) in [#2576](https://github.com/microsoft/qsharp/pull/2576)
- Switch the default reporting format to v2 by [@billti](https://github.com/billti) in [#2605](https://github.com/microsoft/qsharp/pull/2605)
- Allow indexing into array references in OpenQASM by [@orpuente-MS](https://github.com/orpuente-MS) in [#2616](https://github.com/microsoft/qsharp/pull/2616)
- Fix source offset when printing call stack by [@orpuente-MS](https://github.com/orpuente-MS) in [#2629](https://github.com/microsoft/qsharp/pull/2629)
- Angle from floats handle rounding when operating on values less than epsilon by [@idavis](https://github.com/idavis) in [#2630](https://github.com/microsoft/qsharp/pull/2630)

**Full Changelog**: [v1.18.0...v1.19.0](https://github.com/microsoft/qsharp/compare/v1.18.0...v1.19.0)

## v1.18.0

### What's Changed

- Adding support for QASM 2.0 in the OpenQASM compiler by [@idavis](https://github.com/idavis) in [#2527](https://github.com/microsoft/qsharp/pull/2527)
- Circuit Editor Run Button by [@ScottCarda-MS](https://github.com/ScottCarda-MS) in [#2517](https://github.com/microsoft/qsharp/pull/2517)
- Added ApplyQPE and ApplyOperationPowerCA to Canon namespace by [@DmitryVasilevsky](https://github.com/DmitryVasilevsky) in [#2473](https://github.com/microsoft/qsharp/pull/2473)
- Fix bug in `Controlled SX` with empty controls by [@swernli](https://github.com/swernli) in [#2507](https://github.com/microsoft/qsharp/pull/2507)
- Support Running Projects from Circuit Files by [@ScottCarda-MS](https://github.com/ScottCarda-MS) in [#2455](https://github.com/microsoft/qsharp/pull/2455)
- Quantum Phase estimation sample via ApplyQPE by [@DmitryVasilevsky](https://github.com/DmitryVasilevsky) in [#2506](https://github.com/microsoft/qsharp/pull/2506)
- Don't show code lenses for code with compilation errors by [@copilot-swe-agent](https://github.com/copilot-swe-agent) in [#2511](https://github.com/microsoft/qsharp/pull/2511)
- Fix language service to use Unrestricted target profile as default for notebooks by [@copilot-swe-agent](https://github.com/copilot-swe-agent) in [#2528](https://github.com/microsoft/qsharp/pull/2528)
- Generic resource estimation using Python models by [@msoeken](https://github.com/msoeken) in [#2555](https://github.com/microsoft/qsharp/pull/2555)

**Full Changelog**: [v1.17.0...v1.18.0](https://github.com/microsoft/qsharp/compare/v1.17.0...v1.18.0)

## v1.17.0

### OpenQASM support

We've added extensive support for the [OpenQASM](https://openqasm.com/) language. This provides editor support (syntax highlighting, intellisense, semantic errors), simulation, integration with Q#, and QIR code generation, amongst other features.

![image](https://github.com/user-attachments/assets/d6d78f6e-9dd1-4724-882b-a889d4ace4c8)

See the wiki page at <https://github.com/microsoft/qsharp/wiki/OpenQASM> for more details.

### Copilot improvements

We've improved the GitHub Copilot integration with this release. See the details at <https://github.com/microsoft/qsharp/wiki/Make-the-most-of-the-QDK-and-VS-Code-agent-mode>

### Circuit editor improvements

We have further improved the ability to edit circuit diagrams. See the detail at <https://github.com/microsoft/qsharp/wiki/Circuit-Editor>

### Other notable changes

- Support intrinsic `SX` gate by [@swernli](https://github.com/swernli) in [#2338](https://github.com/microsoft/qsharp/pull/2338)
- Improved Drag and Drop by [@ScottCarda-MS](https://github.com/ScottCarda-MS) in [#2351](https://github.com/microsoft/qsharp/pull/2351)
- Support return values from custom intrinsics by [@swernli](https://github.com/swernli) in [#2350](https://github.com/microsoft/qsharp/pull/2350)
- Added tuple unpacking samples by [@DmitryVasilevsky](https://github.com/DmitryVasilevsky) in [#2381](https://github.com/microsoft/qsharp/pull/2381)
- Add/Remove Qubit Lines through Drag-and-Drop by [@ScottCarda-MS](https://github.com/ScottCarda-MS) in [#2372](https://github.com/microsoft/qsharp/pull/2372)
- Fix bug with Circuit CSS not being applied to notebooks by [@ScottCarda-MS](https://github.com/ScottCarda-MS) in [#2395](https://github.com/microsoft/qsharp/pull/2395)
- Copilot tools for run, estimate, circuit by [@minestarks](https://github.com/minestarks) in [#2380](https://github.com/microsoft/qsharp/pull/2380)
- Break on `fail` during debugging by [@swernli](https://github.com/swernli) in [#2400](https://github.com/microsoft/qsharp/pull/2400)
- Add explicit cast support by [@orpuente-MS](https://github.com/orpuente-MS) in [#2377](https://github.com/microsoft/qsharp/pull/2377)
- Restore fancy error reporting in Python by [@swernli](https://github.com/swernli) in [#2410](https://github.com/microsoft/qsharp/pull/2410)
- OpenQASM Grover's algorithm sample by [@DmitryVasilevsky](https://github.com/DmitryVasilevsky) in [#2398](https://github.com/microsoft/qsharp/pull/2398)
- OpenQASM Bernstein-Vazirani sample by [@DmitryVasilevsky](https://github.com/DmitryVasilevsky) in [#2403](https://github.com/microsoft/qsharp/pull/2403)
- Added OpenQASM samples as templates in VSCode by [@DmitryVasilevsky](https://github.com/DmitryVasilevsky) in [#2416](https://github.com/microsoft/qsharp/pull/2416)
- Support Array Update Syntax by [@ScottCarda-MS](https://github.com/ScottCarda-MS) in [#2414](https://github.com/microsoft/qsharp/pull/2414)
- Needless operation lint should ignore lambdas by [@swernli](https://github.com/swernli) in [#2406](https://github.com/microsoft/qsharp/pull/2406)
- Added OpenQASM Ising sample by [@DmitryVasilevsky](https://github.com/DmitryVasilevsky) in [#2435](https://github.com/microsoft/qsharp/pull/2435)
- Adding copilot instructions by [@idavis](https://github.com/idavis) in [#2436](https://github.com/microsoft/qsharp/pull/2436)
- Check that non-void functions always return by [@orpuente-MS](https://github.com/orpuente-MS) in [#2434](https://github.com/microsoft/qsharp/pull/2434)
- Added OpenQASM simple teleportation sample by [@DmitryVasilevsky](https://github.com/DmitryVasilevsky) in [#2441](https://github.com/microsoft/qsharp/pull/2441)
- Add sample Python integration and resource estimation notebooks for OpenQASM by [@idavis](https://github.com/idavis) in [#2437](https://github.com/microsoft/qsharp/pull/2437)
- Fix panic due to missing `Unit` value from assignment by [@swernli](https://github.com/swernli) in [#2452](https://github.com/microsoft/qsharp/pull/2452)
- Added OpenQASM samples into the VSCode Playground by [@DmitryVasilevsky](https://github.com/DmitryVasilevsky) in [#2458](https://github.com/microsoft/qsharp/pull/2458)

**Full Changelog**: [v1.16.0...v1.17.0](https://github.com/microsoft/qsharp/compare/v1.16.0...v1.17.0)

## v1.16.0

### Copilot integration

With VS Code Copilot integration you can now use Copilot to to assist with many tasks such as writing code, generating tests, connecting to an Azure Quantum workspace, submit jobs to run on hardware, and more!

<img width="547" alt="image" src="https://github.com/user-attachments/assets/f417ef8f-be4c-4ae5-9c0e-c0c18b3e7021" />

See the wiki page at <https://github.com/microsoft/qsharp/wiki/Make-the-most-of-the-QDK-and-VS-Code-agent-mode> for more info, as well as tips and best practices.

### Circuit Editor

You can now add .qsc files to your project which provide a drag-and-drop circuit editor user interface to create quantum operations, which can then be called from your Q# code.

<img width="1133" alt="image" src="https://github.com/user-attachments/assets/d4e492ab-8232-4392-908d-f0a6f9b8d45b" />

See the wiki page at <https://github.com/microsoft/qsharp/wiki/Circuit-Editor> for more details.

### Other notable changes

- Fix Test Explorer issues by [@billti](https://github.com/billti) in [#2291](https://github.com/microsoft/qsharp/pull/2291)
- Circuit Editor by [@ScottCarda-MS](https://github.com/ScottCarda-MS) in [#2238](https://github.com/microsoft/qsharp/pull/2238)
- Add lint groups to Q# by [@orpuente-MS](https://github.com/orpuente-MS) in [#2103](https://github.com/microsoft/qsharp/pull/2103)
- Added RoundHalfAwayFromZero to standard library by [@DmitryVasilevsky](https://github.com/DmitryVasilevsky) in [#2321](https://github.com/microsoft/qsharp/pull/2321)
- Added BigIntAsInt to Std.Convert by [@DmitryVasilevsky](https://github.com/DmitryVasilevsky) in [#2325](https://github.com/microsoft/qsharp/pull/2325)
- Added ApplyOperationPowerA to Std.Canon by [@DmitryVasilevsky](https://github.com/DmitryVasilevsky) in [#2324](https://github.com/microsoft/qsharp/pull/2324)
- Add Python evaluation API by [@idavis](https://github.com/idavis) in [#2345](https://github.com/microsoft/qsharp/pull/2345)
- Add "Update Copilot instructions" command by [@minestarks](https://github.com/minestarks) in [#2343](https://github.com/microsoft/qsharp/pull/2343)
- Add Ising model samples by [@DmitryVasilevsky](https://github.com/DmitryVasilevsky) in [#2342](https://github.com/microsoft/qsharp/pull/2342)
- Add GitHub Copilot tools for Azure Quantum by [@minestarks](https://github.com/minestarks) in [#2349](https://github.com/microsoft/qsharp/pull/2349)

**Full Changelog**: [v1.15.0...v1.16.0](https://github.com/microsoft/qsharp/compare/v1.15.0...v1.16.0)

## v1.15.0

### New `QuantumArithmetic` library

This release is the first to add the `QuantumArithmetic` library by [@fedimser](https://github.com/fedimser) to the list of suggested libraries! Check out more about the library at <https://github.com/fedimser/quant-arith-re>.

### Measurement and qubit reuse decompositions handled in QIR generation

This change addresses a long-standing point of confusion regarding how programs compiled for QIR Base profile are displayed in places like the circuit visualizer. By delaying application of decompositions for deferred measurement and avoidance of qubit reuse to the QIR generation step, the stdlib implementation of measurement no longer needs to have a different implementation for Base profile vs other profiles. This should make the displayed circuits match the written code more often. See #2230 for more details.

### Other notable changes

- Refactoring of chemistry library by [@DmitryVasilevsky](https://github.com/DmitryVasilevsky) in [#2208](https://github.com/microsoft/qsharp/pull/2208)
- Distance coefficient power parameter in QEC scheme by [@msoeken](https://github.com/msoeken) in [#2212](https://github.com/microsoft/qsharp/pull/2212)
- Fixed coefficients in qubit kata explanation. by [@DmitryVasilevsky](https://github.com/DmitryVasilevsky) in [#2225](https://github.com/microsoft/qsharp/pull/2225)
- Fix name resolution from a project's Main.qs by [@swernli](https://github.com/swernli) in [#2217](https://github.com/microsoft/qsharp/pull/2217)
- Enums used with Qiskit can now be deep copied by [@idavis](https://github.com/idavis) in [#2224](https://github.com/microsoft/qsharp/pull/2224)
- Change default font to system-ui by [@billti](https://github.com/billti) in [#2234](https://github.com/microsoft/qsharp/pull/2234)
- Removed usage of deprecated set keyword from the samples by [@filipw](https://github.com/filipw) in [#2233](https://github.com/microsoft/qsharp/pull/2233)
- Update @vscode/extension-telemetry to 0.9.8 by [@minestarks](https://github.com/minestarks) in [#2235](https://github.com/microsoft/qsharp/pull/2235)
- Require ctrl key to zoom histogram by [@billti](https://github.com/billti) in [#2249](https://github.com/microsoft/qsharp/pull/2249)
- Use fresh env for `qsharp.run` with Python interop functions wrapping Q# operations by [@swernli](https://github.com/swernli) in [#2255](https://github.com/microsoft/qsharp/pull/2255)
- Rework of simple samples by [@DmitryVasilevsky](https://github.com/DmitryVasilevsky) in [#2240](https://github.com/microsoft/qsharp/pull/2240)

**Full Changelog**: [v1.14.0...v1.15.0](https://github.com/microsoft/qsharp/compare/v1.14.0...v1.15.0)

## v1.14.0

### Notable Changes

- fix `qsharp.init(project_root='.')` by [@minestarks](https://github.com/minestarks) in [#2147](https://github.com/microsoft/qsharp/pull/2147)
- `Relabel` in adaptive conditional block should be disallowed by [@swernli](https://github.com/swernli) in [#2155](https://github.com/microsoft/qsharp/pull/2155)
- add UDT to list of terms when processing reexport by [@sezna](https://github.com/sezna) in [#2154](https://github.com/microsoft/qsharp/pull/2154)
- Chemistry library, SPSA sample, and notebook by [@swernli](https://github.com/swernli) in [#2105](https://github.com/microsoft/qsharp/pull/2105)
- Update registry for chemistry by [@billti](https://github.com/billti) in [#2161](https://github.com/microsoft/qsharp/pull/2161)
- LS: Hide errors from github sources only when they're not associated with a real project by [@minestarks](https://github.com/minestarks) in [#2139](https://github.com/microsoft/qsharp/pull/2139)
- Update devcontainer to Ubuntu noble base image by [@swernli](https://github.com/swernli) in [#2159](https://github.com/microsoft/qsharp/pull/2159)
- Fixes possible infinite loop in RE by [@msoeken](https://github.com/msoeken) in [#2128](https://github.com/microsoft/qsharp/pull/2128)
- Annotate conditional compilation for fixed_point so it compiles in all profiles by [@sezna](https://github.com/sezna) in [#2156](https://github.com/microsoft/qsharp/pull/2156)
- Fix bug in Unselect operation when selecting a single bit string by [@msoeken](https://github.com/msoeken) in [#2181](https://github.com/microsoft/qsharp/pull/2181)
- Support code lenses on more callables by [@swernli](https://github.com/swernli) in [#2174](https://github.com/microsoft/qsharp/pull/2174)
- Fix Circuit codelens by [@swernli](https://github.com/swernli) in [#2192](https://github.com/microsoft/qsharp/pull/2192)
- Fix RCA panic on lambda with explicit return by [@swernli](https://github.com/swernli) in [#2194](https://github.com/microsoft/qsharp/pull/2194)
- Fix Run and Debug buttons by [@swernli](https://github.com/swernli) in [#2196](https://github.com/microsoft/qsharp/pull/2196)
- Uniform superposition preparation moved to std by [@DmitryVasilevsky](https://github.com/DmitryVasilevsky) in [#2195](https://github.com/microsoft/qsharp/pull/2195)
- Multi-target gate circuit art improvement by [@Morcifer](https://github.com/Morcifer) in [#2185](https://github.com/microsoft/qsharp/pull/2185)
- Fix typo in code action by [@cesarzc](https://github.com/cesarzc) in [#2197](https://github.com/microsoft/qsharp/pull/2197)
- Add Azure credits notification message. by [@swernli](https://github.com/swernli) in [#2201](https://github.com/microsoft/qsharp/pull/2201)
- Chemistry lib: readablility, lints, syntax, tests by [@DmitryVasilevsky](https://github.com/DmitryVasilevsky) in [#2202](https://github.com/microsoft/qsharp/pull/2202)
- Bump version for 1.14 by [@billti](https://github.com/billti) in [#2203](https://github.com/microsoft/qsharp/pull/2203)

**Full Changelog**: [v1.13...v1.14.0](https://github.com/microsoft/qsharp/compare/v1.13...v1.14.0)

## v1.13.0

We are excited to release v1.13 of the Azure Quantum Development Kit! Here are some highlights of features included in this month's release:

### `@Test` Attribute and VS Code Test Explorer Integration

[#2095](https://github.com/microsoft/qsharp/pull/2095) Introduced a new attribute, `@Test`, which identifies unit tests written in Q#. By integrating with the Text Explorer feature in VS Code, you can now explore, run, and review Q# unit test execution:

<img width="874" alt="image" src="https://github.com/user-attachments/assets/f9db628d-59b3-4f5a-8b52-8e466bd1b69c" />

See the wiki page on [Testing Q# Code in VS Code](https://github.com/microsoft/qsharp/wiki/Testing-Q%23-Code-in-VS-Code) for more information.

### "Q#: Add Project Reference" VS Code Command Enhancements

[#2079](https://github.com/microsoft/qsharp/pull/2079) enhanced the VS Code command for adding references to a Q# project, available when editing a `qsharp.json` file:

<img width="835" alt="image" src="https://github.com/user-attachments/assets/c2060070-9628-4723-8750-bb9b62442755" />

When invoking the command, you'll now see a choice to either import from GitHub or search the currently opened workspace for other Q# projects. When choosing GitHub, you'll get a suggestion of known libraries and their available versions to choose from, and the corresponding external project reference snippet will automatically be added to your current `qsharp.json`:

<img width="835" alt="image" src="https://github.com/user-attachments/assets/d09d750b-ed50-4a79-b0b6-e6971574b88d" />

<img width="835" alt="image" src="https://github.com/user-attachments/assets/026f1aba-a043-46e4-82d6-223248dd10a0" />

### More Python Interoperability for Callables

[#2091](https://github.com/microsoft/qsharp/pull/2091) added more support for using Python functions that wrap Q# callables across our Python package APIs. This makes it easier to pass Python arguments into Q# for features like resource estimation with `qsharp.estimate()`, running multiple shots with `qsharp.run()`, compiling to QIR with `qsharp.compile()`, or generating circuits with `qsharp.circuit()`:
![image](https://github.com/user-attachments/assets/cf3c4da1-ed2c-494d-8c04-d2db8a57fccd)

For more information on using Q# callables directly in Python, see the [Invoking Q# Callables from Python](https://github.com/microsoft/qsharp/wiki/Invoking-Q%23-callables-from-Python) wiki page.

### Adaptive Profile Floating-Point Computation Extension

[#2078](https://github.com/microsoft/qsharp/pull/2078) added support for an additional QIR Adaptive profile extension: floating-point computation. By choosing `QIR Adaptive RIF` as your compilation profile, you can enable **R**eset, **I**nteger computation, and **F**loating-point computation for code generation. This allows you to write programs where the values of variables with Q# type `Double` can be dyanmically calculated from measurement results at runtime, and the output QIR will include arithmetic and comparison instructions corresponding to your code, enabling even more adaptive algorithms.

<img width="1018" alt="image" src="https://github.com/user-attachments/assets/35f92103-d0f9-4737-9d79-7d3d4244af36" />

Note that this profile extension must be supported by the target backend or runtime environment for the resulting code to execute. See the QIR specification section on [Classical Computation extensions](https://github.com/qir-alliance/qir-spec/blob/main/specification/under_development/profiles/Adaptive_Profile.md#bullet-5-classical-computations) to the Adaptive profile for more details.

### Other notable changes

- Fix `Relabel` for odd size arrays by [@swernli](https://github.com/swernli) in [#2082](https://github.com/microsoft/qsharp/pull/2082)
- Syntax highlighting for functions, variables and numbers by [@Morcifer](https://github.com/Morcifer) in [#2088](https://github.com/microsoft/qsharp/pull/2088)
- Fix `Exp` on qubit arrays larger than 2 with single `PauliI` by [@swernli](https://github.com/swernli) in [#2086](https://github.com/microsoft/qsharp/pull/2086)
- Mutable variables in dynamic branches prevent full constant folding in partial evaluation by [@swernli](https://github.com/swernli) in [#2089](https://github.com/microsoft/qsharp/pull/2089)
- Add `TestMatrix` functionality to qtest by [@sezna](https://github.com/sezna) in [#2037](https://github.com/microsoft/qsharp/pull/2037)
- Added simple VQE sample by [@DmitryVasilevsky](https://github.com/DmitryVasilevsky) in [#2073](https://github.com/microsoft/qsharp/pull/2073)
- Fix global phase for controlled-T, R1 by [@swernli](https://github.com/swernli) in [#2112](https://github.com/microsoft/qsharp/pull/2112)
- Fix widgets sometimes rendering in light theme when VS Code is in a dark theme by [@billti](https://github.com/billti) in [#2120](https://github.com/microsoft/qsharp/pull/2120)
- LookAheadDKRSAddLE now accepts carry-in by [@DmitryVasilevsky](https://github.com/DmitryVasilevsky) in [#2119](https://github.com/microsoft/qsharp/pull/2119)
- Add lint for double (in)equality by [@orpuente-MS](https://github.com/orpuente-MS) in [#2104](https://github.com/microsoft/qsharp/pull/2104)
- Replaced custom ApplyAndAssuming0Target with AND from std by [@DmitryVasilevsky](https://github.com/DmitryVasilevsky) in [#2123](https://github.com/microsoft/qsharp/pull/2123)
- Fix language service panic when file isn't listed in the `files` field of `qsharp.json` by [@minestarks](https://github.com/minestarks) in [#2109](https://github.com/microsoft/qsharp/pull/2109)
- Long gate in ASCII art circuits - lengthen column width when necessary by [@Morcifer](https://github.com/Morcifer) in [#2126](https://github.com/microsoft/qsharp/pull/2126)
- Fix UDT re-exports by [@sezna](https://github.com/sezna) in [#2137](https://github.com/microsoft/qsharp/pull/2137)

**Full Changelog**: [v1.12...v1.13](https://github.com/microsoft/qsharp/compare/v1.12...v1.13)

## v1.12.0

We are excited to release v1.12 of the Azure Quantum Development Kit! Here are some highlights of features included in this month's release:

### Python interoperability improvements

You can now import and invoke your Q# callables for simulation directly from Python as functions. Your callables defined in `%%qsharp` magic cells, through calls to `qsharp.eval`, or loaded from projects in `qsharp.init` can now be imported from the `qsharp.code` module:

```python
import qsharp

qsharp.eval("""
    operation Superposition() : Result {
        use q = Qubit();
        H(q);
        Std.Diagnostics.DumpMachine();
        MResetZ(q)
    }
    """)

from qsharp.code import Superposition
result = Superposition()
```

For more details and current limitations, see [Invoking Q# callables from Python](https://github.com/microsoft/qsharp/wiki/Invoking-Q%23-callables-from-Python) in the wiki.

Syntax for capturing state dumps from `DumpMachine` or `DumpRegister` and operation matrices from `DumpOperation` calls in your Q# code has also been improved (see #2042)

### Deprecation of `set` keyword

The `set` keyword used for updating mutable values is now deprecated, so where you previously had to use `set x += 1` you can now just write `x += 1`. In addition, the compiler includes a new lint that defaults to "allow" that you can use to warn or error on usage of `set` in your code (see #2062).

### `ApplyUnitary` operation for simulation

When running against the simulator, your Q# code can call `ApplyUnitary` and pass a unitary matrix represented by a `Std.Math.Complex[][]` along with an array of qubit targets and have the simulator directly apply that unitary to the current sparse state vector.

### Increase minimum versions for Python and Ubuntu

Starting with v1.12, the minimum supported Python version for the qsharp package is Python 3.9. Along with this change, the minimum compatible version of Ubuntu has been increased to 22.04 (see #2061)

**Full Changelog**: [v1.11.1...v1.12](https://github.com/microsoft/qsharp/compare/v1.11.1...v1.12)

## v1.11.1

We are excited to release v1.11.1 of the Azure Quantum Development Kit! This month's release includes features and bug fixes, such as:

### Configure Pauli Noise Dynamically within Q#

You can now use the `ConfigurePauliNoise` function to dynamically update noise settings during simulation, allowing samples, exercises, or test code to directly set noise used in testing [#1997](https://github.com/microsoft/qsharp/pull/1997)

### Stabilization of the Microsoft.Quantum.Unstable libraries

The `Arithmetic`, `StatePreparation`, and `TableLookup` libraries have been stabilized and are now available under `Std`. Several samples and libraries have been updated to reflect the new location, while the `Microsoft.Quantum.Unstable` namespace will be preserved for backward compatibility [#2022](https://github.com/microsoft/qsharp/pull/2022), [#2043](https://github.com/microsoft/qsharp/pull/2043)

### Support for Qiskit v1.3.0

Changes made to the Qiskit target class in v1.3.0 that broke interoperability with the qsharp Python package are now handled dynamically allowing use of both v1.2 and v1.3 versions of Qiskit [#2050](https://github.com/microsoft/qsharp/pull/2050)

### Other notable changes

- Add three qubit repetition sample to playground by [@swernli](https://github.com/swernli) in [#2003](https://github.com/microsoft/qsharp/pull/2003)
- Add eval and cell events by [@idavis](https://github.com/idavis) in [#2004](https://github.com/microsoft/qsharp/pull/2004)
- Avoid flooding iPython display by [@swernli](https://github.com/swernli) in [#2006](https://github.com/microsoft/qsharp/pull/2006)
- Fix to RCA panic when mapping a tuple input pattern to a non-tuple expression by [@cesarzc](https://github.com/cesarzc) in [#2011](https://github.com/microsoft/qsharp/pull/2011)
- Fix RCA panic by [@orpuente-MS](https://github.com/orpuente-MS) in [#2017](https://github.com/microsoft/qsharp/pull/2017)
- Add class constraints for built-in classes by [@sezna](https://github.com/sezna) in [#2007](https://github.com/microsoft/qsharp/pull/2007)
- Track qubit live-ness during simulation by [@swernli](https://github.com/swernli) in [#2020](https://github.com/microsoft/qsharp/pull/2020)
- Add `Qtest` library that uses class constraints by [@sezna](https://github.com/sezna) in [#2013](https://github.com/microsoft/qsharp/pull/2013)
- Include samples in completions when the document is empty by [@minestarks](https://github.com/minestarks) in [#2009](https://github.com/microsoft/qsharp/pull/2009)
- Remove Refs to Microsoft.Quantum in Libraries by [@ScottCarda-MS](https://github.com/ScottCarda-MS) in [#2041](https://github.com/microsoft/qsharp/pull/2041)
- Add custom operations sample by [@orpuente-MS](https://github.com/orpuente-MS) in [#1995](https://github.com/microsoft/qsharp/pull/1995)
- VS Code extension throws on launch if Q# notebook cell is open by [@minestarks](https://github.com/minestarks) in [#2044](https://github.com/microsoft/qsharp/pull/2044)
- Library for rotation operations by [@msoeken](https://github.com/msoeken) in [#2040](https://github.com/microsoft/qsharp/pull/2040)
- Remove Refs to Microsoft.Quantum in Samples and Katas by [@ScottCarda-MS](https://github.com/ScottCarda-MS) in [#2030](https://github.com/microsoft/qsharp/pull/2030)

**Full Changelog**: [v1.10.1...v1.11.1](https://github.com/microsoft/qsharp/compare/v1.10.1...v1.11.1)

## v1.10.1

We are excited to release v1.10 of the Azure Quantum Development Kit! This month's release includes several new features and improvements including:

### Code editing improvements

Code editing is now greatly improved. A couple of examples of the many improvements:

- **Context aware completions** (#1947) show only the relevant completions for the location. For example, only showing types when in a type position:

  <img width="346" alt="image" src="https://github.com/user-attachments/assets/347c4fc9-c746-438d-bb1a-998b65375e79">

- **Namespace member** (#1947) completion lists are now provided when drilling into namespaces:

  <img width="346" alt="image" src="https://github.com/user-attachments/assets/09c92c4d-68e6-4fbd-b647-9a4fc064b50c">

- **User Defined Type** (#1954) member completions are now populated

  <img width="383" alt="image" src="https://github.com/user-attachments/assets/577addec-32f7-465f-9c3d-b865e033b42c">

And much more! Parser error recovery has also been greatly improved so that editor assistance is available whilst mid-edit in many more scenarios.

### Noisy simulation

You can now add Pauli noise to simulations run from Python or VS Code (#1971, #1975, #1980). This can help model the results of running on a real quantum machine for education purposes, and to help develop and test the effectiveness of error correction.

Below shows the results of configuring 5% bit-flip noise in VS Code and running a histogram on the GHZ sample. This would return only $\ket{000}$ and $\ket{111}$ shot results if run in a noise free simulation.

<img width="944" alt="image" src="https://github.com/user-attachments/assets/5274198c-ece5-4049-ac44-ae9e829fc51d">

To see how to use noisy simulation in Python, check out the sample notebook at <https://github.com/microsoft/qsharp/blob/main/samples/notebooks/noise.ipynb>

### Refreshed API docs interface

The in-editor Q# API documentation has had a UI refresh (#1978). This is accessed via the "Q#: Show API documentation" command in the command palette when editing a Q# file. The new UX allows you to quickly &amp; easily search &amp; navigate the APIs within your project, referenced projects, and the standard library.

<img width="792" alt="image" src="https://github.com/user-attachments/assets/0b6e6026-492f-461d-a9b1-30762915020f">

### File icons

The Q# file extension (.qs) now gets a unique icon in VS Code (#1976)

<img width="279" alt="image" src="https://github.com/user-attachments/assets/6af754e0-b6fa-45b4-b68e-6e379e988cd4">

### Custom measurements and resets

Previously you could define custom gates, but not custom measurement or reset operations. With #1967, #1981, and #1985 this is now possible. This allows for the definition and use of custom operations for quantum simulation and QIR code generation.

Samples for this feature will be added shortly, in the meantime see the test code at <https://github.com/microsoft/qsharp/blob/v1.10.1/compiler/qsc/src/codegen/tests.rs#L529> for an example of how this may be used.

### Python telemetry

In this release we have added telemetry to our `qsharp` Python package to collect minimal and anonymous metrics on feature usage and performance. This will allow us to focus our investments going forward on the most valuable areas. Please see the [notes in the package readme](https://github.com/microsoft/qsharp/blob/v1.10.1/pip/README.md#telemetry) for details on what is collected and how to disable it.

### Other notable changes

- Added DoubleAsStringWithPrecision function - Multiple Katas by @devikamehra in https://github.com/microsoft/qsharp/pull/1897
- Add summary lines back into stdlib readmes by @sezna in https://github.com/microsoft/qsharp/pull/1952
- add Q# package registry document by @sezna in https://github.com/microsoft/qsharp/pull/1932
- Error budget pruning strategy in resource estimator core by @msoeken in https://github.com/microsoft/qsharp/pull/1951
- Use all github dependencies in published libraries by @sezna in https://github.com/microsoft/qsharp/pull/1956
- Fix to partial evaluation generating branch instructions on constant conditions by @cesarzc in https://github.com/microsoft/qsharp/pull/1963
- Show no quantum state when debugging code with no qubits by @swernli in https://github.com/microsoft/qsharp/pull/1953
- More precise completions and namespace member completions by @minestarks in https://github.com/microsoft/qsharp/pull/1947
- UDT field completions by @minestarks in https://github.com/microsoft/qsharp/pull/1954
- Added Pauli noise support to sparse simulator by @DmitryVasilevsky in https://github.com/microsoft/qsharp/pull/1971
- Add custom measurement operations to Q# by @orpuente-MS in https://github.com/microsoft/qsharp/pull/1967
- Expose pauli noise settings in VS Code by @billti in https://github.com/microsoft/qsharp/pull/1975
- Python clients can now run simulation with Pauli noise by @DmitryVasilevsky in https://github.com/microsoft/qsharp/pull/1974
- Add .qs file icons by @billti in https://github.com/microsoft/qsharp/pull/1976
- Python: Result should implement comparison operators by @minestarks in https://github.com/microsoft/qsharp/pull/1979
- Improve the built-in API docs UX by @billti in https://github.com/microsoft/qsharp/pull/1978
- Added sample notebook with noise by @DmitryVasilevsky in https://github.com/microsoft/qsharp/pull/1980
- Add support for custom resets using the `@Reset()` attribute by @orpuente-MS in https://github.com/microsoft/qsharp/pull/1981
- Unify implementations of custom measurements and custom resets by @orpuente-MS in https://github.com/microsoft/qsharp/pull/1985
- Initial Python telemetry by @billti in https://github.com/microsoft/qsharp/pull/1972
- More parser error recovery, unlocking completions in more locations by @minestarks in https://github.com/microsoft/qsharp/pull/1987
- `DumpMachine` output in Python and console should be empty with no qubits allocated by @swernli in https://github.com/microsoft/qsharp/pull/1984
- Disable completions in attribute arguments by @minestarks in https://github.com/microsoft/qsharp/pull/1986
- No completions in comments by @minestarks in https://github.com/microsoft/qsharp/pull/1999

**Full Changelog**: https://github.com/microsoft/qsharp/compare/v1.9.0...v1.10.1

## v1.9.0

The 1.9.0 release of the QDK includes interoperability with Qiskit circuits built upon the core Q# compiler infrastructure.

The Qiskit interop provided by the QDK includes:

- Resource estimation for their Qiskit circuits locally
- Q# Simulation of Qiskit circuits using Q#'s simulation capabilities
- QIR generation from Qiskit circuits leveraging the [modern QDKs advanced code generation capabilities](https://devblogs.microsoft.com/qsharp/integrated-hybrid-support-in-the-azure-quantum-development-kit/).

The [Qiskit interop wiki page](https://github.com/microsoft/qsharp/wiki/Qiskit-Interop) provides a brief overview of the integration while detailed examples, potential errors, and usage with parameterized circuits are demonstrated in the [sample Qiskit interop notebook](https://github.com/microsoft/qsharp/tree/main/samples/python_interop/qiskit.ipynb).

In addition to the Qiskit interop feature, the language service for Q# will now auto-suggest the new standard library API instead of the legacy `Microsoft.Quantum`-prefixed standard library API. For example, when typing `DumpMachine`, you'll now get a suggested import for `Std.Diagnostics.DumpMachine` instead of `Microsoft.Quantum.Diagnostics.DumpMachine`.

### Other notable changes

- Port signed integer math to modern QDK by @sezna in https://github.com/microsoft/qsharp/pull/1841
- Add samples of testing Q# code that prepares a quantum state by @tcNickolas in https://github.com/microsoft/qsharp/pull/1873
- Simplify display of evaluation results in VS Code by @swernli in https://github.com/microsoft/qsharp/pull/1882
- Update samples to reflect latest 1.7 changes; Update katas and stdlib to use structs by @sezna in https://github.com/microsoft/qsharp/pull/1797
- Remove profile selection for Katas by @JPark1023 in https://github.com/microsoft/qsharp/pull/1881
- Include CompareGTSI in the Signed math API by @sezna in https://github.com/microsoft/qsharp/pull/1888
- Update Placeholder.qs by @HopeAnnihilator in https://github.com/microsoft/qsharp/pull/1890
- Implements serialization for physical resource estimation by @msoeken in https://github.com/microsoft/qsharp/pull/1892
- Added DoubleAsStringWithPrecision function - Complex Arithmetics by @devikamehra in https://github.com/microsoft/qsharp/pull/1883
- Generic code with code distance and threshold by @msoeken in https://github.com/microsoft/qsharp/pull/1896
- Basic interop with Qiskit by @idavis in https://github.com/microsoft/qsharp/pull/1899
- Use T gate time for physical factories by @msoeken in https://github.com/microsoft/qsharp/pull/1906
- Basic samples for RE API by @msoeken in https://github.com/microsoft/qsharp/pull/1915
- Introduce `Relabel` API by @swernli in https://github.com/microsoft/qsharp/pull/1905
- Support Adjoint of `Relabel` by @swernli in https://github.com/microsoft/qsharp/pull/1920
- Migrate the standard library to the project system by @sezna in https://github.com/microsoft/qsharp/pull/1912
- Add ProtocolSpecification to API by @msoeken in https://github.com/microsoft/qsharp/pull/1931
- Update circuits widget sizing behavior by @swernli in https://github.com/microsoft/qsharp/pull/1921
- Fix bug preventing display of circuits where same qubit measured more than once by @swernli in https://github.com/microsoft/qsharp/pull/1939
- Add DumpOperation support in Q# by @billti in https://github.com/microsoft/qsharp/pull/1885
- Control how physical qubits are computed in factories by @msoeken in https://github.com/microsoft/qsharp/pull/1940

**Full Changelog**: https://github.com/microsoft/qsharp/compare/v1.8.0...v1.9.0

## v1.8.0

The 1.8.0 release of the QDK includes a number of improvements and fixes, with a focus on refining the project references and editor completions experience.

**Full Changelog**: https://github.com/microsoft/qsharp/compare/v1.7.0...v1.8.0

## v1.7.0

The team is _very_ excited to ship this release. It has some of the most significant improvements to the Q# language in a long time.

### External project references

The biggest feature in this release is the ability to reference other projects and consume their APIs. The projects can be in a separate local directory or published to GitHub. As part of this change, we also introduced `import` and `export` syntax, and generate an implicit namespace hierarchy based on file layout, removing the need for the `namespace` syntax.

For more details see the wiki page at <https://github.com/microsoft/qsharp/wiki/Q%23-External-Dependencies-(Libraries)>. (The official documentation will be updated shortly with more details and examples).

### New struct syntax

We're also introducing a new `struct` syntax, and long term see this as the replacement for the current `UDT` syntax. The custom types created by either are largely compatible, but the new syntax is simpler, cleaner, and similar to several popular languages. See more details at <https://github.com/microsoft/qsharp/wiki/Q%23-Structs> until the official docs are updated.

### Optional EntryPoint

As well as removing the need to wrap code in a `namespace`, we're also removing the need to specify the `EntryPoint` attribute. If you have one callable called `Main` in your project, this will be the default entry point. (Note: Any specified `@EntryPoint` will still take precedence).

### A new standard library namespace

We've also simplified the namespaces for our standard library. What was previously all under `Microsoft.Quantum` can now be accessed under the `Std` namespace. This reduces visual clutter and highlights what APIs are part of the "standard" library included with Q#.

### Example

Taken together the above provides for a much cleaner language with a simple code sharing mechanism. For example, if your project references another project named `Sparkle` which exports an operation named `Correct` that takes a custom type `Input` with a Double and a Qubit, your entire Q# code to call this can be as simple as:

```qsharp
import Std.Diagnostics.DumpMachine;
import Sparkle.Input, Sparkle.Correct;

operation Main() : Unit {
    use q = Qubit[1];
    let x = new Input { A = 3.14, B = q[0] };

    Correct(x);

    DumpMachine();
    MResetZ(q[0]);
}
```

(Note these changes are additional capabilities. There are no breaking changes or requirements to change code to adopt this release).

### Other notable changes

Many other changes have gone into this release. Some of the main ones include:

- Unitary Hack contributions
  - Save RE widget to .png (#1604)
  - Lint rule: Use Functions (#1579)
  - Add doc for internal AND (#1580)
- New DrawRandomBool API (#1645)
- New DoubleAsStringWithPrecision API (#1664)
- Fix display of CCX in a circuit (#1685)
- Completion list improvements (#1682, #1715)
- New samples (e.g. #1721)
- Many more Katas additions and updates
- Various bug fixes and perf improvements
- Lots of engineering improvements to build times, testing, pipelines, etc.

**Full Changelog**: https://github.com/microsoft/qsharp/compare/v1.6.0...v1.7.0

We hope you enjoy this release. Please log an issue if you need any assistance or to provide feedback. Thanks!

## v1.6.0

Welcome to the v1.6.0 release of the Azure Quantum Development Kit!

The big feature in this release is the ability to compile Q# programs to QIR that require "Adaptive Profile" capabilities. This enables programs to take advantage of the latest capabilities of quantum hardware, such as the ability to perform mid-circuit measurement of qubits, branch based on the results, and perform some classical computations at runtime. For more details, see <https://aka.ms/qdk.qir>.

We've added or updated a number of samples that can leverage Adaptive Profile capabilities, such as the [Three Qubit Repetition Code](https://github.com/microsoft/qsharp/blob/main/samples/algorithms/ThreeQubitRepetitionCode.qs) and the [Iterative Phase Estimation notebook](https://github.com/microsoft/qsharp/blob/main/samples/notebooks/iterative_phase_estimation.ipynb). Please do try it out and give us your feedback!

As part of the above work, the previous code generation approach was replaced, even in the non-Adaptive (_"base profile"_) case. Please log an issue if you see any unexpected change in behavior.

Other notable new features include Q# linting support in Jupyter Notebooks, CodeActions in VS Code to fix certain Q# errors, Q# library documentation inside VS Code, and more!

### Other notable changes

- Add linting support to notebooks (Closes #1277) by @orpuente-MS in https://github.com/microsoft/qsharp/pull/1313
- Use new QIR gen API for Base Profile by @idavis in https://github.com/microsoft/qsharp/pull/1400
- Allow generating circuits for operations despite no entrypoint error by @minestarks in https://github.com/microsoft/qsharp/pull/1432
- Fix lint message formatting by @orpuente-MS in https://github.com/microsoft/qsharp/pull/1444
- Change the default level of the DivisionByZero lint to "error" by @orpuente-MS in https://github.com/microsoft/qsharp/pull/1445
- Adding Adaptive RI profile by @idavis in https://github.com/microsoft/qsharp/pull/1451
- Handle impossible factories in RE API by @msoeken in https://github.com/microsoft/qsharp/pull/1463
- Fix global phase for `PauliI` rotation and `DumpRegister` by @swernli in https://github.com/microsoft/qsharp/pull/1461
- Documentation in the VSCode - core, std, and current project by @DmitryVasilevsky in https://github.com/microsoft/qsharp/pull/1466
- Three qubit repetition code sample works in Adaptive Profile by @DmitryVasilevsky in https://github.com/microsoft/qsharp/pull/1534
- GHZ and CAT samples work in Adaptive and Base Profiles by @DmitryVasilevsky in https://github.com/microsoft/qsharp/pull/1532
- Add messages to samples in /samples/language by @goshua13 in https://github.com/microsoft/qsharp/pull/1509
- Make `SpreadZ` utility iterative instead of recursive by @swernli in https://github.com/microsoft/qsharp/pull/1545
- Support target name in Python, remove Adaptive warnings by @swernli in https://github.com/microsoft/qsharp/pull/1549
- Avoid panic from `DumpRegister` in circuit display by @swernli in https://github.com/microsoft/qsharp/pull/1554
- Respect configured target profile for histogram in VS Code by @swernli in https://github.com/microsoft/qsharp/pull/1565
- Update to Rust 1.78 by @orpuente-MS in https://github.com/microsoft/qsharp/pull/1570
- Respect target setting for "Estimate" command by @swernli in https://github.com/microsoft/qsharp/pull/1576
- Add support for CodeActions in the Language Service by @orpuente-MS in https://github.com/microsoft/qsharp/pull/1495
- Read correct field in QEC scheme by @msoeken in https://github.com/microsoft/qsharp/pull/1602
- Fix panic when updating array with dynamic value by @swernli in https://github.com/microsoft/qsharp/pull/1606
- Added dot product via iterative phase estimation sample by @DmitryVasilevsky in https://github.com/microsoft/qsharp/pull/1562
- Reset zoom level when circuit window is resized by @minestarks in https://github.com/microsoft/qsharp/pull/1592
- Fix normalization math in `DumpRegister` by @swernli in https://github.com/microsoft/qsharp/pull/1608
- Adaptive quantum computing notebook samples by @cesarzc in https://github.com/microsoft/qsharp/pull/1614

**Full Changelog**: https://github.com/microsoft/qsharp/compare/v1.4.0...v1.6.0

## v1.4.0

Welcome to the v1.4.0 release of the Azure Quantum Development Kit. The main highlights of this release are:

- Circuit visualization by @minestarks in #1247, #1267 #1269, #1295, #1318, #1361, and more! See more details on this feature in the official docs, or in the [repository wiki](https://github.com/microsoft/qsharp/wiki/Circuit-Diagrams-from-Q%23-Code)
- Formatting improvements by @ScottCarda-MS in #1289, #1303, #1310, #1329
- Update language service when manifest is saved by @orpuente-MS in #1366

Other notable fixes and improvements include:

- Fix DumpMachine() output in VS Code debug console by @minestarks in https://github.com/microsoft/qsharp/pull/1299
- Fix completion auto-open position in notebook cells by @minestarks in https://github.com/microsoft/qsharp/pull/1398
- Update doc comments in std library by @DmitryVasilevsky in https://github.com/microsoft/qsharp/pull/1401

And lots of Katas updates! Including:

- Add state flip task to Single-Qubit Gates kata by @WWhitedogi in https://github.com/microsoft/qsharp/pull/1343
- Add tasks 1.8, 1.9, 1.10 to Superposition Kata by @jkingdon-ms in https://github.com/microsoft/qsharp/pull/1346
- Add sign flip, basis change, amplitude change tasks to Single-Qubit Gates kata by @WWhitedogi in https://github.com/microsoft/qsharp/pull/1352
- Add global phase -1, relative phase i, and complex relative phase tasks to Single-Qubit Gates kata by @WWhitedogi in https://github.com/microsoft/qsharp/pull/1369
- Add tasks 1.11, 1.12 to Superposition Kata by @jkingdon-ms in https://github.com/microsoft/qsharp/pull/1381
- Add task 2.1 to Superposition kata by @tcNickolas in https://github.com/microsoft/qsharp/pull/1395
- Update READMEs to add details on building playground and katas by @Manvi-Agrawal in https://github.com/microsoft/qsharp/pull/1402
- Add tasks on Bell states changes to Multi-Qubit States kata by @WWhitedogi in https://github.com/microsoft/qsharp/pull/1385
- Add CZ section and CNOT and CZ tasks to Multi-Qubit Gates kata by @WWhitedogi in https://github.com/microsoft/qsharp/pull/1389
- Adds task 1.13 to Superposition Kata by @frtibble in https://github.com/microsoft/qsharp/pull/1382

**Full Changelog**: https://github.com/microsoft/qsharp/compare/v1.3.1...v1.4.0

## v1.3.1

Includes a fix for an issue rendering DumpMachine calls in VS Code.

## v1.3.0

Welcome to the v1.3.0 release of the Azure Quantum Development Kit. The main highlights of this release are:

- Initial support for linting (#1140)
- Document and selection formatting (#1172 and #1275)
- Authenticate to Azure Quantum workspaces via a connection string (#1238)
- Add a 'Create Q# project' command (#1286)
- Significant performance improvements from using mimalloc (#1249)
- More significant performance improvements via CFG usage (#1261)
- Add `Microsoft.Quantum.Measurement` to the prelude (#1233)
- Changes to the data returned by `dump_machine` and `dump_operation` (#1227)

And more! See <https://github.com/microsoft/qsharp/compare/v1.2.0...v1.3.0> for the full list of changes.

## v1.2.0

Welcome to the v1.2.0 release of the Azure Quantum Development Kit. The main highlights of this release are:

- Added the DumpRegister API (#1173)
- Added code distance to Resource Estimation tooltips (#1205)
- Use optimized AND for decomposition (#1202)
- Remove the "Message:" prefix from Message output by @colommar (#1175)
- Generate Q# API docs for [learn.microsoft.com](https://learn.microsoft.com/en-us/qsharp/api/qsharp-lang/) (#1150)
- Show codelens on entry point in VS Code to Run, Debug, Histogram, and Estimate (#1142)
- Support generating QIR with custom intrinsics (#1141)
- Fix hover info for lambdas passed to generic functions (#1161)
- Fix panic on in-place update optimization (#1149)
- Add boolean Xor API (#1100)

And much more! See <https://github.com/microsoft/qsharp/compare/v1.1.3...v1.2.0> for the full change log.

## v1.1.3

Welcome to the v1.1.3 release of the Azure Quantum Development Kit. This release is largely a bug fixing release of v1.1. Some notable changes include:

- Use fixed seed for random circuit generation in resource estimation sample in https://github.com/microsoft/qsharp/pull/1097
- Consolidate samples and run notebooks in build in https://github.com/microsoft/qsharp/pull/1070
- Fix typos in Q# standard lib documentation by @filipw in https://github.com/microsoft/qsharp/pull/1101
- Session now exits when there is a runtime failure when running without debugging in https://github.com/microsoft/qsharp/pull/1103
- Pure state preparation added to unstable standard library in https://github.com/microsoft/qsharp/pull/1068
- Use relevant icon for locals completion by @filipw in https://github.com/microsoft/qsharp/pull/1111
- Prefer open file contents to disk contents in https://github.com/microsoft/qsharp/pull/1110
- Fix BOM handling in Python in https://github.com/microsoft/qsharp/pull/1112
- Update spans used for some type mismatch errors in https://github.com/microsoft/qsharp/pull/1098
- Evaluator performance improvements in https://github.com/microsoft/qsharp/pull/1116
- Fix state ordering in Python in https://github.com/microsoft/qsharp/pull/1122
- Set notebook cell language back to Python if `%%qsharp` magic isn't there in https://github.com/microsoft/qsharp/pull/1118
- Clarify instructions on running the playground in https://github.com/microsoft/qsharp/pull/1134
- New factoring algorithm sample for resource estimation in https://github.com/microsoft/qsharp/pull/1058

**Full Changelog**: https://github.com/microsoft/qsharp/compare/v1.1.1...v1.1.3

## v1.1.1

Welcome to the v1.1 release of the Azure Quantum Development Kit. The main highlights of this release are:

- Space-time scatter charts for resource estimation via #985
- Additional samples targeted for use with resource estimation via #1019, #1033, and #1067
- Changes to the order of bits in the |ket\> representation via #1079
- Highlighting of errors in cells in Jupyter Notebooks via #1071
- New `dump_operation` API in Python via #1055
- Added `BoolArrayAsBigInt` to the standard library via #1047 (thanks @filipw)
- Added ability to set random seeds for quantum or classical simulation via #1053
- Various other minor fixes and improvements

## v1.0.33

Welcome to the v1.0 release of the Azure Quantum Development Kit. Being a version 1.0 release, this release includes all of our initial features, including:

- VS Code extension for desktop and web
- Rich Q# language service support
- A Q# compiler and simulator
- Vastly improved performance over the prior QDK
- Q# debugging
- The `qsharp` and `qsharp-widgets` Python packages.
- Jupyter Notebook integration
- Quantum Resource Estimation
- Azure Quantum service integration

And more! See the release blog post for more details at <https://devblogs.microsoft.com/qsharp/announcing-v1-0-of-the-azure-quantum-development-kit/>
