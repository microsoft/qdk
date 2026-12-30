// Copyright (c) Microsoft Corporation.
// Licensed under the MIT License.

//! What discovery promises where the libraries can be loaded: that it
//! checks every library, that it tries a packaged library first, and, in
//! `opened_libraries`, that it succeeds only when every library is usable.

#[cfg(all(target_os = "linux", target_env = "gnu"))]
mod opened_libraries;

use super::discover_from;
use crate::discovery::Discovered;
use crate::libraries::cuda_runtime::CudaRuntime;
use crate::{
    AvailabilityError, FoundAtPath, LibraryFault, LibrarySource, LoadAttempt, PackagedLibraries,
};
use std::ffi::OsString;

/// A user whose CUDA Runtime override names a file that is not a library,
/// and whose cuTensorNet override is a relative path, learns of both at
/// once: each library is checked whatever the other's faults. The setup
/// check finds each report's guide by the library's name, so each library
/// opened has a guide of its name, in the order opened.
#[test]
fn every_library_is_checked_and_reported() {
    let (cudart, _remove) = crate::test_utils::not_a_shared_object("discover-cudart");
    let read_variable = |variable: &str| match variable {
        "QDK_CUDART_LIBRARY" => Some(OsString::from(&cudart)),
        "QDK_CUTENSORNET_LIBRARY" => Some(OsString::from("libcutensornet.so.2")),
        _ => None,
    };
    let Discovered {
        availability: Err(AvailabilityError::Unusable(report)),
        guides,
    } = discover_from(read_variable, &PackagedLibraries::default())
    else {
        panic!("neither library can be used");
    };
    let libraries: Vec<_> = report.libraries.iter().map(|l| l.name).collect();
    assert_eq!(libraries, ["CUDA Runtime", "cuTensorNet"]);
    let guided_libraries: Vec<_> = guides.iter().map(|guide| guide.library).collect();
    assert_eq!(
        guided_libraries, libraries,
        "one setup guide of each report's name, in its order"
    );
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

/// A user whose package manager installed the CUDA Runtime inside its
/// environment, where no default path reaches, has that file tried first.
/// Here it is not a library, so the CUDA Runtime fails to load at that
/// path, and its attempt says something was found there.
#[test]
fn discovery_tries_a_packaged_library_first() {
    let (cudart, _remove) =
        crate::test_utils::packaged_file::<CudaRuntime>("discover-packaged-cudart");
    let packaged = PackagedLibraries {
        files: vec![cudart.clone()],
        install_command: None,
    };
    let discovered = discover_from(|_| None, &packaged).availability;
    let report = match &discovered {
        Ok(availability) => availability.report(),
        Err(AvailabilityError::Unusable(report)) => report,
        Err(error) => panic!("discovery audits the libraries: {error}"),
    };
    let cuda_runtime = report
        .library("CUDA Runtime")
        .expect("discovery opens the CUDA Runtime");
    let attempts = match &cuda_runtime.faults[..] {
        [LibraryFault::NoCandidateLoaded { attempts }, ..] => attempts,
        _ => &cuda_runtime.attempts_before_load,
    };
    assert!(
        matches!(
            attempts.first(),
            Some(LoadAttempt {
                path,
                source: LibrarySource::Packaged,
                found: Some(FoundAtPath::Something),
                ..
            }) if *path == cudart
        ),
        "{cuda_runtime:?}"
    );
}
