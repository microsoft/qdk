# The protocol's checks, and how a run ends

This page gives each contract a composition checks or keeps: its rule,
what breaking it does, where in a composition it runs, and what it costs.
It is for those who write a part or read this crate's code; the
[README](../README.md#what-is-checked-and-when) sums them up. Each
contract's heading is its name, as an error for its break gives it:
`(contract: one output per shot)`. The checks live in
[`protocol_contract`](../src/protocol_contract.rs), by when they run.

## Composition checks

Composing checks these at `on`, at each join, before any part runs
([`composition_time.rs`](../src/protocol_contract/composition_time.rs)).
It reports every unmet requirement it finds, join by join, top to bottom,
each naming the part that requires and the part that provides
([`UnmetRequirement`](../src/protocol_error.rs)). `through` alone checks
nothing: the compiler checks the set types, and what an adapter accepts
depends on the set below it.

A driver or adapter composition that a user's own part drives directly,
without `on`, meets none of these checks: that part is responsible for
them, and checks itself with the conformance kit (the
`executor_protocol/conformance` crate).

### The set at a join

The compiler checks that the parts' set types match. Composing then
checks that the set the part above sends fits the set the part below
accepts (`InstructionSet::fits`), statuses included. A misfit names the
part right below the join as the provider.

### An adapter's sets (L1)

What an adapter sends for all it accepts fits the set the part below
accepts ([`Adapter`](../src/adapter.rs)). Composing checks it at the
adapter's join, on all the adapter accepts, whatever the part above
sends. A user's adapter that delegates to adapters it holds hides them,
so it is checked as one adapter, on its own sets.

With L1 and L2, a set misfit at a join is a driver's misfit or a break of
L1, each reported once, at its join.

### Required features

The executor offers each feature the driver and each adapter require,
such as replay. Adapters pass every feature through, so each requirement
is checked against the executor, wherever the part that requires it sits,
and the unmet requirement names the executor.

A run with a fixed seed requires replay too, as only an executor that
replays gives the same outputs at every run. The seed is chosen per run,
so this is checked at the run's start
([`per_run.rs`](../src/protocol_contract/run_time/per_run.rs)), and the
unmet requirement names the run.

## An adapter on an executor

An adapter on an executor, used as an executor, offers the limit on shots
per call its adapter offers above its executor. Its name lists its parts'
names, top to bottom (`Relay >> SimulatorExecutor`), so an unmet
requirement naming it says which parts it holds.

Composing on it reaches its parts, as if they were composed one by one.
Composing on a boxed one, or on a borrowed one (`&mut`) such as the executor
a driver or an adapter receives as `below`, treats it as one executor, last
in the new composition.

## Protocol checks

They run on a call holding a checked batch
([`Batch::checked`](../src/call/batch.rs)), and on any call made while a
checked call is pending, as it enters each part of an executor
composition: each adapter, and the executor last
([`CallChecks`](../src/protocol_contract/run_time/call_checks.rs)). Only
a call's shots within the limit is checked on every call.

A call with no checked batch costs, at each part, a test of whether a
checked call is in progress and a look at each batch's mark. At the
executor last, it also costs a test of the limit, and, when the executor
has a limit, a sum of the call's batch lengths. When that sum exceeds the
limit, it also costs a comparison of each batch's shots with the first
batch's. When they differ, or the first batch alone is over the limit, it
costs a sort of the call's shots.

A checked batch is checked once at each join and once at the executor of
a composition made with `on`. Composing on a boxed or borrowed (`&mut`)
executor, or on the executor an adapter receives as `below` in its
`adapt`, adds one part, which checks the batch again, a cost only.

### A call's shots within the limit

An executor may take at most some shots per call
([`CallLimits`](../src/executor/capabilities.rs)); a composition never
splits a call to fit it. Each adapter keeps the limit of the executor
below by default; one that sends a call's shots in several calls below
offers its own ([`Adapter::offered_limits`](../src/adapter.rs)).

At the executor last, on every call, a guard refuses a call over the
executor's limit, counting each shot once however many batches hold it,
before the executor sees it
([`per_call.rs`](../src/protocol_contract/run_time/per_call.rs)). The
refusal is for good, names the part above that was to keep the limit (the
driver, or the adapter offering its own limit), and points to the
facilities' call-splitting adapter. A call within the executor's limit
passes, even over a lower limit an adapter above it offers. Every other
limit is the executor's to check ([`Executor::execute`](../src/executor.rs)).

### A checked batch's instructions

Each instruction of a checked batch is checked against the set the part
accepts (`InstructionSet::check`), before the call runs. An instruction
the set rejects is refused for good, naming the part.

### One call at a time

While a checked call is pending, another call is refused for good, naming
its receiver
([`pending_call.rs`](../src/protocol_contract/run_time/pending_call.rs)).
The pending call called again on replies holding less than before fails:
what they held is lost.

A part keeps one checked call at a time. A call made again is taken as the
pending one when it holds as many batches and as many shots over its
batches; only these counts are compared, the cheapest check on a call's
hot path. Another call with the pending one's counts is taken for it, and
what follows is unspecified, as for a `HashMap` whose key changed in it:
the part may go on answering the pending call, or panic, but nothing is
unsafe. An unchecked call is trusted to be called again unchanged.

### The readout count

Once a checked call is ready, its reply holds each batch's readouts: as
[`InstructionSet::check`](../src/instruction_set.rs) counts them for a
checked batch (by default, `readouts`), and as `InstructionSet::readouts`
does for the others
([`per_reply.rs`](../src/protocol_contract/run_time/per_reply.rs)). A
miscount fails the call, naming the part, before a caller reads another
shot's readouts as its own.

### One status per shot

When the set reports statuses, a checked call's reply holds one per shot
of each batch. A miscount fails the call, naming the part.

## Kept on every run

These are not checks a batch's mark turns on: the composition keeps them
on every run, as each shot's output depends on them.

### One output per shot

A driver giving another count of outputs than its run's shots fails the
run, which names the driver. The runner pairs each output with its shot,
so another count would pair them wrongly
([`terminal_composition.rs`](../src/composition/terminal_composition.rs)).

### An error once a shot's state may have changed below

Any error of a call once a shot's state may have changed below is a
failure, which ends the run: no caller retries what ran. It is kept as the
error leaves each adapter, which turns it into a failure
([`ProtocolError`](../src/protocol_error.rs)), not by a check.

## The end of a run

When a run ends, it ends the shots its calls reached and the driver did
not end, a pending call's included, through each adapter, top to bottom. A
run may list shots the executor's `execute` was not given (an adapter that
sends a call's shots in several calls below); the executor ignores a shot
it does not hold.

Then the run finishes each part, top to bottom, so an adapter may still
end below the shots it owes. A driver's or an adapter's own `finish` of
the executor it receives as `below` is therefore ignored. So is the
`finish` of a composition made on that executor (directly, boxed, or under
a user's adapter or executor): the composition holding the executor
finishes it.
