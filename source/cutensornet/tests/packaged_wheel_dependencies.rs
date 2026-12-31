// Copyright (c) Microsoft Corporation.
// Licensed under the MIT License.

//! Discovery of NVIDIA's wheels given as `PackagedLibraries`, in a process
//! of its own: that it opens the wheels' files, and where cuTENSOR and the
//! CUDA math libraries then load from.
//!
//! It exists so that `discover_with`'s promise is checked on the real
//! wheels. Discovery opens the two packaged files by their absolute paths,
//! but the system loader must find the libraries those depend on
//! (cuTENSOR, cuBLAS, …). The unit tests package links to the C library,
//! which needs none of them, so they cannot show it.
//!
//! It runs in two cases, each its own run of this binary. In both, neither
//! `LD_PRELOAD` nor an override variable may be set, and discovery must
//! open the two packaged files.
//! - **clean:** `LD_LIBRARY_PATH` is not set either, and every listed
//!   dependency loaded must lie under the wheel root;
//! - **competing:** another installation's directories are on
//!   `LD_LIBRARY_PATH`. The run records which root each listed dependency
//!   loaded from, and asserts nothing about it: a correct load may take
//!   some from each installation.
//!
//! It reads three variables:
//! - `QDK_TEST_PACKAGED_LIBRARIES`: the wheels' `libcudart.so.12` and
//!   `libcutensornet.so.2`, as absolute paths separated by `:`;
//! - `QDK_TEST_WHEEL_ROOT`: the environment's `site-packages`, under which
//!   the wheels install (cuTENSOR's under `cutensor/`, the others under
//!   `nvidia/`), in both cases;
//! - `QDK_TEST_COMPETING_ROOT`: the competing installation's directory, set
//!   only in the competing case, which it marks.
//!
//! The paths must not contain `:`, which separates the files, nor a
//! newline, which the kernel escapes in the map of loaded files.
//!
//! It needs the wheels installed, not a GPU: discovery runs no GPU work.
//! So it is ignored in CI; run it with `--ignored` on such a host. The
//! libraries load only on Linux on x86-64, the platform they were audited
//! on.

#![cfg(all(target_os = "linux", target_arch = "x86_64"))]

use qdk_cutensornet::{LibrarySource, PackagedLibraries, discover_with};
use std::collections::BTreeSet;
use std::env;
use std::ffi::OsString;
use std::os::unix::ffi::{OsStrExt, OsStringExt};
use std::path::{Path, PathBuf};

const PACKAGED_LIBRARIES: &str = "QDK_TEST_PACKAGED_LIBRARIES";
const WHEEL_ROOT: &str = "QDK_TEST_WHEEL_ROOT";
const COMPETING_ROOT: &str = "QDK_TEST_COMPETING_ROOT";

/// The override variables, as the README's table names them: either one
/// would make discovery skip the packaged file of its library.
const OVERRIDES: [&str; 2] = ["QDK_CUDART_LIBRARY", "QDK_CUTENSORNET_LIBRARY"];

/// The libraries discovery opens, with the file name a packaged file of
/// each has.
const OPENED: [(&str, &str); 2] = [
    ("CUDA Runtime", "libcudart.so.12"),
    ("cuTensorNet", "libcutensornet.so.2"),
];

/// The start of the file name of each library that NVIDIA ships in a wheel
/// `cutensornet-cu12` 2.13 installs beside its own: cuTENSOR
/// (`cutensor-cu12`), then the CUDA math libraries (`nvidia-cublas-cu12`,
/// `nvidia-cusolver-cu12`, `nvidia-cusparse-cu12`) and the JIT linker they
/// load (`nvidia-nvjitlink-cu12`). Each ends in `.so` so that `libcutensor`
/// does not match `libcutensornet`.
const DEPENDENCY_PREFIXES: [&str; 6] = [
    "libcutensor.so",
    "libcublas.so",
    "libcublasLt.so",
    "libcusolver.so",
    "libcusparse.so",
    "libnvJitLink.so",
];

/// With the wheels' two files given as `PackagedLibraries`, discovery opens
/// those files and cuTENSOR is loaded. When nothing competes (the clean
/// case), cuTENSOR and each CUDA math library of [`DEPENDENCY_PREFIXES`]
/// that loaded did so from under the wheel root, which shows the loader
/// finds them with no `LD_LIBRARY_PATH`. In the competing case, it only
/// records which root each loaded from.
#[test]
#[ignore = "requires NVIDIA's wheels and the variables of this file's header"]
fn packaged_wheels_open_and_listed_dependencies_load_from_the_wheels_when_nothing_competes() {
    let competing_root = env::var_os(COMPETING_ROOT).map(|root| canonical(Path::new(&root)));
    check_environment(competing_root.is_some());
    let files: Vec<PathBuf> = env::split_paths(&required(PACKAGED_LIBRARIES)).collect();
    let wheel_root = canonical(Path::new(&required(WHEEL_ROOT)));

    // SAFETY: the files are those of NVIDIA's wheels the test's runner
    // installed, so each file discovery may open is the NVIDIA library of
    // its file name, and the libraries its opening loads are the ones those
    // wheels ship, the competing installation the runner chose, or the
    // system's, whose initializers and finalizers are sound to run.
    let packaged = unsafe { PackagedLibraries::from_files(files.clone()) };
    let availability = discover_with(&packaged).expect("the wheels' libraries are discovered");
    println!("{:#?}", availability.report());
    for (name, file_name) in OPENED {
        let report = availability
            .report()
            .library(name)
            .expect("discovery opens each library");
        let file = files
            .iter()
            .find(|file| file.file_name().is_some_and(|given| given == file_name))
            .unwrap_or_else(|| panic!("{PACKAGED_LIBRARIES} names no `{file_name}`"));
        assert_eq!(report.source, Some(LibrarySource::Packaged), "{name}");
        assert_eq!(report.path.as_deref(), Some(file.as_path()), "{name}");
    }

    let loaded = loaded_shared_objects();
    println!("Shared objects loaded:");
    for object in &loaded {
        println!("  {}", object.display());
    }
    let dependencies: Vec<&PathBuf> = loaded.iter().filter(|o| is_dependency(o)).collect();
    assert!(
        dependencies.iter().any(|o| has_prefix(o, "libcutensor.so")),
        "cuTensorNet loaded with no cuTENSOR: {loaded:#?}"
    );
    match competing_root {
        Some(competing_root) => {
            println!("Listed dependencies, by the root they loaded from:");
            for dependency in dependencies {
                let root = origin(dependency, &wheel_root, &competing_root);
                println!("  {root}: {}", dependency.display());
            }
        }
        None => {
            for dependency in dependencies {
                assert!(
                    dependency.starts_with(&wheel_root),
                    "`{}` is not under {WHEEL_ROOT} (`{}`)",
                    dependency.display(),
                    wheel_root.display()
                );
            }
        }
    }
}

/// The label of the root `path` loaded from: `wheel`, `competing` or
/// `neither`. When both roots hold it, the competing installation lies
/// inside the wheel root (a `torch/lib` under `site-packages`) or the
/// reverse, so the more specific root, the longer one, names it.
fn origin(path: &Path, wheel_root: &Path, competing_root: &Path) -> &'static str {
    [("wheel", wheel_root), ("competing", competing_root)]
        .into_iter()
        .filter(|(_, root)| path.starts_with(root))
        .max_by_key(|(_, root)| root.components().count())
        .map_or("neither", |(label, _)| label)
}

/// Fails, naming the variable, when the environment does not match the
/// case: an override would bypass the packaged files, `LD_PRELOAD` would
/// load libraries before discovery, and in the clean case
/// `LD_LIBRARY_PATH` would let another installation answer.
fn check_environment(competing: bool) {
    for variable in OVERRIDES {
        assert!(
            env::var_os(variable).is_none(),
            "unset {variable}: it bypasses the packaged file"
        );
    }
    assert!(
        env::var_os("LD_PRELOAD").is_none(),
        "unset LD_PRELOAD: it loads libraries before discovery"
    );
    let search_path_set = env::var_os("LD_LIBRARY_PATH").is_some();
    if competing {
        assert!(
            search_path_set,
            "set LD_LIBRARY_PATH to the competing installation, \
             as {COMPETING_ROOT} is set"
        );
    } else {
        assert!(
            !search_path_set,
            "unset LD_LIBRARY_PATH, \
             or set {COMPETING_ROOT} for the competing case"
        );
    }
}

/// The value of `variable`, which the run must set.
fn required(variable: &str) -> OsString {
    env::var_os(variable).unwrap_or_else(|| panic!("set {variable}, as this file's header says"))
}

/// `path` with every link resolved, as the process's map of its memory
/// names the files it loaded.
fn canonical(path: &Path) -> PathBuf {
    std::fs::canonicalize(path)
        .unwrap_or_else(|error| panic!("`{}` cannot be resolved: {error}", path.display()))
}

/// The shared objects this process has loaded, as the kernel's map of its
/// memory lists them: each mapping's path, from its first `/`. The map is
/// read as bytes, since a path need not be UTF-8.
fn loaded_shared_objects() -> BTreeSet<PathBuf> {
    let maps = std::fs::read("/proc/self/maps").expect("Linux lists the mappings");
    maps.split(|&byte| byte == b'\n')
        .filter_map(|line| {
            let start = line.iter().position(|&byte| byte == b'/')?;
            Some(PathBuf::from(OsString::from_vec(line[start..].to_vec())))
        })
        .filter(|path| {
            path.file_name()
                .is_some_and(|name| name.as_bytes().windows(3).any(|part| part == b".so"))
        })
        .collect()
}

/// Whether `path` is the file of a library in [`DEPENDENCY_PREFIXES`].
fn is_dependency(path: &Path) -> bool {
    DEPENDENCY_PREFIXES
        .iter()
        .any(|prefix| has_prefix(path, prefix))
}

/// Whether `path`'s file name starts with `prefix`.
fn has_prefix(path: &Path, prefix: &str) -> bool {
    path.file_name()
        .is_some_and(|name| name.as_bytes().starts_with(prefix.as_bytes()))
}
