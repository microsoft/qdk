// Copyright (c) Microsoft Corporation.
// Licensed under the MIT License.

//! Asking glibc's loader which file it opened, so a library found by the
//! system loader's search is reported where the search found it. Its parent
//! declares it only on Linux with glibc, and names no file elsewhere.

use libloading::os::unix as unix_library;
use std::path::PathBuf;

/// The name the system loader gives the file it opened, so a report names
/// the copy in use: for a bare file name, the path the loader's search found
/// (from `LD_LIBRARY_PATH`, the loader's cache, or a system directory).
///
/// The current implementation asks glibc's `dlinfo` for the library's entry
/// in the loader's link map, the list of loaded objects, whose `l_name` is
/// the path the loader opened; an empty name is none. The handle leaves
/// `library` for the call and returns to it, because `libloading` lends no
/// raw handle otherwise.
pub(super) fn loaded_file(
    library: unix_library::Library,
) -> (unix_library::Library, Option<PathBuf>) {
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
#[repr(C)]
struct LinkMapPrefix {
    /// The difference between the addresses in the file and in memory.
    _l_addr: usize,
    /// The path the loader opened the object from.
    l_name: *const std::ffi::c_char,
}
