// Copyright (c) Microsoft Corporation.
// Licensed under the MIT License.

//! How the loader finds and opens a library, and what it reports when it
//! cannot.
//!
//! No NVIDIA library is opened: the libraries are files that are not shared
//! objects, or paths and names with no file the process can see.

use crate::test_utils::{not_a_shared_object, unique_temp_path};
use crate::{
    FoundAtPath, LibraryFault, LibrarySource, LoadAttempt,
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

/// A candidate that fails to load never ends the search: the next one is
/// tried, and the one that loads keeps each failed attempt with what was
/// at its path. The rows partition what can be at an absolute candidate:
/// nothing (no path, or a path through a regular file), something the
/// loader refuses (a file that is not a shared object, a directory), and a
/// path that cannot be inspected (a symlink loop, a file in a directory the
/// process cannot search). A bare file name's attempt records nothing at a
/// path. The system loader stands in so that the last candidate loads.
#[test]
fn a_candidate_that_fails_to_load_does_not_end_the_search() {
    let (file, _remove) = not_a_shared_object("refused-default");
    let directory = unique_temp_path("directory-default");
    std::fs::create_dir(&directory).expect("the temporary directory is writable");
    let (looping, locked_dir, _remove_unreadable) = crate::libraries::tests::unreadable_paths();
    let mut rows = vec![
        (
            "no path",
            unique_temp_path("absent-default"),
            FoundAtPath::Nothing,
        ),
        (
            "a path through a regular file",
            file.join("libcudart.so.12"),
            FoundAtPath::Nothing,
        ),
        (
            "a file that is not a shared object",
            file.clone(),
            FoundAtPath::Something,
        ),
        ("a directory", directory.clone(), FoundAtPath::Something),
        ("a symlink loop", looping, FoundAtPath::CannotInspect),
    ];
    // Root reads a directory whatever its mode, so the row runs only where
    // the mode applies.
    if std::fs::read_dir(&locked_dir).is_err() {
        rows.push((
            "a file in a directory the process cannot search",
            locked_dir.join("libcudart.so.12"),
            FoundAtPath::CannotInspect,
        ));
    }
    let first = absent_bare_name();
    let last = unique_temp_path("loading-default");
    let results: Vec<_> = rows
        .iter()
        .map(|(_, middle, _)| {
            open_first(
                in_order(&[&first, middle, &last]),
                loader_finding_a_broken_copy(Some(last.clone())),
            )
        })
        .collect();
    std::fs::remove_dir(&directory).expect("the test created the directory");
    for ((case, middle, found), result) in rows.iter().zip(results) {
        let ((), attempts) = result.unwrap_or_else(|fault| panic!("{case}: {fault:?}"));
        assert_eq!(
            attempted(&attempts),
            [
                (first.as_path(), LibrarySource::SystemSearch),
                (middle.as_path(), LibrarySource::DefaultPath)
            ],
            "{case}"
        );
        assert_eq!(
            attempts
                .iter()
                .map(|attempt| attempt.found)
                .collect::<Vec<_>>(),
            [None, Some(*found)],
            "{case}"
        );
    }
}

/// The fault when every candidate fails to load: every candidate tried, in
/// order, file names included, each with its source, the loader's message,
/// which names it, and what was at its path. The system loader is the real
/// one.
#[test]
fn a_search_in_which_every_candidate_fails_reports_every_attempt() {
    let name = absent_bare_name();
    let absent = unique_temp_path("absent-library");
    let (refused, _remove) = not_a_shared_object("refused-library");
    let (looping, _, _remove_unreadable) = crate::libraries::tests::unreadable_paths();
    let fault = open_library_file(in_order(&[&name, &absent, &refused, &looping]))
        .err()
        .expect("no candidate loads");
    let LibraryFault::NoCandidateLoaded { attempts } = fault else {
        panic!("no candidate loads: {fault:?}");
    };
    assert_eq!(
        attempted(&attempts),
        [
            (name.as_path(), LibrarySource::SystemSearch),
            (absent.as_path(), LibrarySource::DefaultPath),
            (refused.as_path(), LibrarySource::DefaultPath),
            (looping.as_path(), LibrarySource::DefaultPath)
        ]
    );
    assert_eq!(
        attempts
            .iter()
            .map(|attempt| attempt.found)
            .collect::<Vec<_>>(),
        [
            None,
            Some(FoundAtPath::Nothing),
            Some(FoundAtPath::Something),
            Some(FoundAtPath::CannotInspect)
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
            found: None,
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
/// The rows partition what the loader may say: an absolute name, reported
/// as is; and a relative name (from a relative `LD_LIBRARY_PATH` entry) or
/// no name, where an absolute request is the file opened and a bare file
/// name is unresolved. A relative name is not resolved: the directory it
/// was found from is not recorded, and a library already loaded keeps its
/// name after the current directory changes.
#[test]
fn an_opened_library_is_reported_at_an_absolute_path_or_none() {
    /// A name the loader gives, what was requested, and the path reported.
    struct Row {
        case: &'static str,
        named: Option<&'static str>,
        requested: &'static str,
        reported: Option<&'static str>,
    }
    let rows = [
        Row {
            case: "an absolute name",
            named: Some("/lib/libcudart.so.12"),
            requested: "libcudart.so.12",
            reported: Some("/lib/libcudart.so.12"),
        },
        Row {
            case: "a relative name, a bare file name",
            named: Some("lib/libcudart.so.12"),
            requested: "libcudart.so.12",
            reported: None,
        },
        Row {
            case: "a relative name, an absolute request",
            named: Some("lib/libcudart.so.12"),
            requested: "/opt/cuda/libcudart.so.12",
            reported: Some("/opt/cuda/libcudart.so.12"),
        },
        Row {
            case: "no name, an absolute request",
            named: None,
            requested: "/opt/cuda/libcudart.so.12",
            reported: Some("/opt/cuda/libcudart.so.12"),
        },
        Row {
            case: "no name, a bare file name",
            named: None,
            requested: "libcudart.so.12",
            reported: None,
        },
    ];
    for row in rows {
        let reported = loaded_path(row.named.map(PathBuf::from), Path::new(row.requested));
        assert_eq!(reported, row.reported.map(PathBuf::from), "{}", row.case);
    }
}
