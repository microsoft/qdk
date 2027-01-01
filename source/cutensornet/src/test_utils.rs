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
//! concludes from it. They open the C library instead (`c_library`), on
//! Linux with glibc only, where it is always present. They, and the
//! loader's tests, rely on the host's system loader. They run on Unix hosts
//! only, as the loader does.

#[cfg(all(target_os = "linux", target_env = "gnu"))]
pub(crate) mod c_library;
pub(crate) mod stand_ins;

use crate::PackagedLibraries;
use crate::libraries::NativeLibrary;
use std::fs;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

/// The packaged files `files`, with no install command, as a packager
/// gives them to discovery.
pub(crate) fn packaged_libraries_for_tests(
    files: impl IntoIterator<Item = impl Into<PathBuf>>,
) -> PackagedLibraries {
    // SAFETY: a file discovery opens is one the loader refuses (not a
    // shared object), so nothing runs, or the C library or a link to it.
    // The test process has already loaded the C library, so opening it
    // again runs no initializer, and it exports none of the functions the
    // bindings name, so none is called with another ABI.
    unsafe { PackagedLibraries::from_files(files.into_iter().map(Into::into).collect()) }
}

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
pub(crate) fn packaged_path<L: NativeLibrary>(label: &str) -> (PathBuf, RemovePackage) {
    let directory = unique_temp_path(label);
    fs::create_dir(&directory).expect("the temporary directory is writable");
    let path = directory.join(L::FILE_NAME);
    (path.clone(), RemovePackage(path))
}

/// Removes a packaged file and its directory, even when the test fails.
pub(crate) struct RemovePackage(PathBuf);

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
pub(crate) fn packaged_file<L: NativeLibrary>(label: &str) -> (PathBuf, RemovePackage) {
    let (path, remove) = packaged_path::<L>(label);
    fs::write(&path, b"not an ELF shared object").expect("the directory is writable");
    (path, remove)
}
