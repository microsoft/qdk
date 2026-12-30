// Copyright (c) Microsoft Corporation.
// Licensed under the MIT License.

//! The native libraries the crate uses, and what it needs of each.
//!
//! Each library has its own module, which implements `NativeLibrary`. That
//! module holds everything the crate assumes of the library, so a reader
//! finds a library's settings in one place. `opening` holds what the
//! libraries share: the way from one library to the set a GPU run needs.
//!
//! ```text
//! NativeLibrary     one library, as the crate needs it (one module per
//!                   library): name, override variable, file name and
//!                   default paths, FunctionTable (its functions),
//!                   versions accepted
//!   │ CheckLibrary: open and check it
//!   ▼
//! Checked<L>        its LibraryReport (report.rs) and, with no fault,
//!                   BoundLibrary<L>: the open library with its table
//!   │ Opening: each library in turn, keeping every report
//!   ▼
//! LoadedLibraries   every BoundLibrary a GPU run needs, kept open: the one
//!                   place that lists the libraries
//! ```
//!
//! `open` checks a library from this machine's files. It takes the paths to
//! try (its override variable's, or its file name and default paths),
//! loads the file (`loader`), looks up its functions (`function_table`),
//! and probes its versions.
//!
//! The report is public on every platform. The rest is compiled only where
//! the libraries can load (Linux x86-64), and for the tests on any Unix
//! host, which load stand-ins.
//!
//! To bind another library:
//!
//! 1. Generate its bindings, the Rust declarations of its API, from its
//!    header with `scripts/generate_bindings.py`. A `bindings.toml` in its
//!    module's folder says what they are made of. The script writes them to
//!    the `generated/` folder beside it (as the CUDA Runtime's `cudart_12`
//!    and cuTensorNet's `v2_13`). Assert at compile time the layout of each
//!    struct a bound function takes by value (no function bound today takes
//!    one).
//! 2. Add its module here, under the same `cfg` as the others. Its type
//!    implements `NativeLibrary`: its name, override variable, file name
//!    and default paths, its table, and its accepted versions. The table
//!    (`function_table!`) has one row per function: its C symbol, with its
//!    function-pointer type declared under that name in its family's file
//!    (as the CUDA Runtime's `device.rs`). Where the header declares a
//!    version, assert the accepted one against it at compile time.
//! 3. Add its field to `LoadedLibraries` (in `opening`). Open it in
//!    `LoadedLibraries::open` after the libraries it runs on, so that each
//!    of those is listed before it in the report.
//! 4. Test its versions in the `tests.rs` beside its module. Add its
//!    variable, paths and versions to the README.
//!
//! Discovery and the public report, a list with one entry per library, do
//! not change.

#[cfg(any(all(test, unix), all(target_os = "linux", target_arch = "x86_64")))]
pub(crate) mod cuda_runtime;
#[cfg(any(all(test, unix), all(target_os = "linux", target_arch = "x86_64")))]
pub(crate) mod cutensornet;
#[cfg(any(all(test, unix), all(target_os = "linux", target_arch = "x86_64")))]
pub(crate) mod function_table;
#[cfg(any(all(test, unix), all(target_os = "linux", target_arch = "x86_64")))]
pub(crate) mod loader;
#[cfg(any(all(test, unix), all(target_os = "linux", target_arch = "x86_64")))]
pub(crate) mod opening;
pub(crate) mod report;

#[cfg(any(all(test, unix), all(target_os = "linux", target_arch = "x86_64")))]
pub(crate) use opening::{
    CheckLibrary, InstalledLibraries, LoadedLibraries, NativeLibrary, Opening, ProbedVersions,
};
