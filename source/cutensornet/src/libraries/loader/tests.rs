// Copyright (c) Microsoft Corporation.
// Licensed under the MIT License.

//! How the loader finds and opens a library, and what it reports when it
//! cannot.
//!
//! No NVIDIA library is opened: the libraries are files that are not shared
//! objects, or paths and names with no file the process can see.

use crate::libraries::tests::{RemoveUnreadable, unreadable_paths};
use crate::test_utils::{RemoveDir, RemoveFile, not_a_shared_object, unique_temp_path};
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

/// The path, source and what was found at the path of each of `attempts`,
/// in order.
fn summary(attempts: &[LoadAttempt]) -> Vec<(&Path, LibrarySource, Option<FoundAtPath>)> {
    attempts
        .iter()
        .map(|attempt| (attempt.path.as_path(), attempt.source, attempt.found))
        .collect()
}

/// An absolute candidate and what the file system shows at its path.
struct AtPath {
    /// What is at the path, in words, to label a failed row.
    case: &'static str,
    path: PathBuf,
    /// What a failed attempt at `path` records.
    found: FoundAtPath,
}

/// The removal guards of [`what_can_be_at_a_path`]'s files and
/// directories: the paths exist until they are dropped.
type AtPathCleanup = (RemoveFile, RemoveDir, RemoveUnreadable);

/// One absolute candidate per case of what can be at its path. The cases
/// partition what the file system shows:
/// - nothing: no path, or a path through a regular file;
/// - something: a file that is not a shared object, or a directory;
/// - a path that cannot be inspected: a symlink loop, or a file in a
///   directory the process cannot search. Root searches a directory
///   whatever its mode, so that row is there only where the mode applies.
fn what_can_be_at_a_path() -> (Vec<AtPath>, AtPathCleanup) {
    let (file, remove_file) = not_a_shared_object("not-a-library");
    let directory = unique_temp_path("directory");
    std::fs::create_dir(&directory).expect("the temporary directory is writable");
    let remove_directory = RemoveDir(directory.clone());
    let (looping, locked_dir, remove_unreadable) = unreadable_paths();
    let mut rows = vec![
        AtPath {
            case: "no path",
            path: unique_temp_path("absent"),
            found: FoundAtPath::Nothing,
        },
        AtPath {
            case: "a path through a regular file",
            path: file.join("libcudart.so.12"),
            found: FoundAtPath::Nothing,
        },
        AtPath {
            case: "a file that is not a shared object",
            path: file,
            found: FoundAtPath::Something,
        },
        AtPath {
            case: "a directory",
            path: directory,
            found: FoundAtPath::Something,
        },
        AtPath {
            case: "a symlink loop",
            path: looping,
            found: FoundAtPath::CannotInspect,
        },
    ];
    if std::fs::read_dir(&locked_dir).is_err() {
        rows.push(AtPath {
            case: "a file in a directory the process cannot search",
            path: locked_dir.join("libcudart.so.12"),
            found: FoundAtPath::CannotInspect,
        });
    }
    (rows, (remove_file, remove_directory, remove_unreadable))
}

/// The attempts kept by a search that fails at its file name
/// ([`absent_bare_name`]) and at `middle`, then loads its last candidate,
/// with the system loader stood in so that the last one loads.
fn search_failing_at(middle: &Path) -> Vec<LoadAttempt> {
    let last = unique_temp_path("loading-default");
    let ((), _, attempts) = open_first(
        in_order(&[&absent_bare_name(), &middle.to_path_buf(), &last]),
        loader_finding_a_broken_copy(Some(last.clone())),
    )
    .unwrap_or_else(|fault| panic!("the last candidate loads: {fault:?}"));
    attempts
}

/// A candidate that fails to load never ends the search: the next one is
/// tried, and the one that loads keeps each failed attempt with what was
/// at its path, whatever is there ([`what_can_be_at_a_path`]). A bare
/// file name's attempt records nothing at a path.
#[test]
fn a_candidate_that_fails_to_load_does_not_end_the_search() {
    let first = absent_bare_name();
    let (rows, _cleanup) = what_can_be_at_a_path();
    for row in rows {
        let attempts = search_failing_at(&row.path);
        assert_eq!(
            summary(&attempts),
            [
                (first.as_path(), LibrarySource::SystemSearch, None),
                (
                    row.path.as_path(),
                    LibrarySource::DefaultPath,
                    Some(row.found)
                )
            ],
            "{}",
            row.case
        );
    }
}

/// The fault when every candidate fails to load: every candidate tried, in
/// order, file names included, each with its source, the loader's message,
/// which names it, and what was at its path ([`what_can_be_at_a_path`]).
/// The system loader is the real one.
#[test]
fn a_search_in_which_every_candidate_fails_reports_every_attempt() {
    let name = absent_bare_name();
    let (rows, _cleanup) = what_can_be_at_a_path();
    let mut candidates = vec![&name];
    candidates.extend(rows.iter().map(|row| &row.path));
    let fault = open_library_file(in_order(&candidates))
        .err()
        .expect("no candidate loads");
    let LibraryFault::NoCandidateLoaded { attempts } = fault else {
        panic!("no candidate loads: {fault:?}");
    };
    let mut expected = vec![(name.as_path(), LibrarySource::SystemSearch, None)];
    expected.extend(rows.iter().map(|row| {
        (
            row.path.as_path(),
            LibrarySource::DefaultPath,
            Some(row.found),
        )
    }));
    assert_eq!(summary(&attempts), expected);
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
        summary(&attempts),
        [
            (name.as_path(), LibrarySource::SystemSearch, None),
            (
                default.as_path(),
                LibrarySource::DefaultPath,
                Some(FoundAtPath::Nothing)
            )
        ]
    );
    assert_eq!(attempts[0].message, MISSING_DEPENDENCY);
}

/// A library that loads from a default path after the search found a copy
/// it could not load is reported as found at a default path, and keeps
/// that attempt, with the loader's message, so the broken copy the user's
/// setup points to is not silent.
#[test]
fn a_library_loaded_after_failed_candidates_keeps_their_attempts() {
    let name = PathBuf::from("libcudart.so.12");
    let default = PathBuf::from("/opt/cuda/libcudart.so.12");
    let ((), source, attempts) = open_first(
        in_order(&[&name, &default]),
        loader_finding_a_broken_copy(Some(default.clone())),
    )
    .expect("the default path loads");
    assert_eq!(source, LibrarySource::DefaultPath);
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
    use crate::test_utils::stand_ins::glibc::{ALWAYS_PRESENT_LIBRARY, always_present_library};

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
