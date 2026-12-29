// Copyright (c) Microsoft Corporation.
// Licensed under the MIT License.

//! Opening a native library file.
//!
//! [`open_library_file`] opens a library from the first of its candidate
//! paths the system loader opens. A candidate is an absolute path, or a
//! bare file name the system loader searches for. Only a candidate that
//! loads ends the search: each failure is kept as an attempt, with the
//! loader's message and, at an absolute path, what was there
//! ([`FoundAtPath`](crate::FoundAtPath)). When none opens, the library's
//! one fault, `NoCandidateLoaded`, lists every attempt. Why a bare file
//! name failed (no file found, or one found that failed to load) only the
//! loader's message says, so no fault claims it. When one opens, the
//! attempts before it are kept, and the path it reports is the file the
//! loader opened ([`loaded_path`]): a library found by the search is
//! reported where the search found it, which needs glibc's loader to say.
//! [`open_path`] opens one path, as `libraries` does for an override, the
//! only path tried.

#[cfg(all(test, unix))]
mod tests;

use super::function_table::SymbolResolver;
use crate::{FoundAtPath, LibraryFault, LibrarySource, LoadAttempt};
use libloading::{Library, os::unix as unix_library};
use std::path::{Path, PathBuf};

/// A library file the system loader opened, and the file's path when known.
/// Dropping it closes the library.
pub(crate) struct OpenLibraryFile {
    /// `None` when the system loader found the file by its bare name and gave
    /// no absolute path for it (`dlinfo` failed, or named it relatively).
    path: Option<PathBuf>,
    library: Library,
}

impl OpenLibraryFile {
    /// The path of the file the system loader opened: an absolute path as
    /// requested, or, for a bare file name, the absolute path the loader
    /// gives for the file it found. `None` when it gives none (`dlinfo`
    /// failed, or named the file relatively).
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
/// read only after the loader fails, to record what was at the path
/// ([`found_at`]). A failed candidate never ends the search, so a broken or
/// unreadable copy at one path does not hide a working one at the next.
/// The loader's message is kept with each failed candidate, never read: a
/// library at fault lists every attempt, and a library that opens keeps
/// those before it, so a copy that failed to load is not silent.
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
        match open(&path) {
            Ok(library) => return Ok((library, attempts)),
            Err(message) => attempts.push(LoadAttempt {
                found: found_at(&path),
                path,
                source,
                message,
            }),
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

/// What was at `candidate` when the system loader failed to open it, read
/// then, so a candidate the loader opens costs no other call. `None` for a
/// bare file name: the loader alone knows where it searched, and its
/// message says what it found.
///
/// A path that passes through a regular file as if it were a directory
/// holds nothing. A path that cannot be inspected (behind a directory the
/// process lacks the permission to search, at a symlink loop) may hold a
/// copy, so it is not read as nothing.
fn found_at(candidate: &Path) -> Option<FoundAtPath> {
    if !candidate.is_absolute() {
        return None;
    }
    Some(match candidate.try_exists() {
        // `try_exists` already reads `NotFound` as `Ok(false)`.
        Ok(false) => FoundAtPath::Nothing,
        Err(error) if error.kind() == std::io::ErrorKind::NotADirectory => FoundAtPath::Nothing,
        Ok(true) => FoundAtPath::Something,
        Err(_) => FoundAtPath::CannotInspect,
    })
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
