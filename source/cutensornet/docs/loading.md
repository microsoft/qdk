# The discovery and loading of the libraries

The details behind the crate's [README section](../README.md#the-discovery-and-loading-of-the-libraries):
how discovery turns each library into an `Availability`, the steps it takes
and the faults each finds, and how the bindings are made and checked.

## From a library to an `Availability`

Discovery is the same for every library, and knows none of them. Each
library says what the crate needs of it, and one list says which libraries
a GPU run needs.

```mermaid
flowchart TD
  NL["<b>NativeLibrary</b><br/>one library: where it is looked for,<br/>its function table, its versions"]
  CL["<b>CheckLibrary</b><br/>opens and checks one library"]
  CK["<b>Checked</b>, for each library in turn<br/>its LibraryReport, and with no fault<br/>a BoundLibrary: the open file and its table"]
  LL["<b>LoadedLibraries</b><br/>every BoundLibrary a GPU run needs"]
  AV["<b>Availability</b><br/>LoadedLibraries and the AvailabilityReport"]
  ER["<b>AvailabilityError::Unusable</b><br/>the AvailabilityReport"]
  NL --> CL --> CK
  CK -->|"every library usable"| LL --> AV
  CK -->|"a library at fault, every report kept"| ER
```

- [`NativeLibrary`](../src/libraries.rs) is implemented once per library, in
  its module ([`cutensornet.rs`](../src/libraries/cutensornet.rs),
  [`cuda_runtime.rs`](../src/libraries/cuda_runtime.rs)). It gives the
  library's name, override variable, file name and default paths, its
  [`FunctionTable`](../src/libraries/function_table.rs), and how its
  versions are read and which are accepted.
- [`CheckLibrary`](../src/libraries.rs) is a trait so that what discovery
  concludes from the checks is tested without library files.
- [`LoadedLibraries`](../src/libraries.rs) is the one list of the libraries a
  GPU run needs, in the order they are opened. It opens every library before
  it requires any.

A library's life, from discovery to the `Availability` that keeps it:

```mermaid
stateDiagram-v2
  direction TB
  [*] --> Located: its override path, or its file name, then its default paths
  Located --> Open: loaded by the system loader
  Open --> Bound: functions looked up, versions checked
  Bound --> Loaded: every library bound
  Loaded --> Closed: the Availability dropped
  Located --> Faulted: no file to load, a path it cannot access, or it fails to load
  Open --> Faulted: a function missing, or a version refused
  Bound --> Closed: another library at fault
  Faulted --> [*]: recorded in its report, closed if open
  Closed --> [*]
```

## The steps of discovery

The CUDA Runtime, then cuTensorNet, goes through the steps below. Each
library goes through them whatever the other's faults. Each fault is
recorded in the library's report:

1. Reading its override variable and opening it: `InvalidOverride`,
   `NoCandidateLoaded`, `InaccessiblePath` or `LoadFailed`, which end that
   library's checks. An override is the only path tried. It must be
   absolute, or it is an `InvalidOverride` before anything is loaded. It
   goes to the system
   loader, and only when the loader fails is the file system read: a file
   there is `LoadFailed`; nothing there, something that is not a file, or
   a path the process cannot read is `InvalidOverride`. Either keeps the
   loader's message. Without an override, the system loader searches for
   the library's file name, then each default path is tried in order. Each
   path goes to the system loader first. When it fails, the file system
   tells what to do next:
   - the file name is skipped for the next path whatever the loader's
     message, as no path tells why the search failed: no copy found, or
     a copy found that does not load, for instance one whose own
     dependencies are missing;
   - a path where nothing exists (part of it may be a file rather than a
     directory) is skipped for the next path;
   - a path the process cannot access (behind a directory it lacks the
     permission to search, or at a symlink loop) is `InaccessiblePath`;
   - anything else there, such as a file that is not a library for this
     host, a library whose own dependencies are missing, or a directory,
     is `LoadFailed`.

   When every path is skipped, the fault is `NoCandidateLoaded`. It claims
   no cause for the file name: the loader's message tells. Each fault
   lists the paths tried, each with its source (`LibrarySource`) and the
   system loader's message. A library that opens is reported at the file
   the system loader opened, as an absolute path: for its file name, where
   the search found it, which needs glibc, and none when the loader names
   it only relative to a directory it does not record (a relative
   `LD_LIBRARY_PATH` entry). Its report keeps the paths that
   failed before it, with their messages, so a broken copy the search
   found is not silent.

2. Looking up its functions: `MissingRequiredSymbol`, one per missing
   function. Looking a function up stores its address; it does not call
   it.
3. Reading its versions: `VersionProbeFailed` or `UnsupportedVersion`, one
   per version. Each version is read even when other functions are
   missing, another version's included, as a wrong version is the usual
   cause.

With any fault, discovery closes the libraries it opened and returns
`Unusable`.

```mermaid
sequenceDiagram
  participant C as Caller
  participant D as discover
  participant R as CUDA Runtime
  participant N as cuTensorNet
  C->>D: discover()
  D-->>C: UnsupportedPlatform, off Linux x86-64
  D->>R: read QDK_CUDART_LIBRARY, open
  D->>R: look up its functions
  D->>R: cudaRuntimeGetVersion, cudaDriverGetVersion
  D->>N: read QDK_CUTENSORNET_LIBRARY, open
  D->>N: look up its functions
  D->>N: cutensornetGetVersion, cutensornetGetCudartVersion
  D-->>C: Unusable, with every library's faults
  D-->>C: Availability, if no library has a fault
```

A library is opened with two flags of the system loader (`dlopen`):

- `RTLD_NOW` binds every symbol the library imports when it opens, so a
  missing one fails discovery rather than a later call.
- `RTLD_LOCAL` keeps its symbols out of the rest of the process.

## The bindings

_Bindings_ are the Rust declarations of the C functions, types and
constants. A binding that does not match the library's ABI (the sizes and
layouts of its types, and its calling convention) is undefined behavior
when called, not a compile error. So the bindings are generated, never
written by hand, and the crate is checked against them:

- **Generated from pinned inputs**, so anyone can reproduce them.
  [`scripts/generate_bindings.py`](../scripts/generate_bindings.py) runs
  bindgen on each library's header and keeps its whole API: every name with
  the library's prefix, and the types they reach.
  [`scripts/generate_bindings.toml`](../scripts/generate_bindings.toml) pins
  the tools and NVIDIA's archives. A library's `bindings.toml`, as
  [cuTensorNet's](../src/libraries/cutensornet/bindings.toml), says what its
  bindings are made of. The script binds every library that has one.
- **In a `generated/` folder beside the library they declare**, as
  [`cutensornet/generated/v2_13.rs`](../src/libraries/cutensornet/generated/v2_13.rs).
  The folder holds only the script's output, never edited by hand.
  [`.gitattributes`](../.gitattributes) marks it as generated, so GitHub
  hides it in a pull request's diff. cuTensorNet's bindings import the CUDA
  Runtime's stream type, so a stream passes from one to the other unchanged.
- **Checked when the crate compiles.** Each row of a library's function
  table is checked against its symbol's declaration, so each function
  pointer has its symbol's type. Each accepted version is checked against
  the one its header declares. A row's field is named for its symbol, which
  is what is looked up. So no field can hold another function, and a table
  that holds a function twice does not compile.

To bind another function of a bound release, add its row to its library's
module: the bindings already declare it. The row is its symbol, with its
function-pointer type declared under that name in the file of its family.
To bind another library, follow the top of
[`src/libraries.rs`](../src/libraries.rs). To bind a new release, follow the
top of [`scripts/generate_bindings.py`](../scripts/generate_bindings.py).

NVIDIA's headers, archives and libraries are not stored in this repository.
Their terms are those of the licenses distributed with NVIDIA's archives.
