// Copyright (c) Microsoft Corporation.
// Licensed under the MIT License.

//! What opening and checking one library found: where it was loaded from,
//! the versions it reports, and every fault found in it.
//!
//! `libraries` opens and checks each library and fills its report.
//! Discovery collects the reports, one per library, in an
//! [`AvailabilityReport`](crate::AvailabilityReport).
//!
//! Each library at fault lists every fault its checks could find: the
//! variable, path, function or version at fault. So the user fixes their
//! installation in one pass. Only a fault before the library is open (an
//! invalid override, or a library not found, at a path the process cannot
//! access, or refused by the system loader) stops the checks of that
//! library.

use std::path::PathBuf;
use thiserror::Error;

/// What [`discover`](crate::discover) found of one library.
///
/// A library is usable when it has no fault. A library with a fault is
/// reported with what was found of it all the same: its path once it was
/// opened, and the versions read.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct LibraryReport {
    /// The library's name, for instance `cuTensorNet`.
    pub name: &'static str,
    /// The path it was loaded from; `None` when it was not loaded.
    pub path: Option<PathBuf>,
    /// The versions it reports, in the order they are read.
    pub versions: Vec<Version>,
    /// Every fault found, in the order found; empty when it is usable.
    pub faults: Vec<LibraryFault>,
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
    /// (a symlink to a file is followed), or the path cannot be read.
    #[error("invalid {variable} override `{}`: {reason}", .path.display())]
    InvalidOverride {
        variable: &'static str,
        path: PathBuf,
        reason: &'static str,
    },

    /// No candidate loaded, and none is a path where something exists.
    /// Each attempt keeps the system loader's message. For a bare file
    /// name, that message says whether no file of that name was found, or
    /// one was found and failed to load (docs/loading.md, "The steps of
    /// discovery").
    #[error("not found; tried {}", listed(.attempts))]
    NotFound { attempts: Vec<LoadAttempt> },

    /// A candidate path the process cannot access to see whether a file is
    /// there, for instance through a directory the process lacks the
    /// permission to search, or a symlink loop. Something is there, or
    /// perhaps is, so the later candidates are not tried. `tried_before`
    /// lists the candidates that failed before it.
    #[error(
        "cannot access `{}`: {}{}",
        .attempt.path.display(),
        .attempt.message,
        tried_first(.tried_before)
    )]
    InaccessiblePath {
        attempt: LoadAttempt,
        tried_before: Vec<LoadAttempt>,
    },

    /// A file of the library was found but the system loader refused it.
    /// For instance, it is not a library for this host, or a library it
    /// needs is missing. `tried_before` lists the candidates that failed
    /// before it.
    #[error(
        "failed to load `{}`: {}{}",
        .attempt.path.display(),
        .attempt.message,
        tried_first(.tried_before)
    )]
    LoadFailed {
        attempt: LoadAttempt,
        tried_before: Vec<LoadAttempt>,
    },

    /// The loaded library lacks a required function.
    #[error("missing required symbol {symbol}")]
    MissingRequiredSymbol { symbol: &'static str },

    /// A version is not the audited one. `component` names the version as
    /// in [`Version`].
    #[error("{component} version {found} is unsupported; supported: {supported}")]
    UnsupportedVersion {
        component: &'static str,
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

/// A candidate the system loader failed to open, in a [`LibraryFault`]
/// that lists the candidates tried.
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
}

/// Where a candidate path comes from, among those discovery tries in order
/// (README, "Where the libraries are looked for").
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum LibrarySource {
    /// The path the library's override variable names. While the variable
    /// is set, no other path is tried.
    Override,
    /// The library's file name, searched for by the system loader.
    SystemSearch,
    /// One of the absolute paths NVIDIA's packages install the library at.
    DefaultPath,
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

/// The candidates that failed before the one at fault, as the end of its
/// message; nothing when there were none.
fn tried_first(attempts: &[LoadAttempt]) -> String {
    if attempts.is_empty() {
        String::new()
    } else {
        format!("; tried first: {}", listed(attempts))
    }
}

#[cfg(test)]
mod tests;
