// Copyright (c) Microsoft Corporation.
// Licensed under the MIT License.

//! The C library as a stand-in for a library the tests need open: on Linux
//! with glibc it is always present, and it lacks every function of
//! cuTensorNet and the CUDA Runtime. The loader's and the setup check's
//! tests use it to control what loads without a GPU.

use super::{RemovePackage, packaged_path};
use crate::libraries::NativeLibrary;
use std::path::PathBuf;

/// `L`'s file, as a package installs it, linked to the C library: the
/// system loader opens it, and `L`'s functions are missing from it. So a
/// test that packages it controls what loads, and no search reaches the
/// host's installations. See [`packaged_path`].
pub(crate) fn packaged_c_library<L: NativeLibrary>(label: &str) -> (PathBuf, RemovePackage) {
    let (path, remove) = packaged_path::<L>(label);
    std::os::unix::fs::symlink(absolute_c_library(), &path).expect("the directory is writable");
    (path, remove)
}

/// The absolute path of the C library this process loaded, as glibc's
/// loader names it. Unlike a guess among the usual paths, it is a file the
/// loader opens on this host, whatever other architectures' C libraries
/// are installed.
pub(crate) fn absolute_c_library() -> PathBuf {
    super::stand_ins::glibc::always_present_library()
        .path()
        .expect("glibc's loader names the file")
        .to_path_buf()
}

/// The usual absolute paths of the C library, as a library's default
/// paths in tests.
pub(crate) const C_LIBRARY_PATHS: &[&str] = &[
    "/lib/x86_64-linux-gnu/libc.so.6",
    "/lib/aarch64-linux-gnu/libc.so.6",
    "/usr/lib/x86_64-linux-gnu/libc.so.6",
    "/usr/lib/aarch64-linux-gnu/libc.so.6",
    "/lib64/libc.so.6",
    "/usr/lib64/libc.so.6",
    "/usr/lib/libc.so.6",
];
