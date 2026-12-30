// Copyright (c) Microsoft Corporation.
// Licensed under the MIT License.

//! Helpers the crate's unit tests share. Each module's tests are in a
//! `tests.rs` beside it.
//!
//! None needs a GPU or NVIDIA's libraries:
//!
//! - The loader is driven through files that are not libraries, paths and
//!   file names with no file, and a resolver that hands out stand-in
//!   functions (`stand_ins`). The loader compiles for its tests on any Unix
//!   host, so they run off Linux x86-64 too.
//! - The CUDA algebra runs its real code against fake libraries, a test
//!   double of cuTensorNet and the CUDA Runtime that computes on the CPU
//!   (`src/engine/native_calls/fake_libraries.rs`), so its tests run on
//!   every host.
//!
//! Some tests need a library open, to check what discovery reports of it or
//! concludes from it. They open the C library instead, on Linux with glibc
//! only, where it is always present. They, and the loader's tests, rely on
//! the host's system loader. They run on Unix hosts only, as the loader
//! does.

pub(crate) mod stand_ins;

#[cfg(unix)]
use crate::libraries::NativeLibrary;
use std::fs;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

/// A path under the system's temporary directory that this call alone uses,
/// so that tests running in parallel, or one fixture built twice, never
/// share a file.
pub(crate) fn unique_temp_path(label: &str) -> PathBuf {
    static CALLS: AtomicU64 = AtomicU64::new(0);
    let call = CALLS.fetch_add(1, Ordering::Relaxed);
    std::env::temp_dir().join(format!(
        "qdk-cutensornet-test-{label}-{}-{call}",
        std::process::id()
    ))
}

/// Removes a file the test created, even when the test fails.
pub(crate) struct RemoveFile(pub(crate) PathBuf);

impl Drop for RemoveFile {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.0);
    }
}

/// Removes an empty directory the test created, even when the test fails.
pub(crate) struct RemoveDir(pub(crate) PathBuf);

impl Drop for RemoveDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir(&self.0);
    }
}

/// A file that exists and is not a shared object, removed when the guard
/// is dropped.
pub(crate) fn not_a_shared_object(label: &str) -> (PathBuf, RemoveFile) {
    let path = unique_temp_path(label);
    fs::write(&path, b"not an ELF shared object").expect("the temporary directory is writable");
    (path.clone(), RemoveFile(path))
}

/// Where a package would install `L`'s file: `L::FILE_NAME` in a new
/// directory of the test's own. Dropping the guard removes the directory,
/// with what the test puts at the path.
#[cfg(unix)]
pub(crate) fn packaged_path<L: NativeLibrary>(label: &str) -> (PathBuf, RemovePackage) {
    let directory = unique_temp_path(label);
    fs::create_dir(&directory).expect("the temporary directory is writable");
    let path = directory.join(L::FILE_NAME);
    (path.clone(), RemovePackage(path))
}

/// Removes a packaged file and its directory, even when the test fails.
#[cfg(unix)]
pub(crate) struct RemovePackage(PathBuf);

#[cfg(unix)]
impl Drop for RemovePackage {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.0);
        if let Some(directory) = self.0.parent() {
            let _ = fs::remove_dir(directory);
        }
    }
}

/// `L`'s file, as a package installs it, with contents that are not a
/// shared object: see [`packaged_path`].
#[cfg(unix)]
pub(crate) fn packaged_file<L: NativeLibrary>(label: &str) -> (PathBuf, RemovePackage) {
    let (path, remove) = packaged_path::<L>(label);
    fs::write(&path, b"not an ELF shared object").expect("the directory is writable");
    (path, remove)
}

/// `L`'s file, as a package installs it, linked to the C library: the
/// system loader opens it, and `L`'s functions are missing from it. So a
/// test that packages it controls what loads, and no search reaches the
/// host's installations. See [`packaged_path`].
#[cfg(all(target_os = "linux", target_env = "gnu"))]
pub(crate) fn packaged_c_library<L: NativeLibrary>(label: &str) -> (PathBuf, RemovePackage) {
    let (path, remove) = packaged_path::<L>(label);
    std::os::unix::fs::symlink(absolute_c_library(), &path).expect("the directory is writable");
    (path, remove)
}

/// The absolute path of the C library this process loaded, as glibc's
/// loader names it. Unlike a guess among the usual paths, it is a file the
/// loader opens on this host, whatever other architectures' C libraries
/// are installed.
#[cfg(all(target_os = "linux", target_env = "gnu"))]
pub(crate) fn absolute_c_library() -> PathBuf {
    crate::test_utils::stand_ins::glibc::always_present_library()
        .path()
        .expect("glibc's loader names the file")
        .to_path_buf()
}

/// The usual absolute paths of the C library, as a library's default
/// paths in tests.
#[cfg(all(target_os = "linux", target_env = "gnu"))]
pub(crate) const C_LIBRARY_PATHS: &[&str] = &[
    "/lib/x86_64-linux-gnu/libc.so.6",
    "/lib/aarch64-linux-gnu/libc.so.6",
    "/usr/lib/x86_64-linux-gnu/libc.so.6",
    "/usr/lib/aarch64-linux-gnu/libc.so.6",
    "/lib64/libc.so.6",
    "/usr/lib64/libc.so.6",
    "/usr/lib/libc.so.6",
];
