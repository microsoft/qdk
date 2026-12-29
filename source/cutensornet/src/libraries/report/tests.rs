// Copyright (c) Microsoft Corporation.
// Licensed under the MIT License.

//! How a caller finds a version in a library's report, and how a fault
//! names a path and a version.

use super::VersionEncoding;
use crate::{AuditedComponent, LibraryFault, LibraryReport, LibrarySource, LoadAttempt, Version};
use std::path::PathBuf;

/// A caller reads which CUDA Runtime cuTensorNet was built against by its
/// component's name, whichever its place; a version not read is absent.
#[test]
fn a_version_is_found_by_its_component() {
    let cutensornet = LibraryReport {
        name: "cuTensorNet",
        path: None,
        attempts_before_load: Vec::new(),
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
            loader_message: Some("cannot open shared object file".to_owned()),
        },
        LibraryFault::NoCandidateLoaded {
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
/// candidate stopped the search. The rows are a library no candidate
/// loaded, one refused or inaccessible after a candidate failed, and one
/// refused at once, whose message lists nothing tried before.
#[test]
fn a_fault_lists_every_attempt_with_the_loaders_message() {
    let searched = attempt("libcudart.so.12", "no such file");
    let refused = attempt("/opt/cuda/libcudart.so.12", "wrong ELF class");
    let rows = [
        (
            "no candidate loaded",
            LibraryFault::NoCandidateLoaded {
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

/// A version reported as one integer reads as people write it, when it is
/// a version in its library's encoding. The rows partition each encoding's
/// values: CUDA's `major.minor`, valid with a zero and a nonzero minor, and
/// invalid when negative or not a multiple of 10; cuTensorNet's
/// `major.minor.patch`, valid with a zero and a nonzero patch, and invalid
/// when negative.
#[test]
fn a_version_reads_as_people_write_it() {
    for (encoding, value, readable) in [
        (VersionEncoding::Cuda, 12_090, Some("12.9")),
        (VersionEncoding::Cuda, 13_000, Some("13.0")),
        (VersionEncoding::Cuda, -12_090, None),
        (VersionEncoding::Cuda, 12_095, None),
        (VersionEncoding::CuTensorNet, 21_300, Some("2.13.0")),
        (VersionEncoding::CuTensorNet, 20_905, Some("2.9.5")),
        (VersionEncoding::CuTensorNet, -1, None),
    ] {
        assert_eq!(
            encoding.readable(value).as_deref(),
            readable,
            "{encoding:?} {value}"
        );
    }
}

/// A user whose version is refused reads which audited version it is, with
/// the version found and the one required, each as people write it and as
/// the library reports it. The rows are the audited components; each names
/// its own subject and not the other library's, except the CUDA Runtime
/// cuTensorNet was built against, which names both. A last row finds a
/// value that is no version: it is labeled invalid, and the required
/// version is still shown.
#[test]
fn an_unsupported_version_names_its_case_and_both_versions() {
    /// A refused version, the parts its message must hold, and a part it
    /// must not.
    struct Case {
        component: AuditedComponent,
        found: i128,
        supported: i128,
        named: &'static [&'static str],
        not_named: Option<&'static str>,
    }
    let cases = [
        Case {
            component: AuditedComponent::CudaRuntime,
            found: 12_080,
            supported: 12_090,
            named: &["CUDA Runtime", "12.8 (12080)", "12.9 (12090)"],
            not_named: Some("cuTensorNet"),
        },
        Case {
            component: AuditedComponent::CuTensorNet,
            found: 21_200,
            supported: 21_300,
            named: &["cuTensorNet", "2.12.0 (21200)", "2.13.0 (21300)"],
            not_named: Some("CUDA"),
        },
        Case {
            component: AuditedComponent::CuTensorNetCudaRuntime,
            found: 12_080,
            supported: 12_090,
            named: &[
                "cuTensorNet",
                "built against CUDA Runtime",
                "12.8 (12080)",
                "12.9 (12090)",
            ],
            not_named: None,
        },
        Case {
            component: AuditedComponent::CudaRuntime,
            found: 12_095,
            supported: 12_090,
            named: &["CUDA Runtime", "12095 (invalid)", "12.9 (12090)"],
            not_named: Some("cuTensorNet"),
        },
    ];
    for Case {
        component,
        found,
        supported,
        named,
        not_named,
    } in cases
    {
        let message = LibraryFault::UnsupportedVersion {
            component,
            found,
            supported,
        }
        .to_string();
        for part in named {
            assert!(message.contains(part), "{part} is named: {message}");
        }
        if let Some(part) = not_named {
            assert!(!message.contains(part), "{part} is not named: {message}");
        }
    }
}
