// Copyright (c) Microsoft Corporation.
// Licensed under the MIT License.

//! How the loader finds and opens a library, and what it reports when it
//! cannot.
//!
//! No NVIDIA library is opened: the libraries are files that are not shared
//! objects, or paths and names with no file the process can see.

use crate::test_utils::{not_a_shared_object, unique_temp_path};
use crate::{
    LibraryFault, LibrarySource, LoadAttempt,
    libraries::loader::{Candidate, loaded_path, open_first, open_library_file},
};
use std::path::{Path, PathBuf};

/// A file name that no system loader finds.
fn absent_bare_name() -> PathBuf {
    PathBuf::from(format!(
        "libqdk-cutensornet-test-absent-{}.so.0",
        std::process::id()
    ))
}

/// The candidates `paths`, searched for by name first, as discovery orders
/// them, then at default paths.
fn in_order(paths: &[&PathBuf]) -> Vec<Candidate> {
    paths
        .iter()
        .enumerate()
        .map(|(index, path)| Candidate {
            path: (*path).clone(),
            source: if index == 0 {
                LibrarySource::SystemSearch
            } else {
                LibrarySource::DefaultPath
            },
        })
        .collect()
}

/// The path and source of each of `attempts`, in order.
fn attempted(attempts: &[LoadAttempt]) -> Vec<(&Path, LibrarySource)> {
    attempts
        .iter()
        .map(|attempt| (attempt.path.as_path(), attempt.source))
        .collect()
}

/// A candidate the system loader refuses is reported with its path, its
/// source, the loader's message and the candidates that failed before it,
/// and no later candidate is tried. The refused cases are a file that is
/// not a shared object (on a real host, also a library whose own
/// dependencies are missing), and a directory, which is something other
/// than no file.
#[test]
fn a_library_the_system_loader_refuses_is_a_load_failure() {
    let (file, _remove) = not_a_shared_object("invalid-library");
    let directory = unique_temp_path("directory-library");
    std::fs::create_dir(&directory).expect("the temporary directory is writable");
    let (later, _remove_later) = not_a_shared_object("after-refused");
    let first = absent_bare_name();
    let faults = [&file, &directory].map(|refused| {
        (
            refused,
            open_library_file(in_order(&[&first, refused, &later])).err(),
        )
    });
    std::fs::remove_dir(&directory).expect("the test created the directory");
    for (refused, fault) in faults {
        assert!(
            matches!(
                &fault,
                Some(LibraryFault::LoadFailed { attempt, tried_before })
                    if attempt.path == *refused
                        && attempt.source == LibrarySource::DefaultPath
                        && !attempt.message.is_empty()
                        && attempted(tried_before)
                            == [(first.as_path(), LibrarySource::SystemSearch)]
            ),
            "{refused:?}: {fault:?}"
        );
    }
}

/// A candidate where there is no file on this host is skipped for the next
/// one, and the next one's failure is reported. The cases are a path that
/// does not exist, one that passes through a regular file as if it were a
/// directory, and a file name the system loader does not open, whatever
/// its message.
#[test]
fn a_candidate_with_no_file_is_skipped() {
    let (path, _remove) = not_a_shared_object("second-default");
    let (file, _remove_file) = not_a_shared_object("file-as-directory");
    for absent in [
        unique_temp_path("absent-default"),
        file.join("libcudart.so.12"),
        absent_bare_name(),
    ] {
        let fault = open_library_file(in_order(&[&absent, &path]))
            .err()
            .expect("the second default is not a shared object");
        assert!(
            matches!(&fault, LibraryFault::LoadFailed { attempt, .. } if attempt.path == path),
            "{absent:?}: {fault:?}"
        );
    }
}

/// A candidate the process cannot access is reported as a path it cannot
/// access, with the candidates that failed before it. It is not skipped for
/// a later candidate the user did not mean to load. The cases are a
/// symlink loop, and a path in a directory the process lacks the permission
/// to search, where a file is perhaps there.
#[test]
fn a_path_the_process_cannot_access_is_reported() {
    let (later, _remove) = not_a_shared_object("after-inaccessible");
    let (looping, locked_dir, _remove_unreadable) = crate::libraries::tests::unreadable_paths();
    let first = absent_bare_name();
    let mut inaccessible = vec![("a symlink loop", looping)];
    // Root reads a directory whatever its mode, so the row runs only where
    // the mode applies.
    if std::fs::read_dir(&locked_dir).is_err() {
        inaccessible.push((
            "a file in a directory the process cannot search",
            locked_dir.join("libcudart.so.12"),
        ));
    }
    for (case, candidate) in inaccessible {
        let fault = open_library_file(in_order(&[&first, &candidate, &later])).err();
        assert!(
            matches!(
                &fault,
                Some(LibraryFault::InaccessiblePath { attempt, tried_before })
                    if attempt.path == candidate
                        && attempt.source == LibrarySource::DefaultPath
                        && attempted(tried_before)
                            == [(first.as_path(), LibrarySource::SystemSearch)]
            ),
            "{case}: {fault:?}"
        );
    }
}

/// The fault when no candidate loads: every candidate tried, in order, file
/// names included, each with its source and the loader's message, which
/// names it.
#[test]
fn a_library_no_candidate_loads_reports_every_attempt() {
    let name = absent_bare_name();
    let path = unique_temp_path("absent-library");
    let fault = open_library_file(in_order(&[&name, &path]))
        .err()
        .expect("no candidate exists");
    let LibraryFault::NoCandidateLoaded { attempts } = fault else {
        panic!("no candidate exists: {fault:?}");
    };
    assert_eq!(
        attempted(&attempts),
        [
            (name.as_path(), LibrarySource::SystemSearch),
            (path.as_path(), LibrarySource::DefaultPath)
        ]
    );
    for attempt in &attempts {
        let name = attempt
            .path
            .file_name()
            .and_then(|name| name.to_str())
            .expect("the test's names are file names in UTF-8");
        assert!(
            attempt.message.contains(name),
            "the loader's message names its candidate: {attempt:?}"
        );
    }
}

/// What glibc's loader says when the copy its search found needs a library
/// that is missing: the message names the missing library, not the copy.
const MISSING_DEPENDENCY: &str = "libcublasLt.so.12: cannot open shared \
                                  object file: No such file or directory";

/// A system loader whose search for a file name finds a copy that fails to
/// load, a library it needs being missing, and that opens only `loads`.
/// It stands in for the real one, which would need a library built with a
/// missing dependency and an `LD_LIBRARY_PATH` set before the process
/// starts.
fn loader_finding_a_broken_copy(loads: Option<PathBuf>) -> impl FnMut(&Path) -> Result<(), String> {
    move |path| {
        if Some(path) == loads.as_deref() {
            Ok(())
        } else if path.is_absolute() {
            Err(format!(
                "{}: cannot open shared object file: No such file or directory",
                path.display()
            ))
        } else {
            Err(MISSING_DEPENDENCY.to_owned())
        }
    }
}

/// A copy the system loader's search finds but cannot load, for instance
/// one whose own dependency is missing, does not end the search: the
/// default paths are tried. With nothing there either, the one fault lists
/// both attempts, the search's with the loader's message as it gave it,
/// and claims no cause that only the message could tell.
#[test]
fn a_copy_the_search_finds_but_cannot_load_does_not_end_the_search() {
    let name = PathBuf::from("libcudart.so.12");
    let default = unique_temp_path("absent-default");
    let fault = open_first(
        in_order(&[&name, &default]),
        loader_finding_a_broken_copy(None),
    )
    .err();
    let Some(LibraryFault::NoCandidateLoaded { attempts }) = fault else {
        panic!("no candidate loads: {fault:?}");
    };
    assert_eq!(
        attempted(&attempts),
        [
            (name.as_path(), LibrarySource::SystemSearch),
            (default.as_path(), LibrarySource::DefaultPath)
        ]
    );
    assert_eq!(attempts[0].message, MISSING_DEPENDENCY);
}

/// A library that loads from a default path after the search found a copy
/// it could not load keeps that attempt, with the loader's message, so the
/// broken copy the user's setup points to is not silent.
#[test]
fn a_library_loaded_after_failed_candidates_keeps_their_attempts() {
    let name = PathBuf::from("libcudart.so.12");
    let default = PathBuf::from("/opt/cuda/libcudart.so.12");
    let ((), attempts) = open_first(
        in_order(&[&name, &default]),
        loader_finding_a_broken_copy(Some(default.clone())),
    )
    .expect("the default path loads");
    assert_eq!(
        attempts,
        [LoadAttempt {
            path: name,
            source: LibrarySource::SystemSearch,
            message: MISSING_DEPENDENCY.to_owned(),
        }]
    );
}

/// A library found by the system loader's search is reported with the path
/// of the file the loader opened, not the name it searched for, so the user
/// sees which copy is in use. The C library stands in for an NVIDIA library.
#[cfg(all(target_os = "linux", target_env = "gnu"))]
#[test]
fn a_library_found_by_the_search_is_reported_at_its_file() {
    use crate::test_utils::stand_ins::{ALWAYS_PRESENT_LIBRARY, always_present_library};

    let library = always_present_library();
    let path = library.path().expect("glibc's loader names the file");
    assert!(
        path.is_absolute() && path.is_file(),
        "the loader opened a file: {path:?}"
    );
    assert_eq!(
        path.file_name(),
        Some(std::ffi::OsStr::new(ALWAYS_PRESENT_LIBRARY))
    );
}

/// The path reported for an opened library is a file the loader opened, as
/// an absolute path, or none, never a name that is not where the file is.
/// The rows partition what the loader may say: an absolute name; a relative
/// name (a relative `LD_LIBRARY_PATH` entry), resolved against the current
/// directory, or none when that cannot be read; and no name, where an
/// absolute request is the file opened and a bare file name is unresolved.
#[test]
fn an_opened_library_is_reported_at_an_absolute_path_or_none() {
    /// A name the loader gives, what was requested, the current directory
    /// if it can be read, and the path reported.
    struct Row {
        case: &'static str,
        named: Option<&'static str>,
        requested: &'static str,
        current_dir: Option<&'static str>,
        reported: Option<&'static str>,
    }
    let rows = [
        Row {
            case: "an absolute name",
            named: Some("/lib/libcudart.so.12"),
            requested: "libcudart.so.12",
            current_dir: Some("/work"),
            reported: Some("/lib/libcudart.so.12"),
        },
        Row {
            case: "a relative name",
            named: Some("lib/libcudart.so.12"),
            requested: "libcudart.so.12",
            current_dir: Some("/work"),
            reported: Some("/work/lib/libcudart.so.12"),
        },
        Row {
            case: "a relative name, no current directory",
            named: Some("lib/libcudart.so.12"),
            requested: "libcudart.so.12",
            current_dir: None,
            reported: None,
        },
        Row {
            case: "no name, an absolute request",
            named: None,
            requested: "/opt/cuda/libcudart.so.12",
            current_dir: Some("/work"),
            reported: Some("/opt/cuda/libcudart.so.12"),
        },
        Row {
            case: "no name, a bare file name",
            named: None,
            requested: "libcudart.so.12",
            current_dir: Some("/work"),
            reported: None,
        },
    ];
    for row in rows {
        let reported = loaded_path(
            row.named.map(PathBuf::from),
            Path::new(row.requested),
            || row.current_dir.map(PathBuf::from),
        );
        assert_eq!(reported, row.reported.map(PathBuf::from), "{}", row.case);
    }
}
