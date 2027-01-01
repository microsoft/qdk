# The QIR machine: design notes

The [README](README.md) gives the model: a program, a machine that runs
its classical part, and resumers that run its quantum calls. Each file's
header gives the rules of its part. This page adds one shot traced from
QIR to its records, and further reading.

## One shot, from QIR to its records

The program `MeasurementComparison` of the Python package's tests
([`MeasurementComparison.ll`](../../../qdk_package/tests-integration/resources/adaptive/output/MeasurementComparison.ll)),
cut (`…`) and annotated (the `;` comments):

```llvm
block_0:
  %var_9 = alloca i1                                          ; memory
  …
  call void @X(ptr inttoptr (i64 0 to ptr))                   ; qubit 0
  call void @CNOT(ptr inttoptr (i64 0 to ptr), ptr inttoptr (i64 1 to ptr))
  call void @__quantum__qis__m__body(ptr inttoptr (i64 0 to ptr), ptr inttoptr (i64 0 to ptr))   ; qubit 0 → result 0
  call void @__quantum__qis__m__body(ptr inttoptr (i64 1 to ptr), ptr inttoptr (i64 1 to ptr))   ; qubit 1 → result 1
  call void @Reset(ptr inttoptr (i64 0 to ptr))
  call void @Reset(ptr inttoptr (i64 1 to ptr))
  %var_7 = call zeroext i1 @__quantum__rt__read_result(ptr inttoptr (i64 0 to ptr))             ; result 0 → register
  store i1 %var_7, ptr %var_9                                 ; register → memory
  …
  %var_18 = icmp eq i1 %var_17, false
  br i1 %var_18, label %block_1, label %block_2              ; feed-forward
  …
block_3:
  …
  %var_36 = load i1, ptr %var_21
  call void @__quantum__rt__bool_record_output(i1 zeroext %var_36, ptr @1)                       ; record: a bool
  …
```

- A **qubit** is an id: the pointer is the id, not an address. Its state
  is the resumer's; a call names it by its id.
- A **result** is a slot that a measurement writes
  (`__quantum__qis__m__body` returns `void`), and only `read_result`
  turns it into a value. That is what lets the quantum part run ahead:
  the machine need not stop until the program reads.
- **Registers** (LLVM's SSA values) and **memory** (`alloca`, `load`,
  `store`) are classical, and belong to the shot's context.
- **Records** (`__quantum__rt__*_record_output`) are the context's too,
  given all together when the shot ends; the resumer never sees them.

The `qis` functions are mostly quantum calls, sent to the resumer, and
the `rt` functions mostly classical, run by the machine. The exceptions:
`__quantum__qis__read_result__body` is a read, run by the machine;
`__quantum__rt__readout_noise` is sent to the resumer in the batch; and
the pass drops `__quantum__qis__barrier__body`, `__quantum__rt__initialize`
and `__quantum__rt__{begin,end}_parallel`.

A resumer runs one shot of it so; the records are the output its Python
test expects
([`MeasurementComparison.out`](../../../qdk_package/tests-integration/resources/adaptive/output/MeasurementComparison.out)):

```mermaid
sequenceDiagram
    participant R as Resumer (QirResumer)
    participant M as QirMachine
    participant S as Quantum state (a simulator, a device)
    R->>M: resume(context, [])
    Note over M: x q0, cx q0 q1 join the batch<br/>mz q0 into r0 joins it, r0 now awaited<br/>mz q1 into r1, reset q0, reset q1<br/>read_result r0 reads an awaited result: it stops
    M-->>R: Batch [x(qubit 0), cx(qubit 0, qubit 1), mz(qubit 0, result 0),<br/>mz(qubit 1, result 1), reset(qubit 0), reset(qubit 1)]
    R->>S: the batch's calls, in order
    S-->>R: r0 = One, r1 = One
    R->>M: resume(context, [(result 0, One), (result 1, One)])
    Note over M: read_result r0 into var_7, stored in var_9<br/>icmp, br to block_2 (feed-forward)<br/>four bool records, ret
    M-->>R: Ended(records [true, false, true, true])
```

Two resumes, one batch: the quantum part went to the quantum state once,
and every classical instruction ran in the machine. The machine's tests
run this shot from bytecode written by hand from the `.ll` file
([`batches.rs`](machine/tests/batches.rs)).

## Further reading

The machine is pulled: a resumer asks it for each batch, and it never
calls out. Designs of the same kind:

- Sans-I/O protocol implementations, the closest design:
  https://sans-io.readthedocs.io/how-to-sans-io.html
- Pull against push parsers (StAX against SAX):
  https://docs.oracle.com/javase/tutorial/jaxp/stax/why.html
- Coroutines: Lua 5.4 manual §2.6 and `lua_resume` (§4.5),
  https://www.lua.org/manual/5.4/manual.html#2.6; Python's
  `generator.send`,
  https://docs.python.org/3/reference/expressions.html#generator.send;
  de Moura and Ierusalimschy, "Revisiting Coroutines",
  https://www.inf.puc-rio.br/~roberto/docs/MCC15-04.pdf
- Rust: `std::ops::Coroutine` (nightly), whose `resume` the machine's
  follows, as `QirStop` follows its `CoroutineState`; and `Future::poll`,
  https://rust-lang.github.io/async-book/
