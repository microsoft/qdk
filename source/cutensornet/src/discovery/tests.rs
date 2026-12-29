// Copyright (c) Microsoft Corporation.
// Licensed under the MIT License.

//! What [`discover`](crate::discover) promises its callers: where it
//! refuses to run, that it checks every library, that it succeeds only when
//! every library is usable, and that its result can be shared. How a caller
//! reads the report, and the error's message, are tested in their modules'
//! files.

use crate::{Availability, AvailabilityError};
#[cfg(unix)]
use crate::{LibraryFault, discovery::discover_from};
#[cfg(all(target_os = "linux", target_env = "gnu"))]
use crate::{
    LibraryReport, LibrarySource, LoadAttempt,
    discovery::availability_of,
    libraries::function_table::FunctionTable,
    libraries::{BoundLibrary, CheckLibrary, Checked, NativeLibrary},
    test_utils::stand_ins::{StandInResolver, always_present_library},
};
#[cfg(unix)]
use std::ffi::OsString;
#[cfg(all(target_os = "linux", target_env = "gnu"))]
use std::path::{Path, PathBuf};

fn assert_send_sync<T: Send + Sync>() {}

/// A caller discovers once and hands the result to the threads that run
/// shots.
#[test]
fn availability_can_be_shared_across_threads() {
    assert_send_sync::<Availability>();
}

/// Off Linux x86-64 (macOS, Windows, Linux on ARM), a GPU run is refused at
/// once, naming the platform: this host's OS and architecture (the
/// message's wording is tested with the error).
#[cfg(not(all(target_os = "linux", target_arch = "x86_64")))]
#[test]
fn discovery_off_linux_x86_64_is_unsupported() {
    let Err(AvailabilityError::UnsupportedPlatform { platform }) = crate::discover() else {
        panic!("discovery runs only on Linux x86-64");
    };
    assert_eq!(
        platform,
        format!("{} {}", std::env::consts::OS, std::env::consts::ARCH)
    );
}

/// A user whose CUDA Runtime override names a file that is not a library,
/// and whose cuTensorNet override is a relative path, learns of both at
/// once: each library is checked whatever the other's faults.
#[cfg(unix)]
#[test]
fn every_library_is_checked_and_reported() {
    let (cudart, _remove) = crate::test_utils::not_a_shared_object("discover-cudart");
    let read_variable = |variable: &str| match variable {
        "QDK_CUDART_LIBRARY" => Some(OsString::from(&cudart)),
        "QDK_CUTENSORNET_LIBRARY" => Some(OsString::from("libcutensornet.so.2")),
        _ => None,
    };
    let Err(AvailabilityError::Unusable(report)) = discover_from(read_variable) else {
        panic!("neither library can be used");
    };
    let libraries: Vec<_> = report.libraries.iter().map(|l| l.name).collect();
    assert_eq!(libraries, ["CUDA Runtime", "cuTensorNet"]);
    assert!(matches!(
        &report.libraries[0].faults[..],
        [LibraryFault::LoadFailed { attempt, .. }] if attempt.path == cudart
    ));
    assert!(matches!(
        &report.libraries[1].faults[..],
        [LibraryFault::InvalidOverride {
            variable: "QDK_CUTENSORNET_LIBRARY",
            ..
        }]
    ));
}

/// A usable library: the always-present library, bound to a table of
/// stand-in functions.
#[cfg(all(target_os = "linux", target_env = "gnu"))]
fn usable<L: NativeLibrary>() -> Checked<L> {
    let library = always_present_library();
    let report = LibraryReport {
        name: L::NAME,
        path: library.path().map(Path::to_path_buf),
        attempts_before_load: Vec::new(),
        versions: Vec::new(),
        faults: Vec::new(),
    };
    let functions = L::Functions::resolve(&StandInResolver::audited())
        .expect("the stand-ins resolve every name");
    (report, Some(BoundLibrary { functions, library }))
}

/// A library that did not load: the one path the search tried failed.
#[cfg(all(target_os = "linux", target_env = "gnu"))]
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
    };
    (report, None)
}

/// Every library usable, except the one named `at_fault`, which no
/// candidate loaded.
#[cfg(all(target_os = "linux", target_env = "gnu"))]
struct StandIns {
    at_fault: Option<&'static str>,
}

#[cfg(all(target_os = "linux", target_env = "gnu"))]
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
#[cfg(all(target_os = "linux", target_env = "gnu"))]
#[test]
fn discovery_succeeds_only_when_every_library_is_usable() {
    for at_fault in [None, Some("CUDA Runtime"), Some("cuTensorNet")] {
        let report = match (availability_of(StandIns { at_fault }), at_fault) {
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
