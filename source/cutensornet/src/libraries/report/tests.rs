// Copyright (c) Microsoft Corporation.
// Licensed under the MIT License.

//! How a caller finds a version in a library's report, and how a fault
//! names a path.

use crate::{LibraryFault, LibraryReport, LibrarySource, LoadAttempt, Version};
use std::path::PathBuf;

/// A caller reads which CUDA Runtime cuTensorNet was built against by its
/// component's name, whichever its place; a version not read is absent.
#[test]
fn a_version_is_found_by_its_component() {
    let cutensornet = LibraryReport {
        name: "cuTensorNet",
        path: None,
        versions: vec![
            Version {
                component: "cuTensorNet",
                value: 21_300,
            },
            Version {
                component: "cuTensorNet's CUDA Runtime",
                value: 12_090,
            },
        ],
        faults: Vec::new(),
    };
    assert_eq!(
        cutensornet.version("cuTensorNet's CUDA Runtime"),
        Some(12_090)
    );
    assert_eq!(cutensornet.version("cuTensorNet"), Some(21_300));
    assert_eq!(cutensornet.version("CUDA driver"), None);
}

/// An attempt at `path`, which the system loader refused with `message`.
fn attempt(path: impl Into<PathBuf>, message: &str) -> LoadAttempt {
    LoadAttempt {
        path: path.into(),
        source: LibrarySource::DefaultPath,
        message: message.to_owned(),
    }
}

/// A Windows user reads the path of the library at fault as they would
/// type it, with single backslashes, in backticks as in the QDK's other
/// messages. Each fault that names a path shows it so.
#[test]
fn a_fault_names_its_path_as_written() {
    let path = PathBuf::from(r"C:\CUDA\bin\cudart64_12.dll");
    let faults = [
        LibraryFault::InvalidOverride {
            variable: "QDK_CUDART_LIBRARY",
            path: path.clone(),
            reason: "path does not exist",
        },
        LibraryFault::NotFound {
            attempts: vec![
                attempt("libcudart.so.12", "not found"),
                attempt(path.clone(), "not found"),
            ],
        },
        LibraryFault::InaccessiblePath {
            attempt: attempt(path.clone(), "permission denied"),
            tried_before: Vec::new(),
        },
        LibraryFault::LoadFailed {
            attempt: attempt(path, "wrong ELF class"),
            tried_before: Vec::new(),
        },
    ];
    for fault in faults {
        let message = fault.to_string();
        assert!(
            message.contains(r"`C:\CUDA\bin\cudart64_12.dll`"),
            "the path as written, in backticks: {message}"
        );
    }
}

/// A user whose library was not loaded reads every candidate tried, each
/// with the system loader's message, so they see why each one failed: all
/// of them when none loaded, and those tried before the one at fault when a
/// candidate stopped the search. The rows are a library not found, one
/// refused or inaccessible after a candidate failed, and one refused at
/// once, whose message lists nothing tried before.
#[test]
fn a_fault_lists_every_attempt_with_the_loaders_message() {
    let searched = attempt("libcudart.so.12", "no such file");
    let refused = attempt("/opt/cuda/libcudart.so.12", "wrong ELF class");
    let rows = [
        (
            "not found",
            LibraryFault::NotFound {
                attempts: vec![searched.clone(), refused.clone()],
            },
            vec![&searched, &refused],
        ),
        (
            "refused after a failed search",
            LibraryFault::LoadFailed {
                attempt: refused.clone(),
                tried_before: vec![searched.clone()],
            },
            vec![&searched, &refused],
        ),
        (
            "inaccessible after a failed search",
            LibraryFault::InaccessiblePath {
                attempt: refused.clone(),
                tried_before: vec![searched.clone()],
            },
            vec![&searched, &refused],
        ),
        (
            "refused at once",
            LibraryFault::LoadFailed {
                attempt: refused.clone(),
                tried_before: Vec::new(),
            },
            vec![&refused],
        ),
    ];
    for (case, fault, shown) in rows {
        let message = fault.to_string();
        for shown in &shown {
            let path = shown.path.display().to_string();
            assert!(
                message.contains(&path) && message.contains(&shown.message),
                "{case}: {path} with its message: {message}"
            );
        }
        assert_eq!(
            message.contains(&searched.message),
            shown.contains(&&searched),
            "{case}: the search is listed only when it was tried: {message}"
        );
    }
}
