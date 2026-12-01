# Executor protocol core

This crate defines the executor protocol: the contract by which parts
written independently compose to run a quantum program's shots. A driver,
such as a program runtime, sends the program's instructions in calls on
many shots at once, and reads back their readouts. An executor, such as a
simulator or a device, runs the instructions on each shot's state.
Adapters between them translate or observe each call and its reply.

Today, runtimes, simulators and devices, and the debuggers, noise models
and profilers between them, are joined through code written and tested
for each pair. A new simulator needs that code again for each runtime, and
a new debugger for each pair it observes.

The protocol removes that code. Each part is written and tested once,
against the protocol, and reused as it is: a new simulator runs every
driver whose instructions it accepts, and a new debugger observes every
pair it fits between. This crate composes the parts, and is tested here,
so a new composition of tested parts needs no code of its own. Before any
part runs, composing checks that each part accepts what the part above it
sends, and that the executor offers the features the parts require. A
mismatch is reported then, naming the part at fault, rather than showing
later as wrong results.

The protocol provides:

- **Reusability:** a part is written once and reused wherever its
  instructions fit. An executor runs a driver that sends only some of the
  instructions it accepts, such as a Clifford program on a full simulator.
  Parts whose instructions differ compose through a translating adapter,
  such as a lowering. A part's author shows once, with the conformance kit
  (the `executor_protocol/conformance` crate), that the part keeps the
  rules the protocol cannot check as it runs.
- **Compositionality:** a composition is itself a part, however its parts
  are grouped ([Composing](#composing)). So the parts beside a remote
  device are served over a network as one executor.
- **Flexibility:** parts compose as types, or as values chosen at run
  time, such as an executor named in a configuration file. Any async
  runtime drives a run, or a caller blocks on it.
- **Extensibility:** a new part or instruction set is written against the
  protocol alone ([Writing a part](#writing-a-part)). A behaviour such as
  a noise model, a debugger or a real-time decoder is added as an adapter,
  between any pair it fits. A part declares the features it requires, such
  as replay, and composing checks them.
- **Performance:** a call carries many shots, writes its reply into
  storage that is reused, and never blocks a thread. Parts composed as
  types call each other directly. The protocol's checks run only on calls
  marked for checking
  ([What is checked, and when](#what-is-checked-and-when)).
- **Reproducibility:** the run's seed goes with every call. So a part that
  draws from the seed and the shot's id gives each shot the same draws,
  however the shots are split into calls.

## Terms

- **Part:** a driver, an adapter or an executor.
- **Join:** where a part sends to the part below it. Parts joined one on
  the next form a composition, with or without a driver on top.
- **Instruction set** (**set**): the vocabulary at a join: its
  instructions, the readouts they give, and the status it reports per shot
  ([`InstructionSet`](src/instruction_set.rs)). A status carries what
  readouts cannot, such as a device's rejection of a shot. A sent set fits
  a received one when the receiver accepts every instruction the sender may
  send and reports every status the sender reads.
- **Shot:** one run of a program, named by its id
  ([`ShotId`](src/call/batch/shot_id.rs)). A part keeps a shot's state
  across its run's calls by its id: a decoder keeps each shot's syndromes
  from round to round, and a part that saves a shot's measurements forgets
  them when the shot ends.
- **Shot set:** a run's shots, at least one and each once
  ([`ShotSet`](src/shot_set.rs)). A run gives one output per shot, in the
  set's order, so a debugger can rerun one shot alone with the full run's
  seed.
- **Batch:** the same instructions on a set of shots
  ([`Batch`](src/call/batch.rs)). A GPU simulator runs many shots in one
  pass, so a batch carries the same instructions to many shots.
- **Call:** a list of batches, sent below in one `execute`. A call holds
  several batches when its shots need different instructions: a
  simulator that groups shots by what they read continues the shots that
  read zero and those that read one as a batch each, in one call. A
  call's shots are its distinct shot ids: a shot in two of its batches
  counts once. A call fits the executor's limit when it holds at most that
  many shots.
- **Checked batch:** a batch marked with [`Batch::checked`](src/call/batch.rs):
  the parts it enters check its instructions, and its call's reply is
  counted. A checked call is one that holds a checked batch. Mark batches
  while developing a part, and leave the mark off for runs of tested parts.
- **Seed:** the run's [`Seed`](src/call/seed.rs), sent with each call. A
  noise model draws a shot's faults from the seed and the shot's id, so its
  faults do not depend on the shots beside it, and a debugger that reruns
  one shot alone gets the readouts it gave in the full run.
- **Replies** and **reply:** an executor appends a call's readouts and
  statuses to [`Replies`](src/call/replies.rs), storage the composition
  reuses. The part above reads them as a `Reply`, borrowed until the
  `Replies` are next written. Appending lets a run of many calls reuse one
  store rather than allocate a reply per call, and lets the composition
  count the reply a checked call appends: a missing readout fails the call,
  rather than shift every later shot's readouts.
- **Pending call:** a call whose `execute` returned `Pending`, as the
  executor could not reply at once. The caller calls it again, with the
  same call and replies, until it is ready. A device takes time per call:
  meanwhile, the caller's thread prepares the next call.
- **Executor composition:** the parts below a join: the executor last, or
  an adapter on an executor composition.

## The roles

| Role     | Trait                         | What it does                                                                                                                                                                                                                                                           | What it states                                                                                                                                                                                                                                                                   |
| -------- | ----------------------------- | ---------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- | -------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| Driver   | [`Driver`](src/driver.rs)     | owns a run's loop: sends calls for its shots and gives one output per shot                                                                                                                                                                                             | the set it sends (`sent_set`), and the [`Features`](src/features.rs) it requires of the executor (replay, mid-shot readouts; none by default)                                                                                                                                    |
| Adapter  | [`Adapter`](src/adapter.rs)   | sits between two sets: takes each call in `adapt`, which is `execute` with the parts below as one more argument, executes calls below, and replies from their replies; forgets the shots that end (`end_shots`) and releases what the run held when it ends (`finish`) | the set it accepts given the set below (`accepted_set`), the set it sends (`sent_set`), the features it requires, and the limit on a call's shots it offers above (`offered_limits`): the limit below by default, or its own when it sends a call's shots in several calls below |
| Executor | [`Executor`](src/executor.rs) | runs a call and appends its reply (`execute`), or returns `Pending` and wakes its caller once the reply is in; forgets the shots that end and releases what the run held, as an adapter does                                                                           | the set it accepts (`accepted_set`), and its [`Capabilities`](src/executor/capabilities.rs): the features it offers and the most shots it takes in one call, if any                                                                                                              |
| Runner   | [`Runner`](src/runner.rs)     | a driver composed on an executor: runs a shot set with a seed, then ends the shots its calls reached and finishes each part                                                                                                                                            | nothing of its own: composing checked what its parts state                                                                                                                                                                                                                       |

Every part has a `name`, its type's by default, which errors carry. A
composition is named by its parts' names, top to bottom:
`"Sampler >> Encoder"` for a driver through an adapter.

## Composing

A composition plays the role of its open end, where parts can still be
added, and is named by that role. A driver on an executor leaves no open
end: it is the terminal composition, a runner, onto which nothing
composes. The methods `through` and `on` come with the
[`prelude`](src/lib.rs).

| Composition    | Name                 | Parts can still be added | It is a                   |
| -------------- | -------------------- | ------------------------ | ------------------------- |
| `d.through(a)` | driver composition   | below it                 | driver                    |
| `a.on(e)`      | executor composition | above it                 | executor                  |
| `a.through(b)` | adapter composition  | above and below it       | adapter                   |
| `d.on(e)`      | terminal composition | nowhere                  | [`Runner`](src/runner.rs) |

Each composition but the terminal one is a part of the role it plays, so
it composes further as that part does. A driver through an adapter is a
driver: a driver and the tracer of its calls, built once, compose on any
executor that accepts what the tracer sends. Two adapters composed are an
adapter: a profiler over a translation passes wherever one adapter is
taken. An adapter on an executor is an executor: the parts beside a device
are served over a network as one executor. Its near end is an executor to
the parts above it, so any driver runs on it as on a local simulator; its
far end calls the parts beside the device as their driver would. Every
value that crosses the network is a serde value: a set, a call's shots and
seed, a shot set, capabilities, an error. Parts chosen at run time compose
one `on` at a time, each composition boxed as a `Box<dyn Executor<Set =
S>>`. A driver on an executor is a runner, which runs the composition, and
onto which nothing composes.

So the same parts may be grouped in any way, their order kept:
`d.through(a).through(b).on(e)`, `d.through(a.through(b)).on(e)` and
`d.on(a.on(b.on(e)?)?)` group four parts in three ways. Each grouping
meets the same checks and gives each shot the same output
([the adapter composition's tests](src/composition/adapter_composition/tests.rs)):
composing is **associative**. A group can thus be built before what lies
below it is known, and whatever takes one part takes a group.

At `on`, before any part runs, composing checks at each join the
protocol's contracts that hold for the whole run
([`ProtocolContract`](src/protocol_contract.rs);
[What is checked, and when](#what-is-checked-and-when) lists them all):

- **The set at a join:** what the part above sends fits what the part
  below accepts.
- **Required features:** the executor offers every feature the driver and
  each adapter require, such as replay. An adapter passes every feature
  through, so each requirement is checked against the executor, wherever
  the part that requires it sits.
- **An adapter's sets, L1, "an adapter accepts only what it can send
  below":** given the set the parts below accept, what the adapter sends
  for all it accepts fits that set.

A second law of an adapter, **L2, "what an adapter sends grows with what
it receives"**, says that a set that fits another is sent as a set that
fits what the other is sent as ([`Adapter`](src/adapter.rs)). It holds
over every pair of sets, so composing cannot check it: the adapter's
author does, with the conformance kit.

With L1 and L2, whatever fits the set an adapter accepts fits below once
sent. So composing checks each adapter once, on all it accepts, whatever
the part above sends, and a group meets the checks of its parts: grouping
changes no check.

A mismatch is a [`ProtocolError`](src/protocol_error.rs) that lists each
unmet requirement as an [`UnmetRequirement`](src/protocol_error.rs),
naming the part that requires and the part that provides.

## Running

A [`Runner`](src/runner.rs), such as `driver.through(adapter).on(executor)`
gives, runs any [`ShotSet`](src/shot_set.rs) with a caller's seed or a
drawn one. [`block_on`](src/runner/block_on.rs) waits for a run on a
thread with no async runtime.

When a run ends, however it ends, the runner ends the shots its calls
reached and the driver did not end, then finishes each part, top to
bottom ([docs/checks.md](docs/checks.md#the-end-of-a-run)).

A fault in a run is a [`ProtocolError`](src/protocol_error.rs), which
names the part and says whether anything ran.

## Writing a part

A part implements the trait of its role ([The roles](#the-roles)). Before
writing one, look in the facilities (the `executor_protocol/facilities`
crate): they give, written and tested once, the shapes the roles leave
out. A caller that owns its loop calls a composition through a session; a
debugger that must see each reply below before its next call writes its
adapter as steps; a re-encoding joins two sets that number the same gates
otherwise; a lowering translates each instruction into instructions of
another set; a link carries a composition's calls across a byte stream;
and a call-splitting adapter sends a call over an executor's limit as
several calls.

Below are two parts from the tests, a driver and an executor. The tests'
fakes hold adapters too: one that translates
([`repetition3_adapter.rs`](src/fakes/repetition3_adapter.rs)), one that
passes every call through, as a profiler does
([`forwarding_adapter.rs`](src/fakes/forwarding_adapter.rs)), and one that
keeps state per shot, as a decoder does
([`telling_adapter.rs`](src/fakes/telling_adapter.rs)).

### A driver

A driver holds the program: it translates it into calls, so it states the
set and the features the program requires. It calls the part below
through `execute`, which follows Rust's standard async contract, that of
[`Future::poll`](https://doc.rust-lang.org/std/future/trait.Future.html#runtime-characteristics)
(`std::task`'s `Context`, `Waker` and `Poll`): a waiting caller sleeps
until woken, and any async runtime can drive a run. A caller awaits a call
with `poll_fn` over `execute`, then reads its reply.

This driver samples a Bell pair, from
[the runner's tests](src/runner/tests.rs). `FakeGateSet`, `BELL` and
`FakeRecords` are the tests' fakes: a small gate set, the Bell program in
it, and each shot's readouts (`Vec<Vec<bool>>`). The driver awaits one
call below and splits its readouts by shot with
[`readouts_by_shot`](src/call/batch.rs).

```rust
/// Samples the Bell program: each shot's two readouts, random and equal.
struct FakeBellSamplerDriver(FakeGateSet);

impl Driver for FakeBellSamplerDriver {
    type Set = FakeGateSet;
    type Output = Vec<bool>;

    fn sent_set(&self) -> &FakeGateSet {
        &self.0
    }

    async fn drive(
        &mut self,
        shots: &[ShotId],
        seed: Seed,
        below: &mut impl Executor<Set = FakeGateSet>,
    ) -> Result<FakeRecords, ProtocolError> {
        let call = [Batch::new(shots, &BELL)];
        let mut replies = Replies::default();
        poll_fn(|cx| below.execute(cx, &call, seed, &mut replies)).await?;
        Ok(readouts_by_shot(&call, &self.0, replies.reply().readouts)
            .map(|(_, readouts)| readouts.to_vec())
            .collect())
    }
}

/// The Bell sampler composed on `device`.
fn sampler_on(device: impl Executor<Set = FakeGateSet>) -> impl Runner<Output = Vec<bool>> {
    FakeBellSamplerDriver(FakeGateSet::all(2))
        .on(device)
        .expect("the sampler fits the device")
}

/// The records of one run of `shots` with `seed`.
fn sampled(
    runner: &mut impl Runner<Output = Vec<bool>>,
    shots: impl IntoIterator<Item = u32>,
    seed: impl Into<Option<u64>>,
) -> FakeRecords {
    block_on(runner.run(&ShotSet::ids(shots), seed)).expect("the run records")
}
```

So `sampled(&mut sampler_on(device), 0..4, 7)` gives each of the four
shots its two readouts, the same in any run with seed 7 on a device that
replays. A run with no seed (`None`) draws its own.

### An executor that holds a resource

A runner is composed per program, so composing must stay cheap. A part
that holds an expensive resource (a device session, GPU memory, a
compiled cache) keeps it behind a handle it clones, such as an `Arc`, and
acquires what a run needs at the run's first call. For example, a device
that one run at a time may take
([the tests' fakes](src/fakes/exclusive_device_executor.rs)): every handle
shares one flag, set at a run's first call and cleared at its `finish`.

```rust
pub struct FakeExclusiveDeviceExecutor {
    /// What computes its readouts; a test may change its capabilities.
    pub simulator: FakeSimulatorExecutor,
    /// Whether a run holds the device, shared by every handle on it.
    taken: Arc<AtomicBool>,
    /// The thread of the run that holds it, `None` while free.
    acquired_on: Option<ThreadId>,
}
```

Its `execute` takes the device at the run's first call:

```rust
if self.acquired_on.is_none() {
    if self.taken.swap(true, Ordering::Acquire) {
        return Poll::Ready(Err(ProtocolError::refused(
            Retry::Later,
            "the device is busy",
        )));
    }
    self.acquired_on = Some(thread::current().id());
}
```

A refusal at a run's first call leaves every shot as it was, so the
caller may retry the run.

## What is checked, and when

A composition checks or keeps each of the protocol's contracts at one of
three times:

- **When composed,** at `on`, before any part runs: the set at a join, an
  adapter's sets (L1) and required features ([Composing](#composing)). A
  run adds, at its start, that a fixed seed needs an executor that
  replays. A driver or adapter composition that a user's own part drives
  directly, without `on`, meets none of these checks: that part is
  responsible for them, and checks itself with the conformance kit (the
  `executor_protocol/conformance` crate).
- **On a checked call,** one holding a batch made with
  [`Batch::checked`](src/call/batch.rs), as it enters each part of an
  executor composition: a checked batch's instructions, one call at a
  time, the readout count and one status per shot. A call's shots within
  the limit is checked on every call, at the executor. A call with no
  checked batch is otherwise trusted.
- **On every run:** one output per shot, and an error once a shot's
  state may have changed below is a failure, which ends the run.

An error for a broken contract names it, as in
`(contract: one output per shot)`; an error a part raises for its own
fault keeps the part's message. [docs/checks.md](docs/checks.md) gives
each contract's rule, what breaking it does, where it runs and what it
costs. What a composition cannot check, such as a part keeping each
shot's state apart, is left to the part, which checks itself with the
conformance kit.

## Tests

Each module's tests sit beside it, in `src/<module>/tests.rs`, and run on
the fakes in [`src/fakes.rs`](src/fakes.rs), and the compositions' tests
also on those in [`src/composition/fakes.rs`](src/composition/fakes.rs).
