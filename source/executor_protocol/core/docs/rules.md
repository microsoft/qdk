# The protocol's rules

This page states each rule of the executor protocol: the situation it
governs and who keeps it, what it says, why it holds, what users rely on,
and what implementers are free to do. It is for those who write a part,
compose parts, or read this crate's code. The traits state each rule, and
this page links them. The composition crate's
`src/composition_checks.rs` checks the rules it can when parts are
composed, and the checks crate's `src/call_table.rs` and
`src/safety_checks.rs` check others while parts run.

The protocol's words, in short: a driver sends a run's calls, an adapter
translates each call into calls below, and an executor runs them. A call
is a list of batches; a batch is the same instructions on a set of
shots. A call starts with a `submit` under its id, which either answers
it or leaves it in flight; the caller then `collect`s it under that id
until it is ready. At each join, a composition runs the run-time checks
of the preset it was composed with (All, Safety or None) on the calls
into the part below; the All preset's call table checks the most.

The rules are grouped as a run meets them: parts fit when composed (FIT),
each call (CALL), the order between calls (ORDER), failures (FAIL),
adapters (ADAPT), and a run's shots (SHOT). Each rule is cited by
name and id, as in "the order law (ORDER-1)". A new rule takes the next
number in its group, or starts a group.

The table says who is responsible for each rule, when the protocol
checks it, and where it is checked: the composition's check, and the
conformance kit's check of it. It names the files of the crates built on
this one by their folder beside this crate's
(`checks/src/call_table.rs`). The protocol is responsible for a rule its
compositions enforce: implementers need do nothing for it. An
implementer is responsible for a rule the protocol does not check as
parts run ("Implementers' responsibilities", at the end). The column
names the conformance kit's rules for each, as the kit's reports name
them; "not checked" marks a rule no check sees.

A rule the protocol checks while parts run is checked by the run-time
checks, which a composition picks as one of three presets:

- **All** (the default): the checks of the checks crate's call table,
  for developing parts;
- **Safety**: the checks the table below lists for it, cheap enough for
  tuned production runs;
- **None**: no run-time check, for benches and for tested parts.

Below, "the composition" keeps such a rule under the presets that keep
it, as this table says; under the others, the part named keeps it
itself ("Implementers' responsibilities", at the end):

| Rule kept while parts run                               | All | Safety | None: kept by                                                                                                      |
| ------------------------------------------------------- | --- | ------ | ------------------------------------------------------------------------------------------------------------------ |
| A call's shots within the limit (CALL-1)                | yes | yes    | the executor, refusing a call over its limit                                                                       |
| A failed part fails every later call into it (FAIL-3)   | yes | yes    | the part that failed, failing every later call itself                                                              |
| An error once a shot's state may have changed (FAIL-2)  | yes | yes    | the adapter, making its own error a failure                                                                        |
| A failure below passes up (FAIL-4)                      | no  | no     | the adapter, failing each call it has not answered once a call below failed: not checked while parts run, kit only |
| A run with a fixed seed requires replay (FIT-4)         | yes | yes    | the caller, giving a fixed seed only to an executor that replays                                                   |
| Calls in flight: the limit and the ids (CALL-7)         | yes | no     | the caller, within the part's limit and ids                                                                        |
| A checked batch's instructions (CALL-2)                 | yes | no     | nobody: the mark has no effect, and an invalid instruction fails when it runs                                      |
| The readout count, one status per shot (CALL-4, CALL-5) | yes | no     | the part replying, with the counts its instruction set gives                                                       |
| A call writes its reply only when ready (CALL-7)        | yes | no     | the part, writing a reply only from the invocation that returns `Ready`                                            |

Safety keeps the four checks the table gives it, each a break that
would leave a wrong result with no error: a device given more shots than
it takes, a failed part called on a state its failure left unknown, a
refusal retried after a change below, a seeded run that does not repeat.
Other breaks that leave a wrong result with no error are not checked
under Safety: a miscounted reply (CALL-4, CALL-5), and an adapter
answering a call after a call below failed (FAIL-4). All adds the
checks that name a part breaking the protocol, which a tested part does
not. The checks at composition (FIT-1, FIT-2, FIT-4 at `on`), one output
per shot (CALL-6), a run's end (SHOT-1) and the run's failure given to
every later call of the run (FAIL-3, at the run's top) are kept by every
composition, whatever its preset.

| Id      | Rule                                                | Responsible                                                                                                                                 | When the protocol checks it                                                              | Checked in                                                                                                                                                                                                                                                  |
| ------- | --------------------------------------------------- | ------------------------------------------------------------------------------------------------------------------------------------------- | ---------------------------------------------------------------------------------------- | ----------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| FIT-1   | The set at a join                                   | Protocol                                                                                                                                    | at composition (`on`)                                                                    | `composition/src/composition_checks.rs`; kit: `FitIsAnInclusion`, `FitAgreesWithCheck`                                                                                                                                                                      |
| FIT-2   | An adapter accepts only what it can send below      | Protocol                                                                                                                                    | at composition (`on`)                                                                    | `composition/src/composition_checks.rs`                                                                                                                                                                                                                     |
| FIT-3   | What an adapter sends grows with what it receives   | Implementer: the adapter                                                                                                                    | —                                                                                        | kit: `SentSetGrowsWithReceivedSet`                                                                                                                                                                                                                          |
| FIT-4   | Required features                                   | Protocol                                                                                                                                    | at composition (`on`); at a run's start (All, Safety)                                    | `composition/src/composition_checks.rs`, at a run's start through `checks/src/call_table.rs` and `checks/src/safety_checks.rs`; kit: `RequiresMidShotReadoutsToContinueShots`                                                                               |
| FIT-5   | Declarations stay the same while composed           | Implementer: every part                                                                                                                     | —                                                                                        | kit: `KeepsItsAcceptedSetAndCapabilities`, `ValuesReadBackEqual`, `SetReadsBackFittingBothWays`                                                                                                                                                             |
| CALL-1  | A call's shots within the limit                     | Protocol, at the executor (All, Safety); Implementer: the executor (None)                                                                   | on every call (All, Safety)                                                              | `composition/src/call_within_limit.rs`, applied by `checks/src/safety_checks.rs`, `checks/src/call_table.rs` and, under None, `composition/src/run_failure_and_shot_limit.rs`; kit (None): `RefusesACallOverItsShotLimit`                                   |
| CALL-2  | A checked batch's instructions                      | Protocol, at each join                                                                                                                      | on a call holding a checked batch (All)                                                  | `checks/src/per_call.rs`                                                                                                                                                                                                                                    |
| CALL-3  | A reply's order                                     | Implementer: every part                                                                                                                     | —                                                                                        | kit: `LaysOutEachReplyInOrder`                                                                                                                                                                                                                              |
| CALL-4  | The readout count                                   | Protocol, at each join                                                                                                                      | on a call holding a checked batch (All)                                                  | `checks/src/per_reply.rs`; kit: `CheckAgreesWithReadouts`, `RepliesToEachCallInFull`                                                                                                                                                                        |
| CALL-5  | One status per shot                                 | Protocol, at each join                                                                                                                      | on a call holding a checked batch (All)                                                  | `checks/src/per_reply.rs`; kit: `RepliesToEachCallInFull`                                                                                                                                                                                                   |
| CALL-6  | One output per shot                                 | Implementer: the driver; Protocol: the count, in the runner                                                                                 | the count: on every run                                                                  | `composition/src/terminal_composition.rs`; kit: `GivesOneOutputPerShotInOrder`                                                                                                                                                                              |
| CALL-7  | Calls in flight                                     | Protocol: the limit and the ids, at each join; Implementer: the executor appends each reply whole, from the invocation that returns `Ready` | the limit and the ids, and a reply written before the call is ready: on every call (All) | `checks/src/call_table.rs`, `checks/src/per_reply.rs`; kit: `RepliesToEachCallInFull`, `RunsEachSubmittedCallOnce`                                                                                                                                          |
| CALL-8  | Wakes                                               | Implementer: the executor                                                                                                                   | —                                                                                        | kit: `WakesBeforeEachPending`                                                                                                                                                                                                                               |
| ORDER-1 | The order law                                       | Implementer: the executor                                                                                                                   | —                                                                                        | kit: `RunsCallsInFlightInOrderOfSubmit`                                                                                                                                                                                                                     |
| ORDER-2 | Grouping and interleaving                           | Implementer: the executor; an adapter that regroups                                                                                         | —                                                                                        | in part: kit: `RepliesAndSendsEachShotAlikeWhateverTheTimingBelow` (an adapter), `GivesEachShotWhatItGivesAlone` (an executor that replays)                                                                                                                 |
| ORDER-3 | Replay                                              | Implementer: the executor that offers it; Protocol: that it is offered                                                                      | that it is offered: at composition (FIT-4)                                               | `composition/src/composition_checks.rs` (offered); kit: `GivesEachShotWhatItGivesAlone`, `DrawsEachRunFromItsSeed`                                                                                                                                          |
| FAIL-1  | A refusal is safe to retry                          | Implementer: every part                                                                                                                     | —                                                                                        | kit: `RefusesWithoutChangingAnyShot`, `RefusesACallInFlightLeavingTheOthers`                                                                                                                                                                                |
| FAIL-2  | An error once a shot's state may have changed below | Protocol, at each adapter (All, Safety); Implementer: the adapter (None)                                                                    | on every call (All, Safety)                                                              | `checks/src/safety_checks.rs`, applied by it and `checks/src/call_table.rs`, counted by `composition/src/shot_state_change_tracking_executor.rs`; kit: `FailsACallOnceAShotsStateMayHaveChangedBelow`                                                       |
| FAIL-3  | A failed part fails every later call into it        | Protocol, at each join (All, Safety); Implementer: the part that failed (None)                                                              | on every call (All, Safety); at the run's top: every preset                              | `composition/src/run_failure.rs`, applied by `checks/src/safety_checks.rs`, `checks/src/call_table.rs` and, under None, `composition/src/run_failure_and_shot_limit.rs`; `composition/src/run_ending_executor.rs`; kit (None): `FailsEveryCallOnceItFailed` |
| FAIL-4  | A failure below passes up                           | Implementer: the adapter                                                                                                                    | —                                                                                        | kit: `PassesAFailureBelowUp`                                                                                                                                                                                                                                |
| ADAPT-1 | What an adapter sends below: fixed, and free        | Implementer: the adapter                                                                                                                    | —                                                                                        | kit: `RepliesAndSendsEachShotAlikeWhateverTheTimingBelow`                                                                                                                                                                                                   |
| ADAPT-2 | An adapter's calls below                            | Implementer: the adapter; Protocol: its calls below, at the join below                                                                      | its calls below: on every call (All)                                                     | `checks/src/call_table.rs` (below); kit: `CollectsBelowOnlyCallsItSubmitted`, `StartsNoMoreCallsBelowThanTheExecutorTakes`, `CarriesCheckedBatchesBelow`, `SendsOnlyShotsItGot`, `SeedsCallsBelowAlikeFromTheRunsSeed`                                      |
| SHOT-1  | Ends of shots, `finish`, and a run cut short        | Implementer: the driver, during a run; Protocol: at the run's end                                                                           | at the run's end, which ends the shots left                                              | `composition/src/run_ending_executor.rs`; kit: `ForgetsAPendingCallAtFinish`, `KeepsCallsInFlightAcrossEndShots`, `EndsShotsOfAPendingCallOnlyAtTheRunsEnd`, `EndsBelowOnlyReachedShots`                                                                    |
| SHOT-2  | Each shot's state is its own                        | Implementer: the executor                                                                                                                   | —                                                                                        | kit: `ContinuesEachShotAcrossCalls`, `ChangesNoShotOutsideItsBatches`, `StartsEachShotAfresh`, `RunsAsNewAfterAFailedRun`                                                                                                                                   |
| SHOT-3  | A run's shots and its seed                          | Implementer: every part; Protocol: the shots, when a `ShotSet` is made                                                                      | the shots: when a `ShotSet` is made                                                      | [`shot_set.rs`][shot_set]; kit: `SendsOnlyItsShots`, `GivesOneOutputPerShotInOrder`, `SendsOnlyShotsItGot`, `SeedsCallsBelowAlikeFromTheRunsSeed`, `DrawsEachRunFromItsSeed`                                                                                |

## Fit: joining parts

What parts agree on when joined, and keep while joined.

### FIT-1. The set at a join

Parts are written apart, each with its instruction set: the instructions
it sends or accepts, and the statuses it reports. The compiler checks that
both sides of a join have the same set type, but two values of one type
may differ: two devices' native sets, read at run time from their
descriptions. The part above could then send an instruction the part below
cannot run, and fail a call midway through a run. A sent set fits a
received one when the receiver accepts every instruction the sender may
send, and reports every status the sender reads. This rule has each join's
fit checked before any part runs. The composition keeps it, at `on`.

**Rule** (the composition crate's `src/composition_checks.rs`;
[`InstructionSet::fits`][instruction_set]). Composing with
`on` checks, at each join and before any part runs, that the instruction
set the part above sends fits the set the part below accepts, statuses
included. A fit
is an inclusion. A misfit names the part right below the join as the
provider.

Composing reports every unmet requirement it finds, of this rule, FIT-2
and FIT-4, each naming the part that requires and the part that
provides.

**Why.** Found when composing, a misfit costs nothing at run time, and its
error names both parts.

**What users rely on.** A composition made with `on` holds only parts
that accept what they are sent. However the parts are grouped, the same
checks run (Composing parts, below).

Two instruction sets of one type fit by default only when they are equal
(`==`). A
set's name only identifies it in errors: two devices whose sets were read
at run time under one name, with different contents, do not fit. Two sets
that are not equal fit only where the set defines its own `fits` and that
fit accepts them.

**Freedoms.** An instruction set decides what fits. It may define its own `fits` that
accepts more than equal sets, as long as the fit stays an inclusion: a
set fits itself; when A fits B and B fits C, A fits C; and a set that A
fits passes each instruction A's `check` passes, with the same readouts
(a set listing statuses, a set numbering its instructions). No check
sees these two properties: the set's own tests keep them.

### FIT-2. An adapter accepts only what it can send below

An adapter translates each call it receives into calls below, so what it
can accept depends on the instruction set below: a translation into three physical
qubits per logical one accepts no more logical qubits than a third of
those below. An adapter that accepted more would take a call it cannot
send on, and fail it midway through a run. This rule makes all an adapter
accepts something it can send below. The adapter declares what it accepts
(`accepted_set`); the composition checks it, at `on`.

**Rule** ([`Adapter::accepted_set`][adapter]; the composition crate's
`src/composition_checks.rs`). For every instruction set the part below accepts, what the adapter
sends, for all it accepts, fits that set. Composing with `on` checks it at
the adapter's join, on all the adapter accepts, whatever the part above
sends.

**Why.** Found when composing, such an adapter costs nothing at run time,
and its error names it and the part below it.

**What users rely on.** Each adapter of a composition made with `on` can
send on every call it accepts.

**Freedoms.** An adapter decides what it accepts, given the instruction set below.

### FIT-3. What an adapter sends grows with what it receives

Composing checks an adapter on all it accepts (FIT-2), not on what the
part above sends. The part above may send a smaller instruction set, one that fits
what the adapter accepts, and the adapter declares what it sends for that
set too (`sent_set`). Without this rule, what it sends for the smaller set
could hold an instruction the part below cannot run, and a call would fail
at run time. This rule carries FIT-2's check over to every set that fits
what the adapter accepts. The adapter keeps it; the conformance kit checks
it.

**Rule** ([`Adapter::sent_set`][adapter]). If an instruction set `x` fits a set `y`,
what the adapter sends for `x` fits what it sends for `y`. It holds over
every pair of sets, so no composition checks it: the adapter keeps it.

**Why.** With it, composing checks each adapter once, and a group of parts
meets the checks of its parts: grouping changes no check.

**What users rely on.** Whatever the part above sends, if it fits what
the adapter accepts, the adapter sends it on in an instruction set that fits below.

**Freedoms.** An adapter decides what it sends for each instruction set it receives.

### FIT-4. Required features

Some parts rely on a feature, a guarantee an executor may give beyond
running instructions. A debugger reruns one shot alone and expects the
full run's readouts (replay, ORDER-3). A program with classical feedback
reads a qubit, then sends the shot's next instructions in a later call
(mid-shot readouts). Over an executor that lacks the feature, such a part
would run and give wrong results, with no error: the debugger, on a
device, would see another result than the full run's. This rule has each
requirement met before any call is made. Every composition checks it at
`on`; the All and Safety presets also check it at a run's start.

**Rule** (the composition crate's `src/composition_checks.rs`;
[`Features`][features]). The executor offers each
feature (replay, mid-shot readouts) that the driver and each adapter
require. Composing with `on` checks it, at each join, before any part
runs. Adapters keep every feature below when their stated preconditions
hold (replay, ORDER-3), so each requirement is checked against the
executor, and an unmet one names it. A part that continues a shot across
calls requires mid-shot readouts, and says so. A run with a fixed seed
requires replay, checked at the run's start under the All and Safety
presets, and an unmet requirement names the run.

**Why.** Found when composing, the gap costs nothing at run time. A run's
seed is chosen per run, so its requirement is checked when the run starts.

**What users rely on.** Each part of a composition made with `on` runs
over an executor with every feature it requires, and, under the All and
Safety presets, a run with a fixed seed over one that replays.

**Freedoms.** A part requires only the features it relies on. An
executor offers only the features it keeps (replay, ORDER-3).

### FIT-5. Declarations stay the same while composed

The composition reads some declarations ahead of the calls (an executor's
capabilities, an adapter's name and accepted instruction set) when composed, and
others at each call or error. A
declaration changed afterwards would void a check already made: an
executor that lowered its limit on a call's shots would get calls over it.
Parts may also run in another process, their sets and values written in a
serde format. This rule keeps what was checked true while a composition
holds the parts. Each part keeps it; the conformance kit checks an
executor's declarations and a set's values read back.

**Rule** ([`Executor`][executor]; [`Adapter`][adapter];
[`InstructionSet`][instruction_set]). What a part declares (its instruction sets, its
name, the features it requires, its capabilities or offered limits) stays
the same while a composition holds it. Another declaration needs another
composition. Sent to another process, an instruction, a readout or a
status reads back as written, and a set reads back as one that fits the
set written, and that the set written fits. Sets that number their
instructions fit only when each number keeps its meaning.

**Why.** A part in another process judges a join's fit on the instruction set it read
back.

**What users rely on.** What `on` checked holds at every call of every
run of that composition, across processes included.

**Freedoms.** A part may compute its declarations when it is made (from a
device's description, from a configuration). An instruction set may be written in any
serde format.

## Call: one call

How a call and its reply are checked and laid out, and how calls are
named and woken.

### CALL-1. A call's shots within the limit

A quantum computer reached through a cloud service takes at most a set
number of shots in one job. A driver writes its calls without knowing
which executor runs them, and may send more. Each executor would then
check every call itself, or run a call it cannot take. This rule has the
composition refuse such a call before the executor sees it. The
composition keeps it, at the executor, on every call, under the All and
Safety presets; under None, the executor refuses it itself.

**Rule** (the composition crate's `src/call_within_limit.rs`;
[`CallLimits`][capabilities]). An executor may
take at most some shots per call. Under the All and Safety presets, on
every call, the composition refuses a call over the executor's limit
before the executor sees it, counting each shot once however many batches
hold it. The refusal is for good, as the caller's fault: it names the part
above that was to keep the limit, as composed, and points to the
facilities' call-splitting adapter. Under None, the executor's own
refusal names the executor; the composition crate's
`RunFailureAndShotLimit` gives it the same check. A composition never
splits a call itself.

**Why.** The check costs a sum of the call's batch lengths, and a sort of
its shots only for a call over the limit by that sum whose batches differ,
so it runs on every call.

**What users rely on.** Under the All and Safety presets, no executor of a
composition receives a call over its limit on shots. A call within the
executor's limit passes, even over a lower limit an adapter above it
offers.

**Freedoms.** An executor states its limit, or none, in its
[`Capabilities`][capabilities]. An adapter that sends a call's shots in
several calls below offers its own (`offered_limits`); every other
adapter keeps the limit below.

### CALL-2. A checked batch's instructions

An instruction may hold a value its instruction set bounds, such as a qubit index past
the device's qubits: the sets at a join fit (FIT-1), and still one
instruction is invalid. Found only when it runs, it may fail its call
after other instructions changed shots. A caller marks a batch with
`Batch::checked`, as while developing a part, to have each join check the
batch's instructions before the part below sees the call. The composition
keeps it, at each join, under the All preset.

**Rule** (the checks crate's `src/per_call.rs`;
[`Batch::checked`][batch]). Each instruction of a
batch made with `Batch::checked` is checked against the instruction set the part
accepts (`InstructionSet::check`), before the part sees the call. An
instruction the set rejects is refused for good, naming the part.

**Why.** Found before the call runs, an invalid instruction leaves no
effect, and the error names the part that cannot run it. The check costs a
pass over the instructions at each part, so a caller turns it on per
batch.

**What users rely on.** Under the All preset, in a call holding a checked
batch, each instruction of its checked batches is valid for the part that
runs it. A call with no checked batch trusts its parts.

**Freedoms.** An instruction set decides which instructions are valid
(`InstructionSet::check`). A caller decides which batches are checked:
while developing or validating a part, and not for runs of tested parts.

### CALL-3. A reply's order

A call carries many shots in several batches, and its reply is one flat
list of readouts, and one of statuses. The caller cuts the reply into
batches, shots and instructions by position. A part that wrote another
order would give a readout to the wrong shot, with no error. This rule
fixes the order, so each position says whose readout it is. Each part
keeps it: no composition can see the order.

**Rule** ([`Replies`][replies]; [`Executor::submit`][executor]). A shot
runs its batches and instructions in order. A reply holds its readouts
batch by batch, then shot by shot, then instruction by instruction, and
its statuses batch by batch, then shot by shot.

**Why.** A flat list lets a run reuse one store across its calls, rather
than allocate a reply per call ([`Replies`][replies]).

**What users rely on.** Each readout and status of a reply belongs where
its position says: its batch, its shot and, for a readout, its
instruction.

**Freedoms.** An executor runs different shots in any order, in parallel
included (ORDER-1), and writes their readouts in their places.

### CALL-4. The readout count

The caller cuts a reply into shots by position (a reply's order, CALL-3),
so it relies on each instruction giving as many readouts as its instruction set says:
a measurement gives one, a gate none. A readout too many or too few moves
every later readout onto another shot, with no error. This rule has each
join count the reply once the call is ready. The composition keeps it, at
each join, on a call holding a checked batch, under the All preset.

**Rule** (the checks crate's `src/per_reply.rs`;
[`InstructionSet::readouts`][instruction_set]). Once a call
holding a checked batch is ready, its reply holds the readouts its batches
give: as `InstructionSet::check` counts them for a checked batch (by
default, `readouts`), and as `readouts` does for the others. A miscount
fails the call, naming the part. The count relies on each instruction set's `check`
and `readouts` agreeing on an instruction, and on a call's readout and
shot totals fitting in `usize`.

**Why.** A check where the fault happens names the part at fault. It costs
a pass over the instructions, so it runs only on a call holding a checked
batch.

**What users rely on.** Under the All preset, a call holding a checked
batch replies with as many readouts as its batches give, or fails naming
the part at fault.
Counts cannot show a readout given to the wrong shot: that is the
reply's order (CALL-3).

**Freedoms.** An instruction set decides how many readouts each instruction gives. The
set holds the count, rather than the instruction, so that an instruction
may be a bare name or number that only the set gives its meaning. A
[Qodec](https://github.com/microsoft/qdk-ec/blob/main/qodec/docs/representations/yaml.md#circuit-sources)
call is such: it names an instruction by its mnemonic, and that
instruction's declaration in the instruction set fixes what the call
appends to the readout record, its observe outcomes and then its flags. An
instruction built with its count, bound from its declaration, has
`readouts` return it.

### CALL-5. One status per shot

An instruction set may report a status per shot, beside its readouts: what readouts
cannot carry, such as a shot rejected as a whole. Statuses, as
readouts, are cut into shots by count: one too many or too few moves every
later status onto another shot, with no error. This rule has each join
count a reply's statuses. The composition keeps it, at each join, on a
call holding a checked batch, under the All preset.

**Rule** (the checks crate's `src/per_reply.rs`;
[`ShotStatus`][shot_status]). When the instruction set reports
statuses, a reply to a call holding a checked batch holds one per shot of
each batch. A miscount fails the call, naming the part.

**What users rely on.** Under the All preset, a call holding a checked
batch replies with one status per shot of each batch, or fails naming the
part at fault.

**Freedoms.** An instruction set decides whether its shots carry a status (a set whose
status is `()` reports none), and what each status means.

### CALL-6. One output per shot

A run ends with the driver's outputs, one per shot: what the driver
derives from the shot's readouts, such as a sampled bit string. The runner
pairs each output with its shot by position, so another count would pair
them wrongly. This rule fixes one output per shot, in the order of the
run's shots. The driver keeps it; the runner checks the count, and no
check sees the order.

**Rule** (the composition crate's `src/terminal_composition.rs`;
[`Driver::drive`][driver]). On every run, a driver that
gives another count of outputs than the run's shots fails the run, which
names the driver. A driver gives its outputs in the order of the run's
shots, each derived from its own shot (a run's shots and its seed,
SHOT-3); the composition checks the count, not the order.

**Why.** The check compares two lengths, so it runs on every run.

**What users rely on.** Every successful run gives one output per shot,
paired with its shot.

**Freedoms.** A driver decides what an output is, and how it derives it
from its shot's readouts.

### CALL-7. Calls in flight

A device that queues jobs, or an error-correction adapter whose decoder
answers late, can take a call while earlier ones are in flight. Its
caller then holds several calls in flight, submits each once, and
collects each until it is ready. The part must know which call a collect
is for: without an id, a reply could go to the wrong call, and its
readouts land on the wrong shots. This rule names each call by an id,
bounds the calls in flight, and says which invocation writes the reply.
Under the All preset, each join's call table checks the ids and the
bound; under the others, the caller keeps them. The executor appends
each reply whole, from the invocation that returns `Ready`.

**Rule** (the checks crate's `src/call_table.rs`;
[`Executor::submit`][executor], "The rules a call keeps";
[`CallId`][call_id]). Calls are named, and bounded. A call is in flight
from a submit that returned `Pending` until the invocation that returns
`Ready`. A caller has at most `max_calls_in_flight` calls in flight, each
under its own id, and collects only ids in flight. A caller that never
overlaps calls passes `CallId::default()`.

- **Taking an id.** A submit that returns `Pending` takes its id. A call
  with no batch is allowed: it changes no shot and replies empty.
- **Freeing it.** The id is free again once an invocation under it
  returns `Ready`, with a reply or an error, or once `finish` forgets the
  call.
- **A panic.** A panic during a call frees no id: it fails the run. The
  caller then only ends its shots and calls `finish`, which every part
  still accepts (SHOT-1). A panic is not an error to recover from, as in
  Rust generally.
- **The reply.** An invocation that returns `Pending` writes nothing to
  `replies`; the one that returns `Ready(Ok(()))` appends the call's
  whole reply.

Under the All preset, on every call, the composition checks:

- **The limit.** A submit while the part's calls in flight are at its
  limit is refused as the caller's fault (`Retry::Never`), naming the
  part that received it; its message gives the limit. The calls in
  flight stay in flight.
- **The ids.** A submit under an id in flight, and a collect of an id not
  in flight, are refused as the caller's fault (`Retry::Never`), naming
  the part.
- **The reply.** A submit or collect that returns `Pending` having
  appended to or removed from `replies` fails the call, naming the part.
  An entry overwritten in place is not checked, since an instruction
  set's readouts and statuses need not be comparable. The part ran, so
  its join keeps that failure (a failed part fails every later call into
  it, FAIL-3). A part that forwards its caller's calls below unchanged
  relies on this check at the join below it, rather than checking the
  reply itself.

**Why.** The limit is what the part below can hold. A reply written by
the invocation that returns `Ready` lets the caller collect into any
`replies` it likes, and lets each join count the reply where it lands.

**What users rely on.** A call is submitted once: the call is borrowed
only for its submit, and on `Pending` the executor keeps what it needs of
it, so a collect copies and resends nothing. Through a composition with
the All preset, a submit beyond the limit is refused before it reaches
the part that received it; under Safety and None, each caller keeps
within the limit. A driver that keeps one call at a time needs no
change.

**Freedoms.** An executor states its limit in its
[`Capabilities`][capabilities]. An adapter offers its own through
`offered_limits`: by default the shot limit below and one call in flight;
more when it keeps the state of each call by its id. For more throughput,
a caller may also put more shots in one call, or run several compositions,
each with its own executor.

### CALL-8. Wakes

A caller waits on a call in flight as an async runtime waits on a
future: the executor wakes the waker passed in the call's `Context` once
the call can move on. A lost wake leaves the call asleep for ever. A
wake is lost when the reply arrives just before the executor keeps the
waker, or, with several calls in flight each awaited by its own task,
when it goes to another call's waker. This rule says when the executor
keeps the waker, and which one it wakes. The executor keeps it; the
conformance kit checks it.

**Rule** ([`Executor::submit`][executor], "Making a call"). On `Pending`,
the executor has kept the context's waker before its last look for the
reply, so a reply arriving in between still wakes the caller. A call's
wake goes to the waker of that call's latest submit or collect, as
`Future::poll` wakes the latest for one future.

**What users rely on.** Each call in flight is woken when it can move
on, so a caller need not poll in a loop. After a failure, the run need
not wake the other calls in flight (a failed part fails every later call
into it, FAIL-3).

**Freedoms.** Any wake mechanism that keeps the rule. A call waiting on
something outside the run may be woken by what it waits on, such as a
decoder's answer.

## Order: between calls

What a shot's readouts depend on, however its calls overlap, are
grouped or are rerun.

### ORDER-1. The order law

A shot may be continued across calls (mid-shot readouts, SHOT-2), and a
caller may make a call before its earlier calls have replied (calls in
flight, CALL-7). Several calls in flight may then hold instructions for
the same shot. This rule says in which order the executor runs them: in
the order the calls were submitted. So a call
sees on each shot what the calls made before it left there, without
waiting for their replies. When the replies arrive is left free.

**Rule** ([`Executor::submit`][executor]). Each shot's result is as if
the calls in flight ran one after another, in the order of their
submits. Replies may complete in any order.

A shot's result is what its calls do to it: its state, and so its
readouts and statuses. A call's reply hands back its shots' readouts and
statuses once the call is ready. The law fixes the results, not when the
replies come.

Calls on different shots never change each other's shots, so the law
cannot show there: they may run in any order, in parallel included. For
instance, two calls on shot 3:

```mermaid
sequenceDiagram
    participant D as Driver
    participant E as Executor
    Note over D: empties replies A and replies B, its own
    D->>E: submit(id 0, call A: X q0, M q1 on shots 1 to 8, replies A)
    E-->>D: Pending, keeping call A's waker
    D->>E: submit(id 1, call B: M q0 on shot 3, replies B)
    E-->>D: Pending, keeping call B's waker
    Note over E: shot 3 runs A's X q0, M q1, then B's M q0, reading 1
    E--)D: wakes call B's waker
    D->>E: collect(id 1, replies B)
    Note over E: appends shot 3's readout, 1, to replies B
    E-->>D: Ready, replies B holding B's reply
    Note over E: A's other shots end
    E--)D: wakes call A's waker
    D->>E: collect(id 0, replies A)
    Note over E: appends shots 1 to 8's M q1 readouts, in shot order
    E-->>D: Ready, replies A holding A's reply
```

B's reply comes first, while A still runs on its other shots. Shot 3
still reads 1: B ran on it after A, whose submit came first.
Without the law, the executor could run B's `M q0` on shot 3 before A's
`X q0`, and B would read 0.

The executor keeps the law, and so does an adapter, an executor to the
part above. One that runs calls in the order they arrive keeps it with
no extra work. One that reorders calls, or runs them in parallel, keeps
the calls on each shared shot in their order. The order is that of the
submits, never the ids': an id names a call, not its place.

Each call in flight has its own replies, which the driver owns and
empties before the call. The executor writes to them only in the
invocation that returns `Ready` (CALL-7): once a call's reply is ready
below, it wakes that call's waker (wakes, CALL-8), the driver collects
the call, and the executor appends the reply in the reply's order
(CALL-3) and returns `Ready`. So the driver waits for the wake instead
of polling. A collect before its wake is allowed, as a spurious poll of
a future is: it gets `Pending` again until its reply is ready.

A failure ends the law: the part that failed fails each later call
into it, whatever its order (a failed part fails every later call into
it, [FAIL-3](#fail-3-a-failed-part-fails-every-later-call-into-it)).
Short of a failure, the law has two exceptions:

- **A refusal or a mismatch** may leave an adapter as a failure, because
  of a change below during another call (an error once a shot's state
  may have changed below, FAIL-2).
- **Timing may change a shot's state**, and so the value of a readout
  that depends on it: a device's idle noise flips a qubit that waits too
  long. An executor that offers replay has no such readout: only one
  whose readouts do not depend on timing, such as a seeded simulator, can
  offer it, and a real device cannot. A part that needs replay (a
  debugger) is refused on a device when composed, naming both parts; under
  the All and Safety presets, a run with a fixed seed is refused at its
  start (required features, FIT-4). A part that acts on such a readout (a
  correction, a rejected shot) may then send other instructions, fail, or
  give another status.

The law compares runs of the same parts in the same setup, in which each
wait on something outside the run (a decoder, a clock) ends at the same
point; ending at the same wall-clock time is not enough.

**Why.** A driver reasons about a shot's calls as a sequence: its second
call sees what its first left. The law keeps that reasoning valid while
calls overlap, so a round known during another call can run without
waiting out that call. A failure cannot keep the law: a broken device may
have left any pending call's shots in any state, so FAIL-3 ends it.

**What users rely on.** Each shot's readouts and statuses are those of the
calls run one after another, but for a failure (FAIL-3) and the
exceptions. The first exception decides only whether a call replies, and
with which error. The second changes a shot's state, its readouts that
depend on timing, and what parts do with them.

**Freedoms.** An executor completes replies in any order, and runs
different shots in any order, in parallel included, within the grouping
and interleaving rule (ORDER-2).

### ORDER-2. Grouping and interleaving

The same instructions can reach an executor in different shapes:

- **Grouping** is how a shot's instructions are cut into calls: all in
  one call, split over several calls, or sharing a call with other
  shots' instructions.
- **Interleaving** is the order in which calls on different shots, and a
  shot's independent instructions, reach the executor.

An adapter may change both below it, for instance by merging calls,
splitting one, or sending independent instructions earlier. Without this
rule, an executor could answer by shape: accept an instruction only beside
a companion, or answer by a call's index or count. A merged call would
then get another answer than its calls one after another. The rule says
the executor's answer does not depend on the shape. The executor keeps it,
and so does an adapter as it regroups below; the conformance kit checks
it in part.

For instance, one shot's program `H q0`, `M q0`, `X q1`, `M q1`, with
readouts r0 and r1, grouped three ways:

```mermaid
sequenceDiagram
    participant A as Adapter
    participant E as Executor
    alt one call
        A->>E: shot 1: H q0, M q0, X q1, M q1
        E-->>A: shot 1 reads r0, r1
    else split over two calls (needs mid-shot readouts)
        A->>E: shot 1: H q0, M q0
        E-->>A: shot 1 reads r0
        A->>E: shot 1: X q1, M q1
        E-->>A: shot 1 reads r1
    else sharing a call with shot 2
        A->>E: shot 1: H q0, M q0, X q1, M q1, and shot 2: the same
        E-->>A: shot 1 reads r0, r1, and shot 2 its own
    end
```

And interleaved three ways, two shots of two calls each (which needs
mid-shot readouts), `X q1` being independent of `H q0` and `M q0`:

```mermaid
sequenceDiagram
    participant A as Adapter
    participant E as Executor
    alt shot by shot
        A->>E: shot 1: H q0, M q0
        A->>E: shot 1: X q1, M q1
        A->>E: shot 2: H q0, M q0
        A->>E: shot 2: X q1, M q1
    else shots interleaved
        A->>E: shot 1: H q0, M q0
        A->>E: shot 2: H q0, M q0
        A->>E: shot 1: X q1, M q1
        A->>E: shot 2: X q1, M q1
    else independent instructions sent earlier
        A->>E: shot 1: X q1, H q0, M q0
        A->>E: shot 1: M q1
        A->>E: shot 2: X q1, H q0, M q0
        A->>E: shot 2: M q1
    end
```

In every case each shot reads r0 at `M q0` and r1 at `M q1`: the same
values with replay; without it, the same distribution, but for a readout
that depends on timing.

**Rule** ([`Executor::submit`][executor]). Every executor keeps it, for
the groupings its features allow: without mid-shot readouts, it need not
continue a shot across calls.

- A limit on the call as sent may refuse a larger grouping: the limit on a
  call's shots, which the executor declares and the composition checks
  under All and Safety (CALL-1), or one of the executor's own limits
  (instructions, qubits, memory), which it does not declare and keeps by a
  refusal for good (FAIL-1).
- Otherwise, all else equal (the same setup, the executor equally busy,
  and each wait on something outside the run ending at the same point),
  sharing a call with other instructions, or moving into an earlier call,
  never turns a refusal, a mismatch or a failure into a success.
- Grouping and interleaving keep the order of dependent instructions,
  each shot's observable state, each readout at its program position, and
  what each status means, but for the order law's exceptions.
- With replay, readouts stay the same. Without it, all else equal, they
  agree in distribution, a readout that depends on timing excepted.

A wait on something outside the run may split a call's instructions into
several calls below, so a limit on a call's instructions may refuse the
call whole and take it split, as the first item allows.

**Why.** The order law holds only if the part below answers a regrouped
call as it answers the calls one after another. An adapter that merges or
splits calls relies on it.

**What users rely on.** Over a conforming executor, an adapter's
regrouping changes no dependent order, no readout position and no
status's meaning, and never turns an error into a success by grouping
more.

**Freedoms.** An executor may draw in the order it runs a shot's
independent instructions, as the QDK's sparse and stabilizer simulators
do: it keeps the rule. Over such an executor, reordering those
instructions may change the readouts, so an adapter that reorders them
keeps replay only over the executors its stated precondition allows
(replay, ORDER-3).

### ORDER-3. Replay

A debugger reruns one shot alone and must see the readouts the full run
gave, so that a fault seen once can be examined again. Without replay, the
rerun may draw other readouts, and the debugger would show readouts the
full run never gave. Replay is a feature an executor may offer (FIT-4): a
shot's readouts depend only on the setup (a calibration, for instance),
the seed, the shot's id and its program, not on the shots beside it or on
timing. A seeded simulator can offer it; a real device cannot. The
executor that offers it keeps it; the composition checks, when composed,
that it is offered where required, and, under All and Safety, at a run's
start, that a fixed seed is replayed.

**Rule** ([`Features::replay`][features]). A fresh shot rerun with the
same setup, id, seed and program gives the same readouts, each at its
program position, and statuses that mean the same, rerun alone included.
It holds across every schedule the order law permits, given each part's
stated preconditions. Callers need not reproduce its polls or sends. An
executor may draw from the seed and the shot's id, for instance with
[`Seed::shot`][seed].

**Why.** A merging adapter sends independent steps below in an order that
follows when calls arrive; over an executor whose readouts follow that
order, replay would break silently. In a Bell pair, whichever qubit is
measured first draws the bit both share.

**What users rely on.** When each stated precondition holds, a composition
that offers replay gives the same readouts whatever the timing, the calls
in flight, or the shots beside a shot. A run with a fixed seed requires
replay, checked at the run's start under the All and Safety presets
(required features, FIT-4), so
its readouts are reproducible under the same preconditions. Under None,
the caller gives a fixed seed only to a composition that replays.

**Freedoms.** An adapter keeps every feature below; the composition copies
them through. A reordering adapter states its precondition on replay, and
the composer keeps it: the composition cannot check it.

## Fail: failures

What an error tells its caller.

### FAIL-1. A refusal is safe to retry

A part may decline a call: a busy device refuses it, to retry later, and a
device whose calibration lapsed answers a mismatch, as its setup cannot
serve the call. A caller may retry such a call. A retry after a lasting
effect would apply it twice: a shot would get the call's rotation twice.
This rule makes a refusal or a mismatch promise that the call left no
lasting effect. Each part keeps it for its own state; the conformance kit
checks it.

**Rule** ([`Executor::submit`][executor], "Errors"). A refusal or a
mismatch, from the submit or from a collect, means the call left no
lasting effect on its shots; what other calls did stays. An adapter
returns a refusal or a mismatch itself only while none of its calls
below may have left a lasting effect and none is in flight. A call beyond one of the executor's own limits is refused for
good, as the caller's fault (`Retry::Never`), naming the limit.

**What users rely on.** A refusal that reaches a caller left no lasting
effect, so a retry never repeats a change to a shot. The retry kind says
whether an unchanged retry can help. After any error, `replies` may hold
part of the reply: the caller clears them before calling again.

**Freedoms.** An executor keeps the promise for its own state. An adapter
([`Adapter::submit`][adapter], "Errors") passes on a failure below (a
failure below passes up, FAIL-4). A refusal or a mismatch below left no
lasting effect, so the adapter may pass it on or recover from it: an
adapter that merges calls may run each call of a refused merged call
alone.

### FAIL-2. An error once a shot's state may have changed below

An adapter sends each call it receives as one or more calls below. The
first may reply, changing shots, before the next is refused. A refusal
promises no lasting effect (FAIL-1), which the adapter can no longer keep:
passed up, it would let the caller retry and repeat the change. A failure,
by contrast, ends the run. This rule turns such an error into a failure as
it leaves the adapter. The composition keeps it, at each adapter, under
the All and Safety presets; under None, the adapter keeps it itself.

**Rule** (the checks crate's `src/safety_checks.rs`; the composition
crate's `src/shot_state_change_tracking_executor.rs`). Once a shot's
state may have changed below since a call's submit, the composition
(under the All and Safety presets) makes that call's error a failure as
it leaves the adapter. A change below is:

- a call below that replied or failed during the adapter's submit or
  collect;
- shots below ended during the adapter's submit or collect;
- a call below that the adapter's `end_shots` left in flight, once it
  completes during the adapter's collect.

With calls in flight, a change during another call counts too. Shots
ended outside the adapter's submit and collect, and the adapter's own
`end_shots`, do not count. A submit beyond the limit on calls in flight
never reaches the part, so its refusal stays as it is (calls in flight,
CALL-7).

**Why.** The composition does not track which shots a change touched, so
it treats every call in flight as touched: the checks crate's
`src/safety_checks/tests.rs` shows a change during another call.

**What users rely on.** A refusal or a mismatch that leaves an adapter
came before any change below, so a retry is safe. With calls in flight,
the run may lose a retry: a failure may stand for a refusal.

**Under None.** The composition counts no change, so the adapter keeps
the rule itself: once a call below may have changed a shot since a
call's submit, it returns that call's error as a failure. The
conformance kit checks it
(`FailsACallOnceAShotsStateMayHaveChangedBelow`): it composes the adapter
with None and refuses a call below sent after another, holding a shot of
the same call, replied.

**Freedoms.** Under the All and Safety presets, an adapter need not count
its own changes below: the composition counts them for it. Under None, an
adapter that knows which call each change below belongs to may keep the
refusal of a call that no change touched, since that refusal still
promises no lasting effect (FAIL-1): for instance, an adapter that merges
calls, when only another call's part of a merged call replied below.

### FAIL-3. A failed part fails every later call into it

A failure ends the run ([`ProtocolError::ends_the_run`][protocol_error]):
the part that failed may have run part of a call, so its shots' state is
unknown. Its calls still in flight, and any call made later, would run on
that state and give readouts that look valid. This rule keeps every later
call off it.

**Rule** ([`Executor::submit`][executor], "Errors"). Once a part failed,
every later submit or collect into it fails with that failure, until its
`finish`. Each call still in flight fails at its next collect, whatever
its order (the order law, ORDER-1, ends there). The run need not wake
those calls: the caller collects each, or drops it. A call the part
already answered keeps its reply. Under the All and Safety presets, the
composition keeps the failure at the join into the part that failed, so
that part gets no other call until its `finish`; under None, the part
that failed fails every later call itself. At the run's top, every
preset keeps the run's failure for every later call of the run.

**Why.** A broken device may have left any call's shots in any state. A
later call on them would give wrong readouts with no error.

**What users rely on.** After a failure, no call reaches the part that
failed until its `finish`. Under the All and Safety presets, the
composition stops each one at the join (the checks crate's
`src/safety_checks/tests.rs`): a new call, and the part's other call
still in flight, collected, each get the failure without reaching the
part.

**Under None.** The part keeps the rule itself, for instance with the
composition crate's `RunFailureAndShotLimit`. The conformance kit checks
it (`FailsEveryCallOnceItFailed`): it composes the part with None, fails
a call, and calls it again.

**Freedoms.** Under the All and Safety presets, a part need not keep its
own failure: the composition keeps it.

### FAIL-4. A failure below passes up

An adapter sends each call it receives as one or more calls below. When
one of them fails, the part below fails every later call (FAIL-3), but the
adapter stands between it and the driver: it could still answer its own
calls, from replies it got below before the failure or from its own
state. Such an answer would hide the failure, and the driver would go on
with readouts of a broken run. This rule makes the failure reach the
caller.

**Rule** ([`Adapter::submit`][adapter], "Errors"). Once a call below an
adapter fails with an error that ends the run, the adapter fails each of
its calls not yet answered, and so, by FAIL-3, every later one until its
`finish`. A call answered below before the failure, but not yet answered
by the adapter, fails too. A call below the adapter sends from its
`end_shots` has no caller of its own: its failure fails the adapter's
next call. A refusal or a mismatch below never triggers
the rule, nor does any other error that does not end the run.

**Why.** Only the adapter knows which calls below belong to which of its
calls, and which of its calls are not yet answered. The composition sees
each join alone, so no run-time check keeps the rule.

**What users rely on.** A failure anywhere below reaches the driver as
the error of each call not yet answered: no call answered after it holds
readouts of a broken run.

**Under every preset.** No run-time check keeps it: the adapter keeps
it itself. The conformance kit checks it (`PassesAFailureBelowUp`): it
composes the adapter with None, fails the adapter's first call below,
and requires the adapter's call to fail with an error that ends the run.

**Freedoms.** The adapter chooses each call's failure: the one below, or
its own keeping that one's message. It may retry a refusal to retry
later, and may resend after any other error that does not end the run
(FAIL-1).

## Adapt: adapters

What an adapter keeps of the calls it receives, and the calls it makes
below.

### ADAPT-1. What an adapter sends below: fixed, and free

An adapter decides what to send below as replies come back, and replies
come back when the part below is ready: a decoder answers late, a device
is busy. If what it sent depended on that timing, a shot's result would
too: an adapter that sent a fill while a reply was late would make a rerun
with the same seed give other readouts. This rule fixes what each shot
gets below, and leaves free when it is sent. The adapter keeps it; the
conformance kit checks it on calls sent one at a time.

**Rule** ([`Adapter`][adapter]). Given the same calls, the same seed, the
same readout values below at their program positions, and the same
statuses below:

- **Fixed:** each shot gets the same instructions below, with the same
  operands, arguments and multiplicities. Each readout lands at its
  program position. Every dependency across instructions and calls keeps
  its order. For instance, a correction follows the measurement it reads,
  and two operations on the same qubits below keep their order.
- **Free:** how independent work overlaps, is ordered or is grouped into
  calls below, and how long it takes. The adapter decides what is
  independent, from its operands below and the dependencies it must keep;
  its own tests show it.

Work that keeps a qubit protected while a decoder runs is the program's
own instructions, never a fill sent because a reply is late.

**Why.** Fixed instructions make a run with calls overlapping compute
what the same calls would compute one after another. Leaving the
schedule to the adapter lets it hide a decoder's latency without changing
that computation. The Qodec specification (`microsoft/qdk-ec`,
`qodec/docs/`) draws the same line: it leaves "parallelism, pipelining,
and instruction-level timing" to the gadget.

**What users rely on.** For the same calls, seed, readout values and
statuses below, when replies below arrive changes only the schedule: not
each shot's instructions, readout positions or dependencies. Allowed: a
correction on one patch sent before or after a round on another patch.
Not allowed: a correction sent before the measurement it reads.

**Freedoms.** Any schedule that keeps the fixed part (the Free item
above).

### ADAPT-2. An adapter's calls below

Inside its submit and collect, an adapter is the caller of the part
below, as a driver is of the parts it calls: its calls below may be in
flight, and it may hold several. It owes the part below what any caller
owes: each call in flight collected under its id until ready, within the
limit on calls in flight, with the run's seed and shots. The adapter also
carries the check marks of the batches it rewrites. The adapter keeps
this rule; under All, the join below checks the limit and the ids; no
check sees the rest.

**Rule** ([`Adapter::submit`][adapter]). Once a call below returned
`Pending`, the adapter collects it under its id until `Ready`. It has no
more calls in flight below than the executor below takes. It passes the
run's seed, and sends only shots of the calls it got (SHOT-3). It
carries the check mark of each batch it rewrites onto the batches it
sends below.

**Why.** A shot of the adapter's own would break a run's shots (SHOT-3).
Under the All preset, the checks of instructions and reply counts
run only on checked batches (the checks of calls in flight run on every
call), so a batch checked above but not below would leave a miscounted
reply below unseen, shifting readouts onto other shots.

**What users rely on.** Under the All preset, the join below an adapter
checks its calls as it checks a driver's (calls in flight, CALL-7), so
each part of a stack keeps within the limit of the part below it.

**Freedoms.** An adapter offers above any number of calls in flight,
independent of the number below.

## Shot: a run's shots

When a shot's state is released, what it holds, and what a run's shots
and seed are.

### SHOT-1. Ends of shots, `finish`, and a run cut short

A part releases a shot's state when the shot ends (`end_shots`), and what
a run held when the run ends (`finish`), calls in flight included.
Ending a shot too early breaks a call: an executor releases an ended
shot's state, so a call in flight on that shot would then run on state
no longer kept. Not ending it leaks the state: a run cut short, by an
error or a panic, would leave its shots' state and calls in flight
behind. This rule says who ends
shots, and when. The driver keeps it during a run, and the composition at
the run's end.

**Rule** ([`Executor::end_shots`][executor] and `finish`; the composition
crate's `src/run_ending_executor.rs`). During a run, a
driver may end the shots it is done with, to free their state early; only
it knows when, so this rule is its to keep. The shots still live at the
run's end are ended by the composition, in `Drop` (see Why), whatever the
driver did. `end_shots` lists only shots a call reached since they last
ended; a call refused or mismatched at its submit reached none.
During a run, it lists no shot a call in flight holds. When a run ends
with calls in flight, it may list their shots: those calls are
abandoned, and `finish` follows. `finish` forgets every call in flight;
the composition
finishes each part from the top down, so a part's own `finish` of the part
below does nothing.

An adapter's `end_shots` may send calls below to end its shots. Only a
run's end may stop them part-way, since it cannot wait for their replies.
The executor then holds, for each such shot, the start of a schedule the
adapter could have completed ([`Adapter`][adapter]).

**Why.** A run's end cannot wait for a reply, so it may abandon calls. The
run-ending executor (the composition crate's `src/run_ending_executor.rs`)
ends the run in `Drop`, on a return, an error, a cancellation, or a panic
unwinding the driver.

**What users rely on.** No shot's state outlives its run, and the next run
starts with no call in flight.

**Freedoms.** An executor may rely on `end_shots` naming no shot of a call
in flight during a run, and drops abandoned calls in `finish`.

### SHOT-2. Each shot's state is its own

A part keeps a shot's state by its id ([`ShotId`][shot_id]): a simulator
its qubits, a decoder its syndromes. Many shots share a call, two runs may
use the same ids, and runs may share a device. A call that changed another
shot, or a shot that started from what an earlier run left, would give
readouts that depend on the other shots or on the runs before. This rule
keeps each shot's state its own. No composition can see a shot's state
inside a part, so the executor keeps it; the conformance kit checks it.

**Rule** ([`Executor::submit`][executor] and `finish`). A call changes no
shot outside its batches. A shot starts afresh in each run, whatever an
earlier run left, a failed run included. An executor that offers mid-shot
readouts keeps a shot's state from one call of its run to the next, until
the shot ends. Runs sharing a device do not see each other's state, in
`finish` too.

This rule covers what a shot's state holds. Ends of shots (SHOT-1) cover
when it is released.

**What users rely on.** No other shot and no earlier run changes a
shot's state, and so its readouts. What ran before a run on the same
executor does not change the run's results. A driver that continues a
shot across calls finds its state where its last call left it.

**Freedoms.** An executor stores each shot's state as it likes: by
shot, in one buffer for many shots, or on a device. Without mid-shot
readouts, it may run each call's shots to their end (grouping and
interleaving, ORDER-2).

### SHOT-3. A run's shots and its seed

A run names its shots and one seed, and the parts below key on them: an
executor keeps each shot's state by its id, and one that replays draws
from the seed and the id. A shot a part made up could share its id with
another live shot, and mix their states. A seed a part made up, the same
in every run, would make every unseeded run draw alike. This rule fixes
which shots and which seed each call carries. `ShotSet` checks the shots
when made; each part keeps the rest, and the conformance kit checks it.

**Rule** ([`ShotSet`][shot_set]; [`Driver::drive`][driver];
[`Executor::submit`][executor]).

- **The shots.** A run's shots are at least one, each once: `ShotSet`
  refuses other lists of shots when made, and when read back. A driver sends below
  only shots of its run; an adapter, only shots of the calls it got
  (ADAPT-2).
- **The seed.** Every call of a run carries one seed, the same on each
  call, determined by the run's seed: the run's own, or one a part above
  derived from it. An executor that replays draws from that seed and the
  shot's id, for instance with [`Seed::shot`][seed], and draws each run
  from its own seed, whatever seed an earlier run had.
- **The outputs.** A driver gives one output per shot, in the order of the
  run's shots (one output per shot, CALL-6). It derives each from that
  shot's readouts, and draws any randomness of its own from the seed and
  the shot's id.

**Why.** A run with no shot has no answer, and a shot named twice would
get two outputs. A seed that changed from call to call would draw a shot
continued across calls from two seeds.

**What users rely on.** Over an executor that replays, a shot gives the
same output in any run with the same seed: a debugger reruns one shot
alone with the full run's seed, and a shot set split across runs with one
seed gives, joined, the outputs of one run.

**Freedoms.** A part derives the seed it sends below from the run's seed
as it likes ([`Seed::derive`][seed]). An executor that does not replay
draws as it likes.

## Composing parts

A driver through adapters is still a driver; adapters through adapters
are one adapter; adapters on an executor form an executor; a driver on an
executor gives a runner. Parts may be grouped in any of these ways,
their order kept: each grouping meets the same checks and gives each
shot the same output. Composing does not check the limit on calls in
flight: each adapter and executor offers its own limit, and each join
keeps the calls into its part within it.

| What                                                                                      | Checked                                                      | By                                                                                         |
| ----------------------------------------------------------------------------------------- | ------------------------------------------------------------ | ------------------------------------------------------------------------------------------ |
| The set at a join, an adapter's instruction sets, required features (FIT-1, FIT-2, FIT-4) | at composition                                               | `on` (the composition crate's `src/composition_checks.rs`); `through` alone checks nothing |
| A fixed seed requires replay (FIT-4)                                                      | at the run's start (All, Safety)                             | the run (the checks crate's `src/call_table.rs` and `src/safety_checks.rs`)                |
| A call's shots within the executor's limit (CALL-1)                                       | on every call (All, Safety)                                  | the join into the executor                                                                 |
| Checked batches' instructions; the reply's counts (CALL-2, CALL-4, CALL-5)                | on a call holding a checked batch (All)                      | each join                                                                                  |
| One output per shot (CALL-6)                                                              | on every run                                                 | the runner                                                                                 |
| The limit on calls in flight, and the ids (CALL-7)                                        | on every call (All)                                          | each join's call table                                                                     |
| A reply written before the call is ready (CALL-7)                                         | on every call (All)                                          | each join's call table                                                                     |
| A failed part fails every later call into it (FAIL-3)                                     | on every call (All, Safety); at the run's top (every preset) | each join's run-time checks; the run-ending executor                                       |
| A refusal after a change below (FAIL-2)                                                   | on every call (All, Safety)                                  | the composition, at each adapter; under None, the adapter                                  |

The composer ensures what no composition check sees:

- a reordering adapter's precondition on replay holds, and so does each
  other precondition a part states;
- no driver ends shots of a call in flight before the run's end.

### Implementers' responsibilities

The protocol does not check these rules as parts run: each holds over
every input or every timing, or depends on a shot's state inside a part,
or, for FAIL-4, only the adapter knows which calls below are its calls'.
A composition catches some breaks (more calls below than the executor
takes, a collect of an id not in flight), but not the rules. The trait
states them, and the part's implementer keeps them. The conformance kit
(the `conformance` crate) checks those the index names for it, on the
cases it runs; no check sees the others.

- **An executor, and an adapter as one:**
  - calls in flight run as if one after another, in the order of their
    submits (ORDER-1), and a refusal leaves the others as they were
    (FAIL-1);
  - a call is submitted once and collected by its id, and its reply is
    appended whole by the invocation that returns `Ready` (CALL-7); a
    call in flight is woken (CALL-8);
  - a shot runs its batches and instructions in order, and its reply
    lays out readouts and statuses by batch, then shot (CALL-3);
  - during a run, `end_shots` leaves a call in flight's shots, which it
    may end at the run's end; `finish` forgets calls in flight (SHOT-1);
  - each shot's state is kept apart, starts afresh, and changes only
    through its batches; runs sharing a device do not see each other's
    state, in `finish` too (SHOT-2);
  - when it replays, it draws from the run's seed and each shot's id
    (SHOT-3);
  - the features it offers hold, replay among them (ORDER-3).
- **An adapter:** what it sends grows with what it receives (FIT-3);
  what it sends below is fixed by what it receives (ADAPT-1); it
  collects each call below until ready and has no more calls in flight
  below than the executor takes (ADAPT-2); once a call below failed, it
  fails each of its calls not yet answered (a failure below passes up,
  FAIL-4).
- **A driver:** it sends only its run's shots, seeds its calls from the
  run's seed, and derives each shot's output from that shot (SHOT-3);
  collects each call in flight by its id (CALL-7); and ends a call in
  flight's shots only at the run's end (SHOT-1).
- **Every part:** its declarations stay the same while composed (FIT-5).

A composition with fewer run-time checks leaves more to its parts (the
presets, at the top of this page):

- **Under Safety**, a part keeps, besides the rules above:
  - **a caller (a driver, or an adapter calling below):** at most the
    part's `max_calls_in_flight` calls in flight, each under its own id,
    and collects only ids in flight (CALL-7);
  - **a part that replies:** as many readouts as its instruction set gives, and one
    status per shot when its set reports statuses (CALL-4, CALL-5), and
    nothing written while a call stays in flight (CALL-7);
  - **a caller marking batches checked:** the mark checks nothing, so
    each instruction must already be valid for the part that runs it
    (CALL-2).
- **Under None**, a part also keeps:
  - **an executor:** it refuses a call over its limit on shots (CALL-1),
    and, once it failed, fails every later call until its `finish` (a
    failed part fails every later call into it, FAIL-3);
  - **an adapter:** once a call below may have changed a shot since a
    call's submit, it makes that call's refusal or mismatch a failure
    (FAIL-2); and, once it failed, it fails every later call until its
    `finish` (a failed part fails every later call into it, FAIL-3);
  - **a caller giving a fixed seed:** the executor below offers replay
    (FIT-4).

The conformance kit's runs compose with All, so the kit does not check
the rules a part keeps itself under Safety or None, except where its own
rules cover them: a reply's counts (`RepliesToEachCallInFull`, CALL-4
and CALL-5), an adapter's calls in flight below
(`StartsNoMoreCallsBelowThanTheExecutorTakes`, an adapter's calls below,
ADAPT-2), and an adapter's error once a shot's state may have changed
below (`FailsACallOnceAShotsStateMayHaveChangedBelow`, FAIL-2), whose
check composes the adapter with None. Three more checks, under two
rules, compose the part with None, and are run beside `keeps_every_rule`,
since a part only ever composed under All or Safety does not owe their
rules: one for an executor's limit on shots
(`RefusesACallOverItsShotLimit`, CALL-1), and one each for an executor's
and an adapter's failure kept (both `FailsEveryCallOnceItFailed`; a
failed part fails every later call into it, FAIL-3). The kit checks
neither a caller's fixed seed under None (FIT-4) nor a checked batch's
mark under Safety (CALL-2).

The kit checks FAIL-4, kept under every preset, composing the adapter
with None (`PassesAFailureBelowUp`).

[executor]: ../src/executor.rs
[adapter]: ../src/adapter.rs
[driver]: ../src/driver.rs
[features]: ../src/features.rs
[instruction_set]: ../src/instruction_set.rs
[batch]: ../src/call/batch.rs
[call_id]: ../src/call/call_id.rs
[replies]: ../src/call/replies.rs
[shot_status]: ../src/instruction_set/shot_status.rs
[shot_id]: ../src/call/batch/shot_id.rs
[shot_set]: ../src/shot_set.rs
[seed]: ../src/call/seed.rs
[capabilities]: ../src/executor/capabilities.rs
[protocol_error]: ../src/protocol_error.rs
