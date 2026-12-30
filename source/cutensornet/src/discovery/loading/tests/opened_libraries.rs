// Copyright (c) Microsoft Corporation.
// Licensed under the MIT License.

//! What discovery promises once libraries are open: that it succeeds only
//! when every library is usable. A real library, glibc's C library, stands
//! in for each open one. Its parent declares it only on Linux with glibc.

use crate::discovery::loading::availability_of;
use crate::{
    AvailabilityError, LibraryFault, LibraryReport, LibrarySource, LoadAttempt,
    libraries::function_table::FunctionTable,
    libraries::{BoundLibrary, CheckLibrary, Checked, NativeLibrary},
    test_utils::stand_ins::{StandInResolver, glibc::always_present_library},
};
use std::path::{Path, PathBuf};

/// A usable library: the always-present library, bound to a table of
/// stand-in functions.
fn usable<L: NativeLibrary>() -> Checked<L> {
    let library = always_present_library();
    let report = LibraryReport {
        name: L::NAME,
        path: library.path().map(Path::to_path_buf),
        attempts_before_load: Vec::new(),
        versions: Vec::new(),
        faults: Vec::new(),
        other_copies: Vec::new(),
        source: None,
    };
    let functions = L::Functions::resolve(&StandInResolver::audited())
        .expect("the stand-ins resolve every name");
    (report, Some(BoundLibrary { functions, library }))
}

/// A library that did not load: the one path the search tried failed.
fn not_loaded<L: NativeLibrary>() -> Checked<L> {
    let report = LibraryReport {
        name: L::NAME,
        path: None,
        attempts_before_load: Vec::new(),
        versions: Vec::new(),
        faults: vec![LibraryFault::NoCandidateLoaded {
            attempts: vec![LoadAttempt {
                path: PathBuf::from("libabsent.so"),
                source: LibrarySource::SystemSearch,
                message: "libabsent.so: cannot open shared object file".to_owned(),
                found: None,
            }],
        }],
        other_copies: Vec::new(),
        source: None,
    };
    (report, None)
}

/// Every library usable, except the one named `at_fault`, which did not
/// load.
struct StandIns {
    at_fault: Option<&'static str>,
}

impl CheckLibrary for StandIns {
    fn check<L: NativeLibrary>(&self) -> Checked<L> {
        if self.at_fault == Some(L::NAME) {
            not_loaded()
        } else {
            usable()
        }
    }
}

/// Discovery succeeds only when every library is usable. Its report always
/// has each library's, in the order they are opened. A user whose
/// cuTensorNet is missing, or whose CUDA Runtime is, cannot run on the GPU,
/// and also sees the library that is fine.
#[test]
fn discovery_succeeds_only_when_every_library_is_usable() {
    for at_fault in [None, Some("CUDA Runtime"), Some("cuTensorNet")] {
        let report = match (availability_of(StandIns { at_fault }).availability, at_fault) {
            (Ok(availability), None) => availability.report().clone(),
            (Err(AvailabilityError::Unusable(report)), Some(_)) => report,
            (Ok(_), Some(_)) => panic!("{at_fault:?} is at fault, yet discovery succeeded"),
            (Err(error), _) => panic!("{at_fault:?} at fault: {error}"),
        };
        let names: Vec<_> = report
            .libraries
            .iter()
            .map(|library| library.name)
            .collect();
        assert_eq!(names, ["CUDA Runtime", "cuTensorNet"]);
        for library in &report.libraries {
            assert_eq!(
                library.faults.is_empty(),
                Some(library.name) != at_fault,
                "{} while {at_fault:?} is at fault",
                library.name
            );
        }
    }
}
