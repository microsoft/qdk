// Copyright (c) Microsoft Corporation.
// Licensed under the MIT License.

//! The shared rules that need a real library open: glibc's C library stands
//! in for an NVIDIA library, and glibc's loader names the file it opened.
//! Its parent declares it only on Linux with glibc.

use super::{packaged, sourced};
use crate::test_utils::stand_ins::glibc::{ALWAYS_PRESENT_LIBRARY, always_present_library};
use crate::test_utils::{
    RemoveFile, not_a_shared_object, packaged_file, packaged_path, unique_temp_path,
};
use crate::{
    LibraryFault, LibrarySource, LoadAttempt, PackagedLibraries,
    libraries::function_table::{FunctionTable, SymbolResolver, resolve_required},
    libraries::{
        NativeLibrary, OpenedFile, ProbedVersions, check_opened, open, open_file, other_copies,
        search_candidates,
    },
};
use std::ffi::OsString;
use std::path::{Path, PathBuf};

/// A user sets the variable to the library's path in their installation,
/// or to a link to it: installations name a library by a link to its
/// versioned file (`libcudart.so.12` is a link). Either is loaded.
#[test]
fn an_absolute_path_to_a_library_or_a_link_to_one_is_the_override() {
    let file = always_present_library()
        .path()
        .expect("glibc's loader names the file")
        .to_path_buf();
    let link = unique_temp_path("link-to-library");
    std::os::unix::fs::symlink(&file, &link).expect("the temporary directory is writable");
    let _remove = RemoveFile(link.clone());
    for path in [file, link] {
        let read_variable = |_: &'static str| Some(OsString::from(&path));
        let opened =
            open_file::<OpenedWithoutItsFunction>(read_variable, &PackagedLibraries::default())
                .map(drop);
        assert!(
            opened.is_ok(),
            "{} is a library: {opened:?}",
            path.display()
        );
    }
}

/// A library that the system loader opens but that lacks a function: the C
/// library, standing in for an NVIDIA library, and a function it does not
/// export.
struct OpenedWithoutItsFunction;

struct AbsentFunctionTable;

impl FunctionTable for AbsentFunctionTable {
    fn resolve<R: SymbolResolver>(resolver: &R) -> Result<Self, Vec<LibraryFault>> {
        let mut missing = Vec::new();
        resolve_required::<R, unsafe extern "C" fn()>(
            resolver,
            &mut missing,
            "qdk_cutensornet_test_absent_function",
        );
        if missing.is_empty() {
            Ok(Self)
        } else {
            Err(missing)
        }
    }
}

impl NativeLibrary for OpenedWithoutItsFunction {
    const NAME: &'static str = "C library";
    const VARIABLE: &'static str = "QDK_CUTENSORNET_TEST_UNSET_VARIABLE";
    const FILE_NAME: &'static str = ALWAYS_PRESENT_LIBRARY;
    const DEFAULTS: &'static [&'static str] = &[];
    type Functions = AbsentFunctionTable;

    fn probe_versions<R: SymbolResolver>(_resolver: &R) -> ProbedVersions {
        ProbedVersions::default()
    }
}

/// A library that was opened is reported with the path of the file the
/// system loader opened, whatever its faults, so the user sees which copy
/// is at fault.
#[test]
fn an_opened_library_at_fault_is_reported_with_its_path() {
    let (report, bound) = open::<OpenedWithoutItsFunction>(|_| None, &PackagedLibraries::default());
    assert!(bound.is_none(), "the library lacks a required function");
    assert_eq!(report.path.as_deref(), always_present_library().path());
    assert_eq!(
        report.faults,
        [LibraryFault::MissingRequiredSymbol {
            symbol: "qdk_cutensornet_test_absent_function"
        }]
    );
}

/// The report of a library opened after failed candidates keeps their
/// attempts beside the path it was opened from, so a broken copy the
/// system loader's search found is not silent.
#[test]
fn an_opened_library_keeps_the_attempts_before_it() {
    let failed = LoadAttempt {
        path: PathBuf::from("libcudart.so.12"),
        source: LibrarySource::SystemSearch,
        message: "libcublasLt.so.12: cannot open shared object file".to_owned(),
        found: None,
    };
    let (report, _) = check_opened::<OpenedWithoutItsFunction>(Ok(OpenedFile {
        library: always_present_library(),
        source: LibrarySource::SystemSearch,
        attempts_before_load: vec![failed.clone()],
    }));
    assert_eq!(report.path.as_deref(), always_present_library().path());
    assert_eq!(report.attempts_before_load, [failed]);
}

/// The C library, with a default path, `/bin/sh`, an absolute file every
/// Unix has, standing in for another copy of it.
struct OpenedBesideAnotherFile;

impl NativeLibrary for OpenedBesideAnotherFile {
    const NAME: &'static str = "C library";
    const VARIABLE: &'static str = "QDK_CUTENSORNET_TEST_UNSET_VARIABLE";
    const FILE_NAME: &'static str = ALWAYS_PRESENT_LIBRARY;
    const DEFAULTS: &'static [&'static str] = &["/bin/sh"];
    type Functions = AbsentFunctionTable;

    fn probe_versions<R: SymbolResolver>(_resolver: &R) -> ProbedVersions {
        ProbedVersions::default()
    }
}

/// A library that was opened reports the other copies its paths make
/// visible beside it, whatever its faults, so the setup check can warn of
/// them.
#[test]
fn an_opened_library_reports_the_other_copies_beside_it() {
    let (report, _) = open::<OpenedBesideAnotherFile>(|_| None, &PackagedLibraries::default());
    assert_eq!(
        report.path.as_deref(),
        always_present_library().path(),
        "the file name opens"
    );
    assert_eq!(report.other_copies, [PathBuf::from("/bin/sh")]);
}

/// The absolute path of the C library on this host, at one of the paths
/// distributions install it at.
fn absolute_c_library() -> PathBuf {
    C_LIBRARY_PATHS
        .iter()
        .map(PathBuf::from)
        .find(|path| path.is_file())
        .expect("the C library is at one of the usual paths")
}

/// The usual absolute paths of the C library, of which `absolute_c_library`
/// finds the one on this host.
const C_LIBRARY_PATHS: &[&str] = &[
    "/lib/x86_64-linux-gnu/libc.so.6",
    "/lib/aarch64-linux-gnu/libc.so.6",
    "/usr/lib/x86_64-linux-gnu/libc.so.6",
    "/usr/lib/aarch64-linux-gnu/libc.so.6",
    "/lib64/libc.so.6",
    "/usr/lib64/libc.so.6",
    "/usr/lib/libc.so.6",
];

/// The C library at its usual absolute paths only, standing in for a
/// library the system loader's search does not find but that one of its
/// default paths holds.
struct LoadedAtADefaultPath;

impl NativeLibrary for LoadedAtADefaultPath {
    const NAME: &'static str = "C library";
    const VARIABLE: &'static str = "QDK_CUTENSORNET_TEST_UNSET_VARIABLE";
    const FILE_NAME: &'static str = "libqdk_cutensornet_test_absent.so";
    const DEFAULTS: &'static [&'static str] = C_LIBRARY_PATHS;
    type Functions = AbsentFunctionTable;

    fn probe_versions<R: SymbolResolver>(_resolver: &R) -> ProbedVersions {
        ProbedVersions::default()
    }
}

/// A library whose one default path is an absolute file, the shell,
/// standing in for a copy at a default path.
struct ShellAtItsDefaultPath;

impl NativeLibrary for ShellAtItsDefaultPath {
    const NAME: &'static str = "shell";
    const VARIABLE: &'static str = "QDK_CUTENSORNET_TEST_UNSET_VARIABLE";
    const FILE_NAME: &'static str = "sh";
    const DEFAULTS: &'static [&'static str] = &["/bin/sh"];
    type Functions = AbsentFunctionTable;

    fn probe_versions<R: SymbolResolver>(_resolver: &R) -> ProbedVersions {
        ProbedVersions::default()
    }
}

/// A library whose file name is that of a file in the tests' working
/// directory, the crate's `Cargo.toml`.
struct NamedAsAFileOfTheWorkingDirectory;

impl NativeLibrary for NamedAsAFileOfTheWorkingDirectory {
    const NAME: &'static str = "manifest";
    const VARIABLE: &'static str = "QDK_CUTENSORNET_TEST_UNSET_VARIABLE";
    const FILE_NAME: &'static str = "Cargo.toml";
    const DEFAULTS: &'static [&'static str] = &[];
    type Functions = AbsentFunctionTable;

    fn probe_versions<R: SymbolResolver>(_resolver: &R) -> ProbedVersions {
        ProbedVersions::default()
    }
}

/// Each library reports where the copy loaded was found: the path its
/// override names, even if the variable changes during the check (another
/// thread unsets it), its packaged file, the file name the system loader
/// searched for, even after a packaged file it refused, or a default
/// absolute path. It reports no source when no copy was loaded. Each row
/// is a scene and the source reported in it.
#[test]
fn each_library_reports_where_the_copy_loaded_was_found() {
    let no_package = PackagedLibraries::default();
    let c_library = absolute_c_library();
    let names_c_library = |variable: &'static str| {
        (variable == OpenedBesideAnotherFile::VARIABLE).then(|| OsString::from(&c_library))
    };
    let reads = std::cell::Cell::new(0);
    let unset_after_one_read = |_: &'static str| {
        reads.set(reads.get() + 1);
        (reads.get() == 1).then(|| OsString::from(&c_library))
    };
    let relative = |_: &'static str| Some(OsString::from("libc.so.6"));
    let (not_a_library, _remove) = packaged_file::<OpenedBesideAnotherFile>("source-of-copy");
    let c_library_packaged = packaged(&[&c_library]);
    let refused_packaged = packaged(&[&not_a_library]);
    let open_c = |read_variable: &dyn Fn(&'static str) -> Option<OsString>,
                  packaged: &PackagedLibraries| {
        open::<OpenedBesideAnotherFile>(read_variable, packaged).0
    };
    for (scene, report, source) in [
        (
            "an override",
            open_c(&names_c_library, &no_package),
            Some(LibrarySource::Override),
        ),
        (
            "an override unset during the check",
            open_c(&unset_after_one_read, &no_package),
            Some(LibrarySource::Override),
        ),
        (
            "a packaged file",
            open_c(&|_| None, &c_library_packaged),
            Some(LibrarySource::Packaged),
        ),
        (
            "a file name the system loader found",
            open_c(&|_| None, &no_package),
            Some(LibrarySource::SystemSearch),
        ),
        (
            "a file name the system loader found after a refused packaged file",
            open_c(&|_| None, &refused_packaged),
            Some(LibrarySource::SystemSearch),
        ),
        (
            "a default absolute path",
            open::<LoadedAtADefaultPath>(|_| None, &no_package).0,
            Some(LibrarySource::DefaultPath),
        ),
        ("an invalid override", open_c(&relative, &no_package), None),
    ] {
        assert_eq!(report.source, source, "{scene}: {report:?}");
    }
}

/// A packaged path that is not absolute is neither tried nor reported as
/// another copy: the system loader would resolve it against its search or
/// the working directory, not the package's folder. The stand-in's file
/// name is `Cargo.toml`, which tests find in the working directory, the
/// crate's, so a relative path to it names an existing file.
#[test]
fn a_relative_packaged_path_is_neither_tried_nor_another_copy() {
    assert!(
        Path::new("Cargo.toml").is_file(),
        "tests run in the crate's directory"
    );
    let relative = PackagedLibraries {
        files: vec![PathBuf::from("Cargo.toml")],
        install_command: None,
    };
    let candidates = search_candidates::<NamedAsAFileOfTheWorkingDirectory>(&relative);
    assert!(
        candidates
            .iter()
            .all(|candidate| candidate.source != LibrarySource::Packaged),
        "{:?}",
        sourced(candidates)
    );
    let (loaded, _remove_loaded) = not_a_shared_object("loaded-beside-relative-path");
    let copies = other_copies::<NamedAsAFileOfTheWorkingDirectory>(&loaded, &relative);
    assert_eq!(copies, Vec::<PathBuf>::new());
}

/// A set override is the only path tried when a package installed the
/// library: the user's setting decides. Here the override names a file the
/// loader refuses, beside a packaged copy that would load.
#[test]
fn an_override_is_tried_alone_even_beside_a_packaged_library() {
    let (not_a_library, _remove) = packaged_file::<OpenedBesideAnotherFile>("refused-override");
    let packaged = PackagedLibraries {
        files: vec![absolute_c_library()],
        install_command: None,
    };
    let (report, bound) =
        open::<OpenedBesideAnotherFile>(|_| Some(OsString::from(&not_a_library)), &packaged);
    assert!(bound.is_none(), "the override was refused");
    assert!(
        matches!(
            report.faults.as_slice(),
            [LibraryFault::LoadFailed { attempt }] if attempt.path == not_a_library
        ),
        "only the override was tried: {report:?}"
    );
}

/// One other file named twice, by the packaged path (a link to it) and by
/// a default path, is reported once, under the first name. The stand-in's
/// default path is the shell, `/bin/sh`.
#[test]
fn one_file_named_twice_is_reported_once() {
    let (loaded, _remove_loaded) = not_a_shared_object("loaded-beside-twice-named");
    let (link_to_shell, _remove_link) = packaged_path::<ShellAtItsDefaultPath>("link-to-shell");
    std::os::unix::fs::symlink("/bin/sh", &link_to_shell).expect("a link is made");
    assert_eq!(
        other_copies::<ShellAtItsDefaultPath>(&loaded, &packaged(&[&link_to_shell])),
        vec![link_to_shell.clone()]
    );
}
