// Copyright (c) Microsoft Corporation.
// Licensed under the MIT License.

//! The native libraries the crate uses, and what it needs of each.
//!
//! Each library has its own module, which implements `NativeLibrary` and
//! `LibrarySetupGuide` (in `setup_guide`). That module holds what discovery
//! and the setup check's library steps assume of the library, so a reader
//! finds a library's settings in one place. `NativeLibrary` is what
//! discovery needs of it, and `LibrarySetupGuide` what the setup check
//! tells a user about it. Neither discovery's steps nor the setup check's
//! name a library. So binding another library is adding its module and
//! listing it in `LoadedLibraries` (the steps below). This module holds
//! what the libraries share: the way from one library to the set a GPU run
//! needs.
//!
//! ```text
//! NativeLibrary     one library, as the crate needs it (one module per
//!                   library): name, override variable, file name and
//!                   default paths, FunctionTable (its functions),
//!                   versions accepted
//!   │ CheckLibrary: open and check it
//!   ▼
//! Checked<L>        its LibraryReport (library_report.rs) and, with no
//!                   fault, BoundLibrary<L>: the open library with its table
//!   │ Opening: each library in turn, keeping every report
//!   ▼
//! LoadedLibraries   every BoundLibrary a GPU run needs, kept open: the one
//!                   place that lists the libraries
//! ```
//!
//! `open` checks a library from this machine's files. It takes the paths to
//! try (its override variable's, or else the file of its name among the
//! `PackagedLibraries` the caller found, then its file name and default
//! paths), loads the file (`loader`), looks up its functions
//! (`function_table`), and probes its versions. It also finds the other
//! copies of the library visible beside the one loaded.
//!
//! `Opening` keeps each library's setup guide beside its report, so the
//! setup check shows and advises about the libraries discovery opened.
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
//! 2. Add its module here. Its type implements `NativeLibrary`: its name,
//!    override variable, file name and default paths, its table, and its
//!    accepted versions. The table (`function_table!`) has one row per
//!    function: its C symbol, with its function-pointer type declared under
//!    that name in its family's file (as the CUDA Runtime's `device.rs`).
//!    Where the header declares a version, assert the accepted one against
//!    it at compile time. It also implements `LibrarySetupGuide`: what the
//!    setup check shows of it and advises.
//! 3. Add its field to `LoadedLibraries`. Open it in `LoadedLibraries::open`
//!    after the libraries it runs on, so that each of those is listed before
//!    it in the report and the setup check.
//! 4. Test its versions in the `tests.rs` beside its module. Add its
//!    variable, paths and versions to the README.
//!
//! Discovery, `PackagedLibraries` (in `packaged_libraries`) and the public
//! report, a list with one entry per library, do not change. Adding a
//! library changes no public type.

pub(crate) mod cuda_runtime;
pub(crate) mod cutensornet;
pub(crate) mod function_table;
pub(crate) mod loader;
pub(crate) mod packaged_libraries;
pub(crate) mod setup_guide;
#[cfg(test)]
mod tests;

use crate::{
    AuditedComponent, FoundAtPath, LibraryFault, LibraryReport, LibrarySource, LoadAttempt, Version,
};
use function_table::{FunctionTable, SymbolResolver};
use loader::{Candidate, OpenLibraryFile, open_library_file, open_path};
pub use packaged_libraries::PackagedLibraries;
use setup_guide::{LibrarySetupGuide, SetupGuide};
use std::{
    ffi::OsString,
    io::ErrorKind,
    path::{Path, PathBuf},
};

/// The loaded libraries, each with its function table.
///
/// The libraries stay loaded while this lives, so no function pointer of
/// the tables outlives its library. Its fields drop in declaration order,
/// cuTensorNet first. The system loader keeps the CUDA Runtime loaded while
/// cuTensorNet needs it in any case. It holds no device, stream, handle or
/// state: whoever calls a function that creates one owns it.
#[cfg_attr(
    test,
    allow(
        dead_code,
        reason = "test builds on some hosts compile the libraries without \
                  the engine that reads them"
    )
)]
pub(crate) struct LoadedLibraries {
    pub(crate) cutensornet: BoundLibrary<cutensornet::CuTensorNet>,
    pub(crate) cuda_runtime: BoundLibrary<cuda_runtime::CudaRuntime>,
}

impl LoadedLibraries {
    /// Opens the libraries a GPU run needs, each after those it runs on:
    /// the CUDA Runtime, then cuTensorNet. They are kept loaded only when
    /// every one is usable.
    ///
    /// Every library is opened before any is required, so each is checked
    /// whatever the faults of the others.
    pub(crate) fn open<C: CheckLibrary>(opening: &mut Opening<C>) -> Option<Self> {
        let cuda_runtime = opening.open::<cuda_runtime::CudaRuntime>();
        let cutensornet = opening.open::<cutensornet::CuTensorNet>();
        Some(Self {
            cutensornet: cutensornet?,
            cuda_runtime: cuda_runtime?,
        })
    }
}

/// One native library: where it is looked for, the table of its functions,
/// and its versions.
///
/// Each library's module implements it once, so that no step can read one
/// library's variable, try its paths or check its versions for another.
pub(crate) trait NativeLibrary {
    /// The name its report gives it.
    const NAME: &'static str;
    /// The variable that, when set, names the one path to load.
    const VARIABLE: &'static str;
    /// The name of its file, for instance `libcudart.so.12`. Without an
    /// override, it is tried after its packaged file, if any, searched for
    /// by the system loader as for a linked library. A packaged file of this
    /// name is its packaged file.
    const FILE_NAME: &'static str;
    /// The absolute paths NVIDIA's packages install it at, tried in order
    /// when the system loader's search does not open it.
    const DEFAULTS: &'static [&'static str];
    /// The table of the functions looked up in it.
    type Functions: FunctionTable;

    /// Its file among the `packaged` ones: the first absolute path whose
    /// file name is `FILE_NAME`. A relative path is never tried, as the
    /// system loader would resolve it against its search path or the
    /// working directory, not the package's folder.
    fn packaged(packaged: &PackagedLibraries) -> Option<&Path> {
        packaged
            .files
            .iter()
            .map(PathBuf::as_path)
            .filter(|file| file.is_absolute())
            .find(|file| file.file_name() == Some(Self::FILE_NAME.as_ref()))
    }

    /// Reads the library's versions through `resolver` and checks them.
    ///
    /// It looks up each version function it calls on its own, so that each
    /// version is read even when other functions are missing, another
    /// version's included. A library of another version is often what lacks
    /// them. A version whose functions are missing is not read; the table
    /// reports them.
    fn probe_versions<R: SymbolResolver>(resolver: &R) -> ProbedVersions;
}

/// An open library with the table of its functions.
#[expect(
    dead_code,
    reason = "the library is held, never read, to keep the table valid"
)]
pub(crate) struct BoundLibrary<L: NativeLibrary> {
    pub(crate) functions: L::Functions,
    pub(crate) library: OpenLibraryFile,
}

/// A checked library: its report, with every fault found, and, when it has
/// none, the library bound to its table.
pub(crate) type Checked<L> = (LibraryReport, Option<BoundLibrary<L>>);

/// The libraries being opened, one at a time, by a checker. It keeps the
/// report and the setup guide of each library, in the order they are
/// opened, whatever its faults. So the setup check shows and advises about
/// exactly the libraries discovery opened, each after those it runs on.
pub(crate) struct Opening<C> {
    checker: C,
    reports: Vec<LibraryReport>,
    /// The setup guide of each library opened, in the order of `reports`.
    guides: Vec<SetupGuide>,
}

impl<C: CheckLibrary> Opening<C> {
    pub(crate) fn new(checker: C) -> Self {
        Self {
            checker,
            reports: Vec::new(),
            guides: Vec::new(),
        }
    }

    /// Opens and checks `L`, keeps its report and its setup guide, and
    /// returns it bound to its table when it has no fault.
    pub(crate) fn open<L: LibrarySetupGuide>(&mut self) -> Option<BoundLibrary<L>> {
        let (report, bound) = self.checker.check::<L>();
        self.reports.push(report);
        self.guides.push(SetupGuide::of::<L>());
        bound
    }

    /// The report and the setup guide of each library opened, in order.
    pub(crate) fn into_parts(self) -> (Vec<LibraryReport>, Vec<SetupGuide>) {
        (self.reports, self.guides)
    }
}

/// How each library a GPU run needs is opened and checked. It is a trait so
/// that what discovery concludes from the checks can be tested without
/// library files.
pub(crate) trait CheckLibrary {
    /// Opens and checks `L`.
    fn check<L: NativeLibrary>(&self) -> Checked<L>;
}

/// The libraries installed on this machine, each opened and checked by
/// `open`.
pub(crate) struct InstalledLibraries<'a, F> {
    /// Reads an override variable: its value, or `None` when it is unset.
    pub(crate) read_variable: F,
    /// The files a package manager installed, tried before the defaults.
    pub(crate) packaged: &'a PackagedLibraries,
}

impl<F: Fn(&'static str) -> Option<OsString>> CheckLibrary for InstalledLibraries<'_, F> {
    fn check<L: NativeLibrary>(&self) -> Checked<L> {
        open::<L>(&self.read_variable, self.packaged)
    }
}

/// Opens `L` and checks it, with the override read by `read_variable` and
/// its file among `packaged` tried first without one.
///
/// A fault before the library is open (an invalid override, an override's
/// file the system loader refused, or a search in which every path failed to
/// load) is its only fault. Once it is open, every missing function and every
/// version fault is reported, with the other copies beside the one loaded.
fn open<L: NativeLibrary>(
    read_variable: impl Fn(&'static str) -> Option<OsString>,
    packaged: &PackagedLibraries,
) -> Checked<L> {
    let (mut report, bound) = check_opened::<L>(open_file::<L>(read_variable, packaged));
    if let Some(loaded) = &report.path {
        report.other_copies = other_copies::<L>(loaded, packaged);
    }
    (report, bound)
}

/// Checks `L` once its file was opened, or reports why it was not:
/// `opened` is the open file with where it was found and the attempts that
/// failed before it, or the fault that kept it from opening. The report
/// keeps those attempts, so a copy that failed to load before the one in
/// use is not silent.
fn check_opened<L: NativeLibrary>(opened: Result<OpenedFile, LibraryFault>) -> Checked<L> {
    let mut report = LibraryReport {
        name: L::NAME,
        path: None,
        attempts_before_load: Vec::new(),
        versions: Vec::new(),
        faults: Vec::new(),
        other_copies: Vec::new(),
        source: None,
    };
    let OpenedFile {
        library,
        source,
        attempts_before_load,
    } = match opened {
        Ok(opened) => opened,
        Err(fault) => {
            report.faults.push(fault);
            return (report, None);
        }
    };
    report.path = library.path().map(Path::to_path_buf);
    report.source = Some(source);
    report.attempts_before_load = attempts_before_load;
    let functions = inspect::<L, _>(&library, &mut report);
    let bound = functions.map(|functions| BoundLibrary { functions, library });
    (report, bound)
}

/// A library file the system loader opened, as its report records it.
struct OpenedFile {
    library: OpenLibraryFile,
    /// Where the path it was opened from came from.
    source: LibrarySource,
    /// The candidates that failed to open before it, in order.
    attempts_before_load: Vec<LoadAttempt>,
}

/// Checks an open library through `resolver`. It adds its versions and
/// every fault to `report`, and returns its table when the library has no
/// fault.
fn inspect<L: NativeLibrary, R: SymbolResolver>(
    resolver: &R,
    report: &mut LibraryReport,
) -> Option<L::Functions> {
    let functions = L::Functions::resolve(resolver)
        .map_err(|missing| report.faults.extend(missing))
        .ok();
    let probed = L::probe_versions(resolver);
    report.versions.extend(probed.versions);
    report.faults.extend(probed.faults);
    functions.filter(|_| report.faults.is_empty())
}

/// Opens `L`'s file: the override that `read_variable` gives for its
/// variable, alone, or else the first of its search's candidates that the
/// system loader opens, with the attempts that failed before it.
fn open_file<L: NativeLibrary>(
    read_variable: impl Fn(&'static str) -> Option<OsString>,
    packaged: &PackagedLibraries,
) -> Result<OpenedFile, LibraryFault> {
    if let Some(path) = validate_override_path(L::VARIABLE, read_variable(L::VARIABLE))? {
        return open_override(L::VARIABLE, path).map(|library| OpenedFile {
            library,
            source: LibrarySource::Override,
            attempts_before_load: Vec::new(),
        });
    }
    let candidates = search_candidates::<L>(packaged);
    let sources: Vec<LibrarySource> = candidates
        .iter()
        .map(|candidate| candidate.source)
        .collect();
    let (library, attempts_before_load) = open_library_file(candidates)?;
    // The loader records one attempt per candidate before the one it opens.
    let source = sources[attempts_before_load.len()];
    Ok(OpenedFile {
        library,
        source,
        attempts_before_load,
    })
}

/// The paths to try for `L` without an override, each with its source: its
/// file among `packaged`, if any, then its file name for the system loader
/// to search for, then its default paths.
///
/// The packaged file comes first because the caller named it, and the
/// system loader's search never reaches a package's folder. The search
/// comes next, so the user's setup (`LD_LIBRARY_PATH`, a run path, the
/// loader's cache) decides which copy loads; the default paths serve an
/// install the search does not reach.
fn search_candidates<L: NativeLibrary>(packaged: &PackagedLibraries) -> Vec<Candidate> {
    let candidate = |path: &Path, source| Candidate {
        path: path.to_path_buf(),
        source,
    };
    L::packaged(packaged)
        .map(|path| candidate(path, LibrarySource::Packaged))
        .into_iter()
        .chain(std::iter::once(candidate(
            L::FILE_NAME.as_ref(),
            LibrarySource::SystemSearch,
        )))
        .chain(
            L::DEFAULTS
                .iter()
                .map(|path| candidate(path.as_ref(), LibrarySource::DefaultPath)),
        )
        .collect()
}

/// The other copies of `L` beside `loaded`, the absolute path of the copy
/// loaded: the files at its packaged path, if any, and its default paths
/// that are not `loaded` (links followed), each once, in that order. A copy
/// the system loader's search would find is not looked for: only the
/// loader knows where it searches.
fn other_copies<L: NativeLibrary>(loaded: &Path, packaged: &PackagedLibraries) -> Vec<PathBuf> {
    let loaded = loaded.canonicalize().ok();
    let named = L::packaged(packaged)
        .map(Path::to_path_buf)
        .into_iter()
        .chain(L::DEFAULTS.iter().map(PathBuf::from));
    let mut seen = Vec::new();
    let mut copies = Vec::new();
    for path in named {
        if !path.is_file() {
            continue;
        }
        let Ok(real) = path.canonicalize() else {
            continue;
        };
        if loaded.as_ref() != Some(&real) && !seen.contains(&real) {
            seen.push(real);
            copies.push(path);
        }
    }
    copies
}

/// The path an override variable names, if it is set.
///
/// It must be absolute, so that a relative name does not let the system
/// loader pick any copy on its search path. Whether a file is there is read
/// only if the loader fails to open it ([`open_override`]).
fn validate_override_path(
    variable: &'static str,
    value: Option<OsString>,
) -> Result<Option<PathBuf>, LibraryFault> {
    let Some(value) = value else {
        return Ok(None);
    };
    let path = PathBuf::from(value);
    if !path.is_absolute() {
        return Err(LibraryFault::InvalidOverride {
            variable,
            path,
            reason: "path must be absolute",
            loader_message: None,
        });
    }
    Ok(Some(path))
}

/// Opens the library at `path`, the override `variable` names.
///
/// It is the only path tried, so that a mistyped variable fails with its
/// name instead of loading another library. The path goes straight to the
/// system loader. Only if the loader fails is the file system read, to say
/// which mistake to fix: nothing there, something there that is not a file
/// (a symlink to a file is followed), or a path that cannot be inspected is
/// an invalid override; a file there that the loader refused, even one the
/// process cannot read, failed to load. Either fault keeps the loader's
/// message.
fn open_override(variable: &'static str, path: PathBuf) -> Result<OpenLibraryFile, LibraryFault> {
    let message = match open_path(&path) {
        Ok(library) => return Ok(library),
        Err(message) => message,
    };
    let reason = match std::fs::metadata(&path) {
        Ok(metadata) if metadata.is_file() => {
            return Err(LibraryFault::LoadFailed {
                attempt: LoadAttempt {
                    path,
                    source: LibrarySource::Override,
                    message,
                    found: Some(FoundAtPath::Something),
                },
            });
        }
        Ok(_) => "path must name a file",
        Err(error) => match error.kind() {
            ErrorKind::NotFound | ErrorKind::NotADirectory => "path does not exist",
            ErrorKind::PermissionDenied => "path cannot be inspected: permission denied",
            _ => "path cannot be inspected",
        },
    };
    Err(LibraryFault::InvalidOverride {
        variable,
        path,
        reason,
        loader_message: Some(message),
    })
}

/// What reading a library's versions found: each version read, and each
/// fault.
#[derive(Debug, Default)]
pub(crate) struct ProbedVersions {
    versions: Vec<Version>,
    faults: Vec<LibraryFault>,
}

impl ProbedVersions {
    /// Records `found`, the version of `component`, which is accepted only if
    /// it is the audited one, `audited`.
    fn audited(&mut self, component: AuditedComponent, found: i128, audited: i128) {
        self.reported(component.name(), found);
        if found != audited {
            self.faults.push(LibraryFault::UnsupportedVersion {
                component,
                found,
                supported: audited,
            });
        }
    }

    /// Records `found`, the version of `component`, for diagnostics only.
    fn reported(&mut self, component: &'static str, found: i128) {
        self.versions.push(Version {
            component,
            value: found,
        });
    }
}
