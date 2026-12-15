# QIR programs on a machine and its resumers

The [`qir`](../qir.rs) module of `qdk_simulators` runs the programs the
QDK compiles today, Adaptive Profile QIR programs, on any quantum
target. A machine runs their classical part, written once, and hands
each batch of quantum calls to whoever resumes it, a resumer. The
machine is pulled: it never calls its target, it stops at each batch
and waits to be resumed. So each resumer decides how its shots run
(one by one, grouped by their next batch, awaiting a device, paused by
a debugger), while the program's classical part stays in one
implementation for every target.

## The problem

The QDK [compiles](../../../qdk_package/qdk/_adaptive_pass.py) an
Adaptive Profile QIR program to a bytecode, and three interpreters run
it today, each written for one target:
[`run_shot`](../bytecode/runtime.rs) for the CPU simulators,
[a shader](../gpu_full_state_simulator/gpu_statevector_shaders.wgsl) for
the GPU simulator, and
[an interpreter](../../../qdk_package/qdk/simulation/_qodec/_interpreter.py)
for the Qodec runtime. Each implements the same classical semantics
(branches, arithmetic on measured values, records) and calls its target
as it goes, so:

- **Duplication.** A new target needs a new interpreter, and the copies
  drift: a recursion nine calls deep stops the shader's shot, where
  `run_shot` and Qodec's interpreter run on.
- **No composition.** Noise, an error-correcting code or an observer
  between the program and its target must be written into an
  interpreter, for that target alone.
- **A fixed way to run shots.** None can await a target that answers
  later, send one call for the shots whose next batch is equal, or stop
  between two batches, which a device, a GPU and a debugger need.

## The model

Three parts, which meet at a batch of quantum calls and its outcomes:

- A [`QirProgram`](program.rs) is built once from the bytecode, which it
  checks, refusing its faults all at once. It says before any shot what a
  shot needs: its qubits and its two-qubit gates.
- A [`QirMachine`](machine.rs) runs the program's classical part. Rather
  than call a simulator, it returns to its caller at each batch of quantum
  calls. A shot's state lives in its own
  [`QirShotContext`](machine/shot_context.rs), so one machine, which
  holds only the program, serves any number of shots, on any thread.
- A [`QirResumer`](resumer.rs) holds each shot's quantum state. It
  resumes a shot's context, gets the batch of quantum calls
  ([`QirCall`](call.rs)) at which it stops, runs them on that state, and
  resumes the context with their outcomes ([`QirOutcome`](outcome.rs)).

```mermaid
flowchart TD
    B["the QDK's bytecode"] -- "checked and decoded once,<br/>or refused with every fault" --> P[QirProgram]
    P -- "runs its classical part" --> M["QirMachine<br/>(returns at each batch)"]
    R["QirResumer:<br/>runs each batch on<br/>the shot's quantum state"] -- "resume a shot's QirShotContext<br/>(one per shot)<br/>with the outcomes (QirOutcome)" --> M
    M -- "QirStop: a batch of QirCalls,<br/>or the shot's records;<br/>or a QirTrap" --> R
```

Step by step, for a run of shots:

```mermaid
sequenceDiagram
    actor U as user
    participant R as QirResumer
    participant M as QirMachine
    U->>R: run(machine, shots)
    loop each shot, in any order, or many at once
        R->>M: start_shot()
        M-->>R: a QirShotContext, the shot's state between stops
        loop until the shot ends
            R->>M: resume(context, outcomes), empty the first time
            alt QirStop::Batch
                M-->>R: a batch of quantum calls
                Note over R: runs the calls in order on the shot's quantum state, and takes one outcome per call that writes a result
            else QirStop::Ended
                M-->>R: the shot's records
            else QirTrap
                M-->>R: why the shot stopped
            end
        end
    end
    R-->>U: each shot's records, or the first failing shot
```

## Writing a resumer

A resumer implements [`QirResumer`](resumer.rs), whose `run` states the
rules it keeps, and drives each shot with the loop of
[`QirMachine`](machine.rs)'s doc.

## Where a program comes from

`QirProgram::new` takes the bytecode that the QDK's
[adaptive pass](../../../qdk_package/qdk/_adaptive_pass.py) writes.
The package's `run_qir_cpu` and `run_qir_clifford`
([`_simulation.py`](../../../qdk_package/qdk/simulation/_simulation.py))
run the pass and hand its `as_dict()` to Rust, where
`adaptive_program_from_pydict`
([`qir_simulation.rs`](../../../qdk_package/src/qir_simulation.rs)) makes
the `AdaptiveProgram<u64>` that `run_shot` runs today. Nothing in the
package builds a `QirProgram` yet, so the tests write the bytecode by
hand.
[`bytecode/encoding.rs`](../bytecode/encoding.rs) mirrors the pass's
encoding.

## Which type for what

| Type                                                                                               | A caller uses it to                                                                |
| -------------------------------------------------------------------------------------------------- | ---------------------------------------------------------------------------------- |
| [`QirProgram`, `TwoQubitGate`](program.rs)                                                         | build a program once, and learn what its shots need                                |
| [`QirMachine`, `QirStop`](machine.rs), [`QirShotContext`](machine/shot_context.rs)                 | run the classical part: start a context, then resume it with outcomes at each stop |
| [`QirResumer`, `QirShotId`, `QirResumeError`](resumer.rs)                                          | run shots on a quantum state of one's own, and learn which shot failed first       |
| [`QirCall`](call.rs), [`QirInstruction`](instruction.rs), [`QirOutcome`, `QirReadout`](outcome.rs) | read a batch's calls, and answer each call that writes a result                    |
| [`QirGate`](gate.rs), [`OperatorMatrix`](operator_matrix.rs)                                       | take a gate call's matrix, at its angle                                            |
| [`QirFaults`, `QirFault`, `QirFaultSite`, `QirError`, `SideTable`](fault.rs)                       | learn every fault building found in the bytecode, where it is and what it is       |
| [`QirTrap`](trap.rs)                                                                               | learn why a context stopped on a fault found while it runs                         |

Each file's header gives the rules of its part.

## Tests

The tests beside each file (for instance
[`program/check/tests.rs`](program/check/tests.rs) and
[`machine/tests/`](machine/tests/)) pin each rule of building and of the
machine, one rule per test. Where the machine differs from
`run_shot`, the test or the check says why (`COMPATIBILITY NOTE`), or
asks for a review (`DISCUSS COMPATIBILITY`).

## Further reading

[The design notes](design.md): one shot traced from QIR to its records,
and designs of the same kind.
