// Copyright (c) Microsoft Corporation.
// Licensed under the MIT License.

//! Opening a native library file.
//!
//! [`open_library_file`] opens a library from the first of its candidate
//! paths the system loader opens. A candidate is an absolute path, or a
//! bare file name the system loader searches for. When none opens, it tells
//! apart a library not found, one at a path the process cannot access, and
//! one the system loader refused ([`LibraryFault`]'s `NotFound`,
//! `InaccessiblePath` and `LoadFailed`), each with every attempt and the
//! loader's message.

use super::function_table::SymbolResolver;
use crate::{LibraryFault, LibrarySource, LoadAttempt};
use libloading::{Library, os::unix as unix_library};
use std::path::{Path, PathBuf};

/// A library file the system loader opened, and the path it was opened
/// from. Dropping it closes the library.
pub(crate) struct OpenLibraryFile {
    path: PathBuf,
    library: Library,
}

impl OpenLibraryFile {
    /// The path the library was opened from.
    pub(crate) fn path(&self) -> &Path {
        &self.path
    }
}

impl SymbolResolver for OpenLibraryFile {
    unsafe fn resolve<T: Copy>(&self, symbol: &'static str) -> Option<T> {
        // SAFETY: by `resolve`'s contract, `T` is the function's pointer
        // type, so `Option<T>` reads a zero address as `None`, and the
        // caller keeps `self` alive while it uses the result.
        let resolved = unsafe { self.library.get::<Option<T>>(symbol.as_bytes()) }.ok()?;
        *resolved
    }
}

/// Opens the first of `candidates`, a library's paths in order, that the
/// system loader opens.
///
/// Each candidate goes straight to the system loader; the file system is
/// read only after the loader fails, to tell what to do next
/// ([`classify_failure`]). The loader's message is kept with each failed
/// candidate, never read: a library at fault lists every attempt.
pub(crate) fn open_library_file(
    candidates: Vec<Candidate>,
) -> Result<OpenLibraryFile, LibraryFault> {
    let mut attempts = Vec::new();
    for Candidate { path, source } in candidates {
        // SAFETY: opening a library runs its initialisers (and, when it is
        // closed, its finalisers) as foreign code. The candidate is one of a
        // `NativeLibrary`'s paths, a fixed name or an absolute path the user
        // set, whose initialisers are trusted. The `Library` lives in the
        // returned `OpenLibraryFile`, which callers keep while a resolved
        // pointer is live (`SymbolResolver::resolve`'s contract).
        let result = unsafe {
            unix_library::Library::open(
                Some(path.as_os_str()),
                unix_library::RTLD_NOW | unix_library::RTLD_LOCAL,
            )
        };
        let message = match result {
            Ok(opened) => {
                return Ok(OpenLibraryFile {
                    path,
                    library: opened.into(),
                });
            }
            Err(error) => error.to_string(),
        };
        let failure = classify_failure(&path);
        let attempt = LoadAttempt {
            path,
            source,
            message,
        };
        match failure {
            FailedCandidate::Skipped => attempts.push(attempt),
            FailedCandidate::Inaccessible => {
                return Err(LibraryFault::InaccessiblePath {
                    attempt,
                    tried_before: attempts,
                });
            }
            FailedCandidate::Refused => {
                return Err(LibraryFault::LoadFailed {
                    attempt,
                    tried_before: attempts,
                });
            }
        }
    }
    Err(LibraryFault::NotFound { attempts })
}

/// A path to give the system loader, and where it comes from, so a failed
/// attempt says why it was tried.
pub(crate) struct Candidate {
    /// An absolute path, or a bare file name the system loader searches for.
    pub(crate) path: PathBuf,
    /// Where the path comes from.
    pub(crate) source: LibrarySource,
}

/// What a candidate the system loader failed to open means for the search.
enum FailedCandidate {
    /// The next candidate is tried.
    Skipped,
    /// The library's fault is a path the process cannot access.
    Inaccessible,
    /// The library's fault is a file the loader refused.
    Refused,
}

/// What to do after the system loader failed to open `candidate`.
///
/// A bare file name is skipped whatever the failure: the loader alone knows
/// where it searched, and its message, kept with the attempt, says why.
/// An absolute path is skipped when nothing exists there, including when it
/// passes through a regular file as if it were a directory. Something there,
/// a directory for instance, was refused. A path the process cannot access
/// is reported rather than skipped: behind a directory the process lacks
/// the permission to search, a file is perhaps there; a symlink loop is a
/// link, not nothing.
///
/// It reads the file system only after the loader failed, so a candidate
/// the loader opens costs no other call, and nothing is checked before the
/// open that could change before it.
fn classify_failure(candidate: &Path) -> FailedCandidate {
    if !candidate.is_absolute() {
        return FailedCandidate::Skipped;
    }
    match candidate.try_exists() {
        // `try_exists` already reads `NotFound` as `Ok(false)`.
        Ok(false) => FailedCandidate::Skipped,
        Err(error) if error.kind() == std::io::ErrorKind::NotADirectory => FailedCandidate::Skipped,
        Ok(true) => FailedCandidate::Refused,
        Err(_) => FailedCandidate::Inaccessible,
    }
}

#[cfg(all(test, unix))]
mod tests;
