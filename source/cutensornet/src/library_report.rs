// Copyright (c) Microsoft Corporation.
// Licensed under the MIT License.

//! What opening and checking one library found: where it was loaded from,
//! the versions it reports, every fault found in it, the other copies
//! visible beside it, and where the copy loaded was found.
//!
//! `libraries` opens and checks each library and fills its report.
//! Discovery collects the reports, one per library, in an
//! [`AvailabilityReport`](crate::AvailabilityReport). The report is public
//! on every platform, so it sits beside `libraries`, which compiles only
//! where the libraries can load.
//!
//! Each library at fault lists every fault its checks could find: the
//! variable, path, function or version at fault. So one discovery reports
//! them all. Only a fault before the library is open (an invalid override,
//! an override's file the system loader refused, or a search in which every
//! path failed to load) stops the checks of that library.

#[cfg(test)]
mod tests;

use std::path::PathBuf;
use thiserror::Error;

/// What [`discover`](crate::discover) or
/// [`discover_with`](crate::discover_with) found of one library.
///
/// A library is usable when it has no fault. A library with a fault is
/// reported with what was found of it all the same: its path once it was
/// opened, and the versions read.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct LibraryReport {
    /// The library's name, for instance `cuTensorNet`.
    pub name: &'static str,
    /// The path of the file the system loader opened. `None` when it was
    /// not loaded, or when the system loader found the file by its bare
    /// name and gave no absolute path for it (`dlinfo` failed, or named it
    /// relatively).
    pub path: Option<PathBuf>,
    /// The candidates the system loader failed to open before it opened
    /// this library's file, in order, each with its message: for instance
    /// a copy its search found that failed to load, before a default path
    /// loaded. Empty when the first candidate loaded, or when none did: the
    /// fault then lists them.
    pub attempts_before_load: Vec<LoadAttempt>,
    /// The versions it reports, in the order they are read.
    pub versions: Vec<Version>,
    /// Every fault found, in the order found; empty when it is usable.
    pub faults: Vec<LibraryFault>,
    /// Other copies of the library at its packaged file and default paths,
    /// not loaded, for instance a packaged copy beside an override. They
    /// matter because two copies can differ in version, or in the
    /// dependencies found beside them, without the user knowing which one
    /// a process loads. Copies the system loader's search would find are
    /// not listed. Empty when it was not loaded, or when its `path` is
    /// `None`, since the copy loaded is then not known.
    pub other_copies: Vec<PathBuf>,
    /// Where the copy loaded was found. `None` when none loaded; a fault
    /// then lists each path tried, with its source.
    pub source: Option<LibrarySource>,
}

impl LibraryReport {
    /// The version of `component`, if it was read.
    #[must_use]
    pub fn version(&self, component: &str) -> Option<i128> {
        self.versions
            .iter()
            .find(|version| version.component == component)
            .map(|version| version.value)
    }
}

/// One version a library reports, as the library encodes it.
///
/// Each library's module says which versions it reads (README,
/// "Versions").
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Version {
    /// What the version is of.
    pub component: &'static str,
    /// The version, as reported: `12090` is CUDA 12.9 and `21300` is
    /// cuTensorNet 2.13.0.
    pub value: i128,
}

/// One thing wrong with one library, in its [`LibraryReport`].
#[derive(Clone, Debug, Eq, Error, PartialEq)]
pub enum LibraryFault {
    /// The library's override variable is not an absolute path to a file
    /// (a symlink to a file is followed), or the path cannot be inspected,
    /// so whether a file is there is not known. A file there that the
    /// process cannot read is not this fault: the loader fails on it, and
    /// it is a `LoadFailed`. `loader_message` is the system loader's
    /// message when the path was given to it, which only an absolute path
    /// is.
    #[error(
        "invalid {variable} override `{}`: {reason}{}",
        .path.display(),
        loader_said(.loader_message.as_deref())
    )]
    InvalidOverride {
        variable: &'static str,
        path: PathBuf,
        reason: &'static str,
        loader_message: Option<String>,
    },

    /// No candidate loaded: the system loader failed to open each, the
    /// packaged file if any, the search's file name and every default
    /// path. Each attempt keeps its source, the system loader's message
    /// and, at an absolute path, what was found there. For a file name the
    /// loader searched for, only that message says whether it found no
    /// file or found one that failed to load (a library it needs missing,
    /// for instance), so this fault claims neither (docs/loading.md, "The
    /// steps of discovery").
    #[error("no candidate loaded; tried {}", listed(.attempts))]
    NoCandidateLoaded { attempts: Vec<LoadAttempt> },

    /// The file the library's override names was found, but the system
    /// loader refused it. For instance, it is not a library for this host,
    /// or a library it needs is missing. No other candidate is tried.
    #[error(
        "failed to load `{}`: {}",
        .attempt.path.display(),
        .attempt.message
    )]
    LoadFailed { attempt: LoadAttempt },

    /// The loaded library lacks a required function.
    #[error("missing required symbol {symbol}")]
    MissingRequiredSymbol { symbol: &'static str },

    /// A version is not the audited one. `found` and `supported` are as the
    /// library reports them. The message shows each also as people write
    /// it, for instance "found CUDA Runtime 12.8 (12080); requires 12.9
    /// (12090)", or labels a value that is no version in its encoding
    /// invalid.
    #[error("{}", unsupported_version(*component, *found, *supported))]
    UnsupportedVersion {
        component: AuditedComponent,
        found: i128,
        supported: i128,
    },

    /// A call that reads a version failed, with the library's status and
    /// message. Today only the CUDA Runtime's calls can fail.
    #[error("{component} version probe failed with status {status}: {message}")]
    VersionProbeFailed {
        component: &'static str,
        status: u32,
        message: String,
    },
}

/// A candidate the system loader failed to open: in a [`LibraryFault`]
/// that lists the candidates tried, or among a loaded library's
/// [`LibraryReport::attempts_before_load`].
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct LoadAttempt {
    /// The path, or the bare file name, given to the system loader.
    pub path: PathBuf,
    /// Where the candidate comes from, so a caller can tell an override
    /// from the system loader's search or a default path without reading
    /// the path.
    pub source: LibrarySource,
    /// The system loader's message, as it gave it.
    pub message: String,
    /// What was at the path when the loader failed, so a caller can tell a
    /// copy to install from one to repair. `None` for a bare file name: the
    /// loader alone knows where it searched, and its message says what it
    /// found.
    pub found: Option<FoundAtPath>,
}

/// What an absolute candidate's path held when the system loader failed to
/// open it, read from the file system after the failure.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum FoundAtPath {
    /// Nothing: the path does not exist, or passes through a regular file
    /// as if it were a directory.
    Nothing,
    /// Something existed at the path when it was inspected after the
    /// failed load: a file or a directory, for instance. The loader's
    /// message, not this value, says why the load failed.
    Something,
    /// The path cannot be inspected, so whether something is there is not
    /// known: for instance behind a directory the process lacks the
    /// permission to search, or at a symlink loop.
    CannotInspect,
}

/// Where a candidate path comes from, among those discovery tries in order
/// (README, "Where the libraries are looked for").
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum LibrarySource {
    /// The path the library's override variable names. While the variable
    /// is set, no other path is tried.
    Override,
    /// The library's file among the
    /// [`PackagedLibraries`](crate::PackagedLibraries) the caller gave.
    Packaged,
    /// The library's file name, searched for by the system loader.
    SystemSearch,
    /// One of the absolute paths NVIDIA's packages install the library at.
    DefaultPath,
}

/// A version that discovery requires to be the audited one, named by its
/// component. A caller tells the components apart by it, without reading
/// the message, for instance to say which library to install.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum AuditedComponent {
    /// The CUDA Runtime's version.
    CudaRuntime,
    /// cuTensorNet's version.
    CuTensorNet,
    /// The version of the CUDA Runtime that cuTensorNet was built against.
    CuTensorNetCudaRuntime,
}

impl AuditedComponent {
    /// The component of its [`Version`] in its library's report, for
    /// instance `cuTensorNet's CUDA Runtime`.
    #[must_use]
    pub fn name(self) -> &'static str {
        match self {
            Self::CudaRuntime => "CUDA Runtime",
            Self::CuTensorNet => "cuTensorNet",
            Self::CuTensorNetCudaRuntime => "cuTensorNet's CUDA Runtime",
        }
    }

    /// How its library writes its version.
    pub(crate) fn encoding(self) -> VersionEncoding {
        match self {
            Self::CudaRuntime | Self::CuTensorNetCudaRuntime => VersionEncoding::Cuda,
            Self::CuTensorNet => VersionEncoding::CuTensorNet,
        }
    }
}

/// The attempts of a [`LibraryFault`], each with its path in backticks and
/// the loader's message.
fn listed(attempts: &[LoadAttempt]) -> String {
    attempts
        .iter()
        .map(|attempt| format!("`{}` ({})", attempt.path.display(), attempt.message))
        .collect::<Vec<_>>()
        .join(", ")
}

/// The system loader's message about an override, as the end of its
/// fault's message; nothing when the path was not given to the loader.
fn loader_said(message: Option<&str>) -> String {
    message
        .map(|message| format!(" ({message})"))
        .unwrap_or_default()
}

/// The message of a [`LibraryFault::UnsupportedVersion`]: which version, as
/// found and as required, each readable and as reported.
fn unsupported_version(component: AuditedComponent, found: i128, supported: i128) -> String {
    let shown = |value| component.encoding().shown(value);
    let found = match component {
        AuditedComponent::CuTensorNetCudaRuntime => {
            format!(
                "cuTensorNet was built against CUDA Runtime {}",
                shown(found)
            )
        }
        AuditedComponent::CudaRuntime | AuditedComponent::CuTensorNet => {
            format!("found {} {}", component.name(), shown(found))
        }
    };
    format!("{found}; requires {}", shown(supported))
}

/// How a library writes a version as one integer. It exists so that the
/// crate's messages show a version as people write it, beside the integer
/// the library reports.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum VersionEncoding {
    /// CUDA's `1000·major + 10·minor`: `12090` is 12.9. The CUDA Runtime
    /// and driver report their versions so, and cuTensorNet the CUDA
    /// Runtime it was built against.
    Cuda,
    /// cuTensorNet's `10000·major + 100·minor + patch`: `21300` is 2.13.0.
    CuTensorNet,
}

impl VersionEncoding {
    /// `value` as people write it: `major.minor` for CUDA (`12.9`), and
    /// `major.minor.patch` for cuTensorNet (`2.13.0`). `None` when `value`
    /// is not a version in this encoding: negative, or for CUDA, not a
    /// multiple of 10.
    pub(crate) fn readable(self, value: i128) -> Option<String> {
        match self {
            Self::Cuda => (value >= 0 && value % 10 == 0)
                .then(|| format!("{}.{}", value / 1000, value % 1000 / 10)),
            Self::CuTensorNet => (value >= 0)
                .then(|| format!("{}.{}.{}", value / 10_000, value / 100 % 100, value % 100)),
        }
    }

    /// `value` for a message: as people write it, then as reported
    /// (`12.9 (12090)`), or as reported and labeled invalid
    /// (`12095 (invalid)`).
    pub(crate) fn shown(self, value: i128) -> String {
        match self.readable(value) {
            Some(readable) => format!("{readable} ({value})"),
            None => format!("{value} (invalid)"),
        }
    }
}
