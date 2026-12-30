# cuTensorNet for the QDK: the MPS engine, the discovery and loading of its libraries, and the GPU setup check

The `qdk_cutensornet` crate is for running the QDK's tensor-network
simulations, the MPS (matrix product state) simulator first, on an NVIDIA GPU
with NVIDIA's cuTensorNet library. The MPS engine and its rules are
[`canonical_mps`'s](../canonical_mps/README.md); this crate adds a
cuTensorNet algebra for that engine, without making NVIDIA software part of
the QDK. It solves four problems:

- A GPU is meant for instances at a large bond dimension, such as
  chemistry, whose site tensors are large. So those tensors should stay, and
  be factored, in the GPU's memory.
- Most QDK users have neither cuTensorNet nor the CUDA Runtime it runs on
  (NVIDIA's library for driving a GPU). So the QDK must build, load and
  simulate on the CPU without them.
- When a GPU run is asked for, its caller needs to know what is missing,
  to tell the user or to run on the CPU instead.
- A user setting the GPU up, often new to CUDA, needs to be told what is
  missing and what to fix. The driver, the device and the two libraries all
  lie outside the QDK.

The crate never links cuTensorNet or the CUDA Runtime. It opens and checks
them at run time ([discovery](#the-discovery-and-loading-of-the-libraries)).
Discovery returns the loaded libraries, for an engine to open on, or why
they cannot be used: every fault it found, or, off Linux x86-64, that the
platform is unsupported. The GPU setup check reuses discovery, adds a
device read and a trial run, and says what to fix.

Today the crate holds:

- **[The MPS engine](#the-mps-engine):**
  [`CudaMpsEngine`](src/engine.rs), `canonical_mps`'s canonical-form MPS
  engine on [`CudaAlgebra`](src/engine/cuda_algebra.rs), its
  `SiteAlgebra` on cuTensorNet's tensor API.
- **What passes between the engine and the algebra:**
  [`DeviceTensor`](src/engine/cuda_algebra/device_tensor.rs), one site in
  the GPU's memory, which only the algebra that made it accepts.
- **Failures:** [`CudaAlgebraError`](src/engine/cuda_algebra_error.rs),
  why a call of the algebra failed, which the engine wraps as
  `CanonicalMpsError::Algebra`.
- **[The discovery and loading of the libraries](#the-discovery-and-loading-of-the-libraries):**
  [`discover`](src/discovery.rs), which opens and checks the libraries;
  [`discover_with`](src/discovery.rs), the same given the
  [`PackagedLibraries`](src/libraries/packaged_libraries.rs) a package
  manager installed; and [`Availability`](src/discovery.rs), which keeps
  them loaded.
- **Reports and faults:** [`AvailabilityReport`](src/discovery/report.rs),
  with a [`LibraryReport`](src/library_report.rs) per library and the
  [`Version`](src/library_report.rs)s it reports; and
  [`AvailabilityError`](src/discovery/error.rs), with the
  [`LibraryFault`](src/library_report.rs)s it lists.
- **[The GPU setup check](#the-gpu-setup-check):**
  [`GpuSetup::check`](src/gpu_setup.rs) tells a user setting the GPU up
  what to fix. It runs discovery, reads the CUDA devices and makes one
  trial run.

A caller, such as a simulator, calls `discover()`, then opens the engine
with `CudaMpsEngine::try_from(&availability)` (Linux x86-64), as the
example on [`CudaMpsEngine`](src/engine.rs) shows. It can open one engine
per run and drop it at the run's end. A user setting the GPU up calls
`GpuSetup::check`.

## The MPS engine

**The problem.** `canonical_mps`'s engine makes synchronous calls that
hand its algebra site tensors. cuTensorNet's computations run
asynchronously on the GPU, on tensors it knows by descriptors, in memory
its caller lends.

**How it is solved.** [`CudaMpsEngine`](src/engine.rs) is
`CanonicalMpsEngine<CudaAlgebra>`:
[`canonical_mps`'s engine](../canonical_mps/README.md#the-engine) on this
crate's algebra, which meets
[the backend contract](../canonical_mps/README.md#the-backend-contract).
The algebra runs on one CUDA device, a GPU as CUDA numbers them: device
0 ([`settings.rs`](src/engine/cuda_algebra/settings.rs)). A process
chooses which GPU is device 0 with `CUDA_VISIBLE_DEVICES`. The algebra
bridges the two models:

- Each `SiteAlgebra` method selects the algebra's device, queues its
  cuTensorNet calls on the algebra's CUDA stream (a queue of work the
  device runs in order), and waits for them and for its copies before it
  returns.
- It describes each tensor of a cuTensorNet call, and lends the call the
  workspace memory it asks for, from scratch it keeps and grows.
- It keeps the contraction networks cuTensorNet has prepared (paths
  found), one per shape, up to a bound, as a run's moves of the center
  repeat their shapes.
- A call releases the tensor descriptors, SVD configuration and
  intermediate buffers it creates before it returns. A failed call whose
  wait for the device also fails keeps them unreleased, and poisons the
  algebra.

[`docs/engine.md`](docs/engine.md) defines the algebra's terms, and gives
the phases each method runs, how and why, when each guarantee holds, and
the numerics.

**Why this approach: sites stay on the GPU.** Only an upload or a read
copies a site between the host and the GPU.

## The discovery and loading of the libraries

[`src/discovery.rs`](src/discovery.rs) finds, opens and checks the libraries
a GPU run needs. Each library's module in [`src/libraries/`](src/libraries)
says what the crate needs of it. A caller runs discovery before it opens
an engine, which opens on its result. The GPU setup check runs it too.

**How it is solved.** When a GPU run is asked for,
[`discover`](src/discovery.rs) opens the shared libraries it needs. Today
they are the CUDA Runtime, `libcudart.so.12`, and cuTensorNet,
`libcutensornet.so.2`. It looks up by name each C function the crate uses
(its _symbol_), and checks the versions the libraries report. It returns
an `Availability`, which keeps them loaded, or an `AvailabilityError` that
says what is missing.

**Why this approach.**

- **Optional by construction.** The QDK builds, loads and simulates on the
  CPU with no GPU, no NVIDIA header or library and no linker setting. Off
  Linux x86-64 the crate still builds, and `discover` reports the platform
  as unsupported.
- **Failing early, with every cause.** Discovery finds a missing library,
  dependency or function, or a version other than the audited one, before
  any GPU work. It reports every fault of every library in one discovery.
- **One audited surface.** The functions the crate may call are the rows
  of one table per library. Each row is checked against NVIDIA's header
  when the crate compiles ([The bindings](docs/loading.md#the-bindings)).
- **Open to more libraries.** Each library is one module. The report is a
  list with an entry per library, so it holds a new library's report as
  it holds the others'. A package manager's files are matched to each
  library by its file name.
- **Explicit, no global state.** Nothing happens until `discover` is
  called. Its result is a value the caller holds, so tests and threads
  choose what they share.

### The model

```mermaid
flowchart TD
  caller["a caller preparing a GPU run"] -->|"discover()"| loader["discovery"]
  loader -->|opens, looks up, checks| libs["libcudart.so.12 and libcutensornet.so.2"]
  loader -->|"Ok"| availability["Availability: the libraries, kept loaded"]
  loader -->|"Err"| error["AvailabilityError: what is missing"]
```

- [`discover`](src/discovery.rs) selects no device, allocates no GPU memory
  and runs no GPU work.
- [`discover_with`](src/discovery.rs) is `discover` also given
  [`PackagedLibraries`](src/libraries/packaged_libraries.rs). These are the
  library files a package manager installed where no default path reaches,
  such as NVIDIA's wheels in a Python environment, and the command that
  installs them, which the setup check advises. `discover` gives none.
- [`Availability`](src/discovery.rs) holds each library's functions as typed
  function pointers, which the algebra calls. It is `Send` and `Sync`, so
  one discovery serves every thread. An engine, its algebra and its states
  stay on the thread that created them, as cuTensorNet asks of its handle
  ([`CudaAlgebra`](src/engine/cuda_algebra.rs) says why).
- Its [`AvailabilityReport`](src/discovery/report.rs) has a
  [`LibraryReport`](src/library_report.rs) per library, in the order they
  are opened: its name, the file the system loader opened (where its search
  found it, for a library found by file name, which needs glibc), the
  [`Version`](src/library_report.rs)s it reports, its faults, and the
  paths that failed to load before it. Its
  [`LibrarySource`](src/library_report.rs) says where the copy loaded was
  found: its override, a packaged file, the system loader's search or a
  default path.
- [`AvailabilityError`](src/discovery/error.rs) is `UnsupportedPlatform` off
  Linux x86-64, or else `Unusable` with the report, whose
  [`LibraryFault`](src/library_report.rs)s name the variable, path,
  function or version at fault.

Copied from [`tests/availability.rs`](tests/availability.rs), which runs on a
host with the libraries installed:

```rust
// Load both libraries, look up their functions and check their versions.
let availability = discover().expect("the audited libraries are installed");

// What was loaded, from where; `availability` keeps it loaded.
let report = availability.report();
let cutensornet = report.library("cuTensorNet").expect("cuTensorNet is used");
assert_eq!(cutensornet.version("cuTensorNet"), Some(21_300));
assert_eq!(
    cutensornet.version("cuTensorNet's CUDA Runtime"),
    Some(12_090)
);
let cuda_runtime = report
    .library("CUDA Runtime")
    .expect("the CUDA Runtime is used");
assert_eq!(cuda_runtime.version("CUDA Runtime"), Some(12_090));
println!("{report:#?}");
```

[`docs/loading.md`](docs/loading.md) shows how discovery turns each library
into an `Availability`, the steps it takes and the faults each one finds,
and how the bindings are made and checked.

### Where the libraries are looked for

The QDK does not ship the libraries. The user installs them from NVIDIA:
with its apt packages, whose paths are the defaults below, or with its pip
wheels. The caller gives the wheels' files as
[`PackagedLibraries`](src/libraries/packaged_libraries.rs), or an override
names one. Each library's module sets its variable, file name and default
paths ([`cuda_runtime.rs`](src/libraries/cuda_runtime.rs),
[`cutensornet.rs`](src/libraries/cutensornet.rs)).

| Library      | Override variable         | File name             | Default paths                                                   |
| ------------ | ------------------------- | --------------------- | --------------------------------------------------------------- |
| cuTensorNet  | `QDK_CUTENSORNET_LIBRARY` | `libcutensornet.so.2` | `/usr/lib/x86_64-linux-gnu/libcuquantum/12/libcutensornet.so.2` |
| CUDA Runtime | `QDK_CUDART_LIBRARY`      | `libcudart.so.12`     | `/usr/local/cuda-12.9/targets/x86_64-linux/lib/libcudart.so.12` |

An override must be an absolute path to a file, or to a symlink to one. It
is then the only path tried, so a wrong setting fails instead of loading
another installation. Without an override, the packaged file of the
library's file name, if the caller gave one as an absolute path, is tried
first, because the caller named it. Then the
system loader searches for the file name, as for a library the program
links (`LD_LIBRARY_PATH`, the loader's cache), so the user's setup decides
which copy loads; then the default paths are tried in order. Only a path
that loads ends the search;
[the steps of discovery](docs/loading.md#the-steps-of-discovery) say what
is kept of each path that fails. A library not loaded is reported with
every path tried, where it came from, and the system loader's message. A
library that loads keeps the paths that failed before it, so a broken copy
is not silent.

### Versions

Discovery accepts exactly the versions the bindings were audited against:

- cuTensorNet 2.13.0, reported as `21300`;
- the CUDA Runtime 12.9, reported as `12090`;
- a cuTensorNet built against the CUDA Runtime 12.9.

A newer release is not assumed compatible. Discovery reports the CUDA
driver's version without checking it.
[The GPU setup check](#the-gpu-setup-check) finds a missing NVIDIA driver,
or one older than CUDA 12's floor.

A [`LibraryReport`](src/library_report.rs) names each version by its
component. The CUDA Runtime's report has `CUDA Runtime` and `CUDA driver`.
cuTensorNet's has `cuTensorNet` and `cuTensorNet's CUDA Runtime`.

A refused version's fault, `UnsupportedVersion`, names which audited
version it is with an
[`AuditedComponent`](src/library_report.rs). It keeps both versions as
reported. Its message also shows them as people write them, for instance
"found CUDA Runtime 12.8 (12080); requires 12.9 (12090)", and labels a
value that is no version invalid.

## The GPU setup check

A user setting the GPU up runs [`GpuSetup::check`](src/gpu_setup.rs), which
never fails. The [`GpuSetup`](src/gpu_setup.rs) it returns lists what each
step found and says what to fix. For each library, it shows each path that
failed to load, in the order tried, with where it came from and the system
loader's message; then the copy loaded, or that none was. An invalid
override is shown after that, as its fault, with the loader's message only
when its path reached the loader. Its `is_ready` and `advice` give each
part alone, and its `Display` the whole report.

- **Steps, and the advice's priority:** the libraries, the host, the
  devices, then a trial run. Once discovery succeeds, the check reads the
  devices and makes the trial run, whatever the host shows, and the report
  shows each outcome. Only the advice follows that order: it advises the
  first problem met, since a later one can be its consequence: with a
  driver too old for the CUDA Runtime, CUDA cannot count the devices.
- **What the report shows, and what the advice gives:** the report shows
  what each step recorded: the paths tried, each fault, and the error of
  each failed CUDA call, with CUDA's status and message where it returned
  them. The advice gives one next step for the first problem, quoting the
  failed call it acts on, and names a cause only when a check observed it,
  such as a driver below its floor.
- **One remedy per fault:** a library at fault is advised to install the
  exact build discovery accepts, or to set its override to that build.
  When the copy at fault is the one its override named, the override is to
  be set to that build, or unset. An invalid override is to be set to the
  absolute path of a library file, or unset.
- **A driver version only on evidence:** the advice for a failed CUDA
  call about the driver follows the driver version read and CUDA's
  status. A read below the driver's floor, including CUDA's no-driver
  reading, 0, gets that floor. Otherwise, status 35 (CUDA reports the
  driver insufficient) gets a driver that supports the CUDA Runtime's
  CUDA, 12.9, unless the read already shows that support. Any other case
  gets a check of the driver's installation.
- **What a GPU run would load:** the check runs discovery as a run does,
  given the caller's `PackagedLibraries`. So its answer holds for the
  process that runs it.
- **Each library brings its own checks:** its setup guide says what it
  needs of the host, what to do when a CUDA call about the driver fails,
  and the lowest compute capability (NVIDIA's version of a GPU's
  architecture) it runs on.
- **A result checked, not only a run:** the trial run makes cuTensorNet
  compute on the device and compares the probability it reads with the
  exact one, which no other step does. A wrong value is reported as read,
  before the user's first run.

[`docs/gpu_setup.md`](docs/gpu_setup.md) defines the check's terms, and
gives each step, how and why.

## Tests

The [engine's tests](src/engine/tests.rs) run in CI, without a GPU. Most
run on [fake libraries](src/engine/native_calls/fake_libraries.rs). A fake
is a test double with a working but simpler implementation. This one
computes each call's result on the CPU, and refuses a call that breaks its
rules on cuTensorNet's call order, streams and copies. The
[CUDA algebra's tests](src/engine/cuda_algebra/tests.rs) run
`canonical_mps`'s
[conformance kit](../canonical_mps/README.md#conformance-the-kit-and-the-engines-circuits)
on the fake, and check the algebra's
release of every native object, its scratch, its failures and its
refusals.

[`tests/cuda_mps_engine_on_the_gpu.rs`](tests/cuda_mps_engine_on_the_gpu.rs)
runs the kit and `canonical_mps`'s engine circuits on a GPU, with the real
libraries. It needs one, so it runs only when asked for (`--ignored`).

Discovery's unit tests, each in a `tests.rs` beside its module (for
instance [the libraries'](src/libraries/tests.rs)), drive each way it
fails, without NVIDIA's libraries:

- On any Unix host: libraries that did not load, whatever each path held
  (nothing, a file that is not a library, a path that cannot be inspected),
  missing functions, failed version probes, refused versions, and bad
  override variables, each reported with the others. A stand-in for the
  system loader drives a copy its search finds but cannot load, as a real
  one needs `LD_LIBRARY_PATH` set before the tests start.
- On Linux with glibc, the tests that need a library open: a library
  found by the system loader's search reported at the file it opened, an
  opened library at fault reported with its path, and what discovery
  concludes from each library's faults.

[The GPU setup check's tests](src/gpu_setup/tests.rs) build each problem
it finds from chosen device reports and the fake libraries, so they need no
GPU, and [check the advice for each](src/gpu_setup/tests/advice.rs). Most
run on Unix hosts only.

[`tests/availability.rs`](tests/availability.rs) discovers the audited
libraries where they are installed. On a host with a CUDA device, it also
finds the setup ready.

## Platforms

The crate checks its requirements when it runs. The table also lists where
it has run. Anything else is expected to work, but not verified.

| Requirement   | Checked by                                                                                                                                                                                                                                                                                                                          | Verified on                                                                                      |
| ------------- | ----------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- | ------------------------------------------------------------------------------------------------ |
| Linux x86-64  | `discover`: `UnsupportedPlatform` elsewhere                                                                                                                                                                                                                                                                                         | Ubuntu 22.04 on an NVIDIA A100 host                                                              |
| The libraries | `discover`: the exact versions of [Versions](#versions)                                                                                                                                                                                                                                                                             | from NVIDIA's apt packages, at the default paths, and from its pip wheels, through the overrides |
| A CUDA driver | `CudaAlgebra::new`: [`CudaAlgebraError::UnusableDriver`](src/engine/cuda_algebra_error.rs) if CUDA cannot count the devices because it could not initialize, or its driver is a stub or too old; [the GPU setup check](#the-gpu-setup-check), against the CUDA Runtime's floor ([`cuda_runtime.rs`](src/libraries/cuda_runtime.rs)) | NVIDIA's driver 580.178.04, from Ubuntu's packages                                               |
| An NVIDIA GPU | `CudaAlgebra::new`: `CudaAlgebraError::NoDevice` without one; [the GPU setup check](#the-gpu-setup-check): the engine's device at cuTensorNet's minimum compute capability ([`cutensornet.rs`](src/libraries/cutensornet.rs)) or later                                                                                              | an A100 80GB, compute capability 8.0, Ampere (below)                                             |

- **On an A100 80GB:** `CudaAlgebra` passes `canonical_mps`'s
  conformance kit. `CudaMpsEngine` passes `canonical_mps`'s engine
  conformance circuits, and agrees with `CpuMpsEngine` on a capped
  circuit's probabilities and retained weight. The kit and the capped circuit
  pass NVIDIA's `compute-sanitizer`
  memcheck, with its leak check, and synccheck.
  [`tests/availability.rs`](tests/availability.rs)'s setup check finds
  the setup ready.
- **Expected, not verified:** other x86-64 Linux distributions, with the
  libraries from NVIDIA's pip wheels or at a path an override gives (the
  default paths are those of NVIDIA's apt packages). Also the wheels'
  files given through `PackagedLibraries`, which no test here loads from
  the real wheels. Also other NVIDIA GPUs at
  [cuTensorNet's minimum compute capability](src/libraries/cutensornet.rs)
  or later: Turing (7.5), Ampere's others (8.6, 8.7), Ada Lovelace (8.9),
  Hopper (9.0) and Blackwell (10.x, 12.x).
- **Not supported:** other architectures (ARM included), other systems,
  and other releases of the libraries, CUDA 13 among them. Each needs its
  bindings generated and audited.

To generate and audit the bindings of another release, follow the top of
[`scripts/generate_bindings.py`](scripts/generate_bindings.py).
