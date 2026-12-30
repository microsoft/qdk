// Copyright (c) Microsoft Corporation.
// Licensed under the MIT License.

//! The shared rules that need a real library open: glibc's C library stands
//! in for an NVIDIA library, and glibc's loader names the file it opened.
//! Its parent declares it only on Linux with glibc.

use crate::test_utils::stand_ins::glibc::{ALWAYS_PRESENT_LIBRARY, always_present_library};
use crate::test_utils::{RemoveFile, unique_temp_path};
use crate::{
    LibraryFault, LibrarySource, LoadAttempt,
    libraries::function_table::{FunctionTable, SymbolResolver, resolve_required},
    libraries::{NativeLibrary, ProbedVersions, check_opened, open, open_file},
};
use std::ffi::OsString;
use std::path::PathBuf;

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
        let opened = open_file::<OpenedWithoutItsFunction>(read_variable).map(drop);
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
    let (report, bound) = open::<OpenedWithoutItsFunction>(|_| None);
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
    let (report, _) = check_opened::<OpenedWithoutItsFunction>(Ok((
        always_present_library(),
        vec![failed.clone()],
    )));
    assert_eq!(report.path.as_deref(), always_present_library().path());
    assert_eq!(report.attempts_before_load, [failed]);
}
