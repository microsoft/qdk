// Copyright (c) Microsoft Corporation.
// Licensed under the MIT License.

//! Opening a native library file.
//!
//! [`open_library_file`] opens a library from the first of its candidate
//! paths the system loader opens. A candidate is an absolute path, or a
//! bare file name the system loader searches for. When none opens, it tells
//! apart a file the system loader refused at an absolute path, a path the
//! process cannot access, and candidates that all failed with nothing at
//! their absolute paths ([`LibraryFault`]'s `LoadFailed`, `InaccessiblePath`
//! and `NoCandidateLoaded`), each with every attempt and the loader's
//! message. Why a bare file name failed (no file found, or one found that
//! failed to load) only that message says, so no fault claims it. When one
//! opens, the attempts before it are kept, and the path it reports is the
//! file the loader opened ([`loaded_path`]): a library found by the search
//! is reported where the search found it, which needs glibc's loader to
//! say. [`open_path`] opens one path, as `libraries` does for an override,
//! the only path tried.

use super::function_table::SymbolResolver;
use crate::{LibraryFault, LibrarySource, LoadAttempt};
use libloading::{Library, os::unix as unix_library};
use std::path::{Path, PathBuf};

/// A library file the system loader opened, and the file's path when known.
/// Dropping it closes the library.
pub(crate) struct OpenLibraryFile {
    /// `None` when the loader's search found it and no one says where.
    path: Option<PathBuf>,
    library: Library,
}

impl OpenLibraryFile {
    /// The path of the file the system loader opened: for a bare file name,
    /// where its search found it, which only glibc's loader tells; `None`
    /// when it does not.
    pub(crate) fn path(&self) -> Option<&Path> {
        self.path.as_deref()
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
/// system loader opens, with the attempts that failed before it.
///
/// Each candidate goes straight to the system loader; the file system is
/// read only after the loader fails, to tell what to do next
/// ([`classify_failure`]). The loader's message is kept with each failed
/// candidate, never read: a library at fault lists every attempt, and a
/// library that opens keeps those before it, so a copy that failed to load
/// is not silent.
pub(crate) fn open_library_file(
    candidates: Vec<Candidate>,
) -> Result<(OpenLibraryFile, Vec<LoadAttempt>), LibraryFault> {
    open_first(candidates, open_path)
}

/// [`open_library_file`] with `open` as the system loader, so the search's
/// rules can be checked against any answer a loader gives.
fn open_first<T>(
    candidates: Vec<Candidate>,
    mut open: impl FnMut(&Path) -> Result<T, String>,
) -> Result<(T, Vec<LoadAttempt>), LibraryFault> {
    let mut attempts = Vec::new();
    for Candidate { path, source } in candidates {
        let message = match open(&path) {
            Ok(library) => return Ok((library, attempts)),
            Err(message) => message,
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
    Err(LibraryFault::NoCandidateLoaded { attempts })
}

/// Asks the system loader to open `path`, an absolute path or a bare file
/// name it searches for. When it fails, the loader's message, as it gave
/// it.
pub(crate) fn open_path(path: &Path) -> Result<OpenLibraryFile, String> {
    // SAFETY: opening a library runs its initializers (and, when it is
    // closed, its finalizers) as foreign code. The path is one of a
    // `NativeLibrary`'s paths, a fixed name or an absolute path the user
    // set, whose initializers are trusted. The `Library` lives in the
    // returned `OpenLibraryFile`, which callers keep while a resolved
    // pointer is live (`SymbolResolver::resolve`'s contract).
    let opened = unsafe {
        unix_library::Library::open(
            Some(path.as_os_str()),
            unix_library::RTLD_NOW | unix_library::RTLD_LOCAL,
        )
    }
    .map_err(|error| error.to_string())?;
    let (opened, named) = loaded_file(opened);
    Ok(OpenLibraryFile {
        path: loaded_path(named, path),
        library: opened.into(),
    })
}

/// The path of the file the loader opened for `requested`, from the name
/// the loader gives it (`named`), if any.
///
/// An absolute name is the file opened. A relative name (from a relative
/// `LD_LIBRARY_PATH` entry) counts as none: the directory it was found
/// from is not recorded, and a library already loaded keeps that name
/// after the current directory changes, so no directory read now can
/// resolve it. Otherwise, an absolute `requested` is the file opened; a
/// bare file name found by the search is unresolved (`None`), rather than
/// presented as a file.
fn loaded_path(named: Option<PathBuf>, requested: &Path) -> Option<PathBuf> {
    match named {
        Some(name) if name.is_absolute() => Some(name),
        _ => requested.is_absolute().then(|| requested.to_path_buf()),
    }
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

/// The name the system loader gives the file it opened, so a report names
/// the copy in use: for a bare file name, the path the loader's search found
/// (from `LD_LIBRARY_PATH`, the loader's cache, or a system directory).
///
/// The current implementation asks glibc's `dlinfo` for the library's entry
/// in the loader's link map, the list of loaded objects, whose `l_name` is
/// the path the loader opened; an empty name is none. The handle leaves
/// `library` for the call and returns to it, because `libloading` lends no
/// raw handle otherwise.
#[cfg(all(target_os = "linux", target_env = "gnu"))]
fn loaded_file(library: unix_library::Library) -> (unix_library::Library, Option<PathBuf>) {
    use std::{ffi::CStr, os::unix::ffi::OsStrExt};

    let handle = library.into_raw();
    let mut entry: *const LinkMapPrefix = std::ptr::null();
    // SAFETY: `handle` is a live handle `dlopen` returned, and
    // `RTLD_DI_LINKMAP` writes one pointer, to a `struct link_map`, into
    // `entry`.
    let status = unsafe {
        libc::dlinfo(
            handle,
            libc::RTLD_DI_LINKMAP,
            (&raw mut entry).cast::<libc::c_void>(),
        )
    };
    let name = if status == 0 && !entry.is_null() {
        // SAFETY: on success, `entry` points to the loader's entry for
        // `handle`, which lives while the library is open; its `l_name` is
        // null or a NUL-terminated string the loader owns, copied before the
        // handle returns to its owner.
        unsafe {
            let l_name = (*entry).l_name;
            (!l_name.is_null()).then(|| CStr::from_ptr(l_name).to_bytes().to_vec())
        }
    } else {
        None
    };
    // SAFETY: `handle` came from `into_raw` above and was not closed.
    let library = unsafe { unix_library::Library::from_raw(handle) };
    let path = name
        .filter(|name| !name.is_empty())
        .map(|name| PathBuf::from(std::ffi::OsStr::from_bytes(&name)));
    (library, path)
}

/// The first fields of glibc's public `struct link_map` (`<link.h>`), the
/// only ones read. The `libc` crate does not declare it; glibc keeps these
/// fields first, as its ABI requires.
#[cfg(all(target_os = "linux", target_env = "gnu"))]
#[repr(C)]
struct LinkMapPrefix {
    /// The difference between the addresses in the file and in memory.
    _l_addr: usize,
    /// The path the loader opened the object from.
    l_name: *const std::ffi::c_char,
}

/// Without glibc's `dlinfo`, no name.
#[cfg(not(all(target_os = "linux", target_env = "gnu")))]
fn loaded_file(library: unix_library::Library) -> (unix_library::Library, Option<PathBuf>) {
    (library, None)
}

#[cfg(all(test, unix))]
mod tests;
