// Copyright (c) Microsoft Corporation.
// Licensed under the MIT License.

//! Helpers the crate's unit tests share. Each module's tests are in a
//! `tests.rs` beside it.
//!
//! None needs a GPU or NVIDIA's libraries. The loader is driven through
//! files that are not libraries, paths and file names with no file, and a
//! resolver that hands out stand-in functions (`stand_ins`). The loader
//! compiles for its tests on any Unix host, so they run off Linux x86-64
//! too.
//!
//! Some tests need a library open, to check what discovery reports of it or
//! concludes from it. They open the C library instead, on Linux with glibc
//! only, where it is always present. They, and the loader's tests, rely on
//! the host's system loader. They run on Unix hosts only, as the loader
//! does.

pub(crate) mod stand_ins;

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

/// Two links naming each other, and a directory with no permissions,
/// removed (the directory's permissions restored first) when the guard is
/// dropped.
pub(crate) fn unreadable_paths() -> (PathBuf, PathBuf, RemoveUnreadable) {
    use std::os::unix::fs::PermissionsExt;
    let (first, second) = (unique_temp_path("loop-a"), unique_temp_path("loop-b"));
    std::os::unix::fs::symlink(&second, &first).expect("the temporary directory is writable");
    std::os::unix::fs::symlink(&first, &second).expect("the temporary directory is writable");
    let locked_dir = unique_temp_path("locked-dir");
    fs::create_dir(&locked_dir).expect("the temporary directory is writable");
    fs::set_permissions(&locked_dir, fs::Permissions::from_mode(0o000))
        .expect("the test created the directory");
    let guard = RemoveUnreadable {
        links: [first.clone(), second],
        locked_dir: locked_dir.clone(),
    };
    (first, locked_dir, guard)
}

/// The guard `unreadable_paths` returns.
pub(crate) struct RemoveUnreadable {
    links: [PathBuf; 2],
    locked_dir: PathBuf,
}

impl Drop for RemoveUnreadable {
    fn drop(&mut self) {
        use std::os::unix::fs::PermissionsExt;
        for link in &self.links {
            let _ = fs::remove_file(link);
        }
        let _ = fs::set_permissions(&self.locked_dir, fs::Permissions::from_mode(0o700));
        let _ = fs::remove_dir(&self.locked_dir);
    }
}
