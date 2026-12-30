// Copyright (c) Microsoft Corporation.
// Licensed under the MIT License.

//! What discovery promises where the libraries can be loaded: that it
//! checks every library, and, in `opened_libraries`, that it succeeds only
//! when every library is usable.

#[cfg(all(target_os = "linux", target_env = "gnu"))]
mod opened_libraries;

use super::discover_from;
use crate::{AvailabilityError, LibraryFault};
use std::ffi::OsString;

/// A user whose CUDA Runtime override names a file that is not a library,
/// and whose cuTensorNet override is a relative path, learns of both at
/// once: each library is checked whatever the other's faults.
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
