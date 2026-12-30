// Copyright (c) Microsoft Corporation.
// Licensed under the MIT License.

//! The rules every library shares, shown on cuTensorNet and the CUDA
//! Runtime. They are how its paths are chosen (the override variable,
//! checked before anything is loaded, or else the library's packaged file,
//! then its defaults), and how an open library is checked and reported
//! with the other copies beside it. Each library's own rules (its table,
//! probes and versions) are tested in its module's file. The rules that
//! need a real library open are in `opened_libraries`, declared only where
//! the tests can open one (Linux with glibc).

#[cfg(all(target_os = "linux", target_env = "gnu"))]
mod opened_libraries;

use crate::test_utils::stand_ins::{StandInResolver, cuda_version, cutensornet_version};
use crate::test_utils::unique_temp_path;
use crate::test_utils::{RemoveFile, not_a_shared_object, packaged_file, packaged_path};
use crate::{
    AuditedComponent, FoundAtPath, LibraryFault, LibraryReport, LibrarySource, PackagedLibraries,
    Version,
    libraries::{
        Candidate, NativeLibrary, cuda_runtime::CudaRuntime, cutensornet::CuTensorNet, inspect,
        open_file, other_copies, search_candidates,
    },
};
use std::ffi::OsString;
use std::path::{Path, PathBuf};

/// An empty report of `L`, as discovery starts it once `L` is open.
fn opened<L: NativeLibrary>() -> LibraryReport {
    LibraryReport {
        name: L::NAME,
        path: Some(PathBuf::from("/fixture/library.so")),
        attempts_before_load: Vec::new(),
        versions: Vec::new(),
        faults: Vec::new(),
        other_copies: Vec::new(),
        source: None,
    }
}

/// The reason the CUDA Runtime is refused with `value` as
/// `QDK_CUDART_LIBRARY`, once the fault is checked to be an invalid
/// override whose message names the variable and the path as set, and
/// keeps the system loader's message when the path was given to it.
fn refusal_reason(value: impl Into<OsString>) -> &'static str {
    let value = value.into();
    let refused =
        open_file::<CudaRuntime>(|_| Some(value.clone()), &PackagedLibraries::default()).map(drop);
    let Err(
        fault @ LibraryFault::InvalidOverride {
            variable: "QDK_CUDART_LIBRARY",
            path,
            reason,
            loader_message,
        },
    ) = &refused
    else {
        panic!("{value:?} is refused as an invalid override: {refused:?}");
    };
    assert_eq!(path.as_os_str(), value, "the fault keeps the path as set");
    let message = fault.to_string();
    for named in ["QDK_CUDART_LIBRARY", &*path.display().to_string()] {
        assert!(message.contains(named), "{named} is named: {message}");
    }
    match loader_message {
        Some(said) => assert!(message.contains(said), "the loader's message: {message}"),
        None => assert!(
            path.is_relative(),
            "an absolute path is given to the loader"
        ),
    }
    reason
}

/// A user who sets the variable wrong is refused, and the reason alone says
/// which mistake to fix: a relative path (`libcudart.so.12` would let the
/// system loader pick any copy on its search path), a mistyped path, a
/// folder, a link left behind by an uninstalled library, a path through a
/// file, or a path that cannot be inspected. Each kind of mistake has
/// its own reason. The mistakes that leave no file there share one.
#[test]
fn an_invalid_override_is_refused_with_why() {
    let mut rows = vec![
        (
            "a relative path",
            PathBuf::from("libcudart.so.12"),
            "absolute",
        ),
        (
            "a mistyped path",
            unique_temp_path("missing-override"),
            "does not exist",
        ),
        ("a folder", std::env::temp_dir(), "file"),
    ];
    let dangling = unique_temp_path("dangling-link");
    std::os::unix::fs::symlink(unique_temp_path("removed-target"), &dangling)
        .expect("the temporary directory is writable");
    rows.push(("a dangling link", dangling.clone(), "does not exist"));
    let _remove_link = RemoveFile(dangling);
    let (file, _remove_file) = not_a_shared_object("override-parent-file");
    rows.push((
        "a path through a file",
        file.join("libcudart.so.12"),
        "does not exist",
    ));
    let (looping, locked_dir, _remove_unreadable) = unreadable_paths();
    rows.push(("a symlink loop", looping, "cannot be inspected"));
    // Root reads a directory whatever its mode, so the row runs only where
    // the mode applies.
    if std::fs::read_dir(&locked_dir).is_err() {
        rows.push((
            "a file in a directory the user cannot search",
            locked_dir.join("libcudart.so.12"),
            "permission denied",
        ));
    }
    let mut reasons = Vec::new();
    for (case, path, expected) in rows {
        let reason = refusal_reason(path);
        assert!(reason.contains(expected), "{case}: {reason}");
        reasons.push((expected, reason));
    }
    for (i, (kind, reason)) in reasons.iter().enumerate() {
        for (other_kind, other_reason) in &reasons[..i] {
            assert!(
                kind == other_kind || reason != other_reason,
                "{reason:?} is given for two kinds of mistake: {reasons:?}"
            );
        }
    }
}

/// A user whose override names a file the system loader refuses reads that
/// it failed to load, with the loader's message, rather than that the
/// variable is wrong. Nothing else is tried. The rows are a file that is
/// not a library for this host, and a file the process cannot read, whose
/// path can be inspected.
#[test]
fn an_override_naming_a_file_the_loader_refuses_failed_to_load() {
    use std::os::unix::fs::PermissionsExt;
    let (not_a_library, _remove) = not_a_shared_object("override-refused");
    let (unreadable, _remove_unreadable) = not_a_shared_object("override-unreadable");
    std::fs::set_permissions(&unreadable, std::fs::Permissions::from_mode(0o000))
        .expect("the test created the file");
    let mut rows = vec![("a file that is not a library", not_a_library)];
    // Root reads a file whatever its mode, so the row runs only where the
    // mode applies.
    if std::fs::File::open(&unreadable).is_err() {
        rows.push(("a file the process cannot read", unreadable));
    }
    for (case, path) in rows {
        let fault = open_file::<CudaRuntime>(
            |_| Some(OsString::from(&path)),
            &PackagedLibraries::default(),
        )
        .map(drop)
        .expect_err("the file is not a library");
        let LibraryFault::LoadFailed { attempt } = &fault else {
            panic!("{case}: the loader refused the file: {fault:?}");
        };
        assert_eq!(
            (&attempt.path, attempt.source, attempt.found),
            (&path, LibrarySource::Override, Some(FoundAtPath::Something)),
            "{case}"
        );
        assert!(
            !attempt.message.is_empty(),
            "{case}: the loader's message is kept"
        );
    }
}

/// Two links naming each other, and a directory with no permissions,
/// removed (the directory's permissions restored first) when the guard is
/// dropped.
pub(super) fn unreadable_paths() -> (PathBuf, PathBuf, RemoveUnreadable) {
    use std::os::unix::fs::PermissionsExt;
    let (first, second) = (unique_temp_path("loop-a"), unique_temp_path("loop-b"));
    std::os::unix::fs::symlink(&second, &first).expect("the temporary directory is writable");
    std::os::unix::fs::symlink(&first, &second).expect("the temporary directory is writable");
    let locked_dir = unique_temp_path("locked-dir");
    std::fs::create_dir(&locked_dir).expect("the temporary directory is writable");
    std::fs::set_permissions(&locked_dir, std::fs::Permissions::from_mode(0o000))
        .expect("the test created the directory");
    let guard = RemoveUnreadable {
        links: [first.clone(), second],
        locked_dir: locked_dir.clone(),
    };
    (first, locked_dir, guard)
}

pub(super) struct RemoveUnreadable {
    links: [PathBuf; 2],
    locked_dir: PathBuf,
}

impl Drop for RemoveUnreadable {
    fn drop(&mut self) {
        use std::os::unix::fs::PermissionsExt;
        for link in &self.links {
            let _ = std::fs::remove_file(link);
        }
        let _ = std::fs::set_permissions(&self.locked_dir, std::fs::Permissions::from_mode(0o700));
        let _ = std::fs::remove_dir(&self.locked_dir);
    }
}

/// A user who sets `QDK_CUDART_LIBRARY` changes where the CUDA Runtime is
/// loaded from, and only that: cuTensorNet is still looked for without an
/// override.
#[test]
fn each_library_is_overridden_by_its_own_variable() {
    let read_variable = |variable: &'static str| {
        (variable == "QDK_CUDART_LIBRARY").then(|| OsString::from("libcudart.so.12"))
    };
    let no_package = PackagedLibraries::default();
    let cudart = open_file::<CudaRuntime>(read_variable, &no_package).map(drop);
    assert!(
        matches!(
            cudart,
            Err(LibraryFault::InvalidOverride {
                variable: "QDK_CUDART_LIBRARY",
                ..
            })
        ),
        "the relative override is refused: {cudart:?}"
    );
    let cutensornet = open_file::<CuTensorNet>(read_variable, &no_package).map(drop);
    assert!(
        !matches!(cutensornet, Err(LibraryFault::InvalidOverride { .. })),
        "no cuTensorNet override is set: {cutensornet:?}"
    );
}

/// Each candidate's path and source, to compare whole lists.
fn sourced(candidates: Vec<Candidate>) -> Vec<(PathBuf, LibrarySource)> {
    candidates
        .into_iter()
        .map(|candidate| (candidate.path, candidate.source))
        .collect()
}

/// Without an override or a packaged file, each library's file name is
/// tried first, so the system loader's search (`LD_LIBRARY_PATH`, a
/// library's run path, the loader's cache) decides, then the paths NVIDIA's
/// packages install it at. Each candidate says which of the two it is.
#[test]
fn without_an_override_the_file_name_is_tried_before_the_default_paths() {
    let no_package = PackagedLibraries::default();
    let cudart = search_candidates::<CudaRuntime>(&no_package);
    let cutensornet = search_candidates::<CuTensorNet>(&no_package);
    assert_eq!(
        sourced(cudart),
        [
            ("libcudart.so.12", LibrarySource::SystemSearch),
            (
                "/usr/local/cuda-12.9/targets/x86_64-linux/lib/libcudart.so.12",
                LibrarySource::DefaultPath
            )
        ]
        .map(|(path, source)| (PathBuf::from(path), source))
    );
    assert_eq!(
        sourced(cutensornet),
        [
            ("libcutensornet.so.2", LibrarySource::SystemSearch),
            (
                "/usr/lib/x86_64-linux-gnu/libcuquantum/12/libcutensornet.so.2",
                LibrarySource::DefaultPath
            )
        ]
        .map(|(path, source)| (PathBuf::from(path), source))
    );
}

/// A packaged file is tried first, before the system loader's search. So a
/// user who installed NVIDIA's Python wheels needs no `LD_LIBRARY_PATH`,
/// and the wheel's copy is used even where the search would find another.
/// A packager's list holds every file it installed, of every library. Each
/// library tries only the file of its own name: the CUDA Runtime's file is
/// not tried as cuTensorNet, and a file of another version of cuTensorNet
/// is not tried at all. Of two files of one name, only the first listed is
/// tried.
#[test]
fn a_packaged_file_is_tried_first_only_for_the_library_it_is_named() {
    let packaged = PackagedLibraries {
        files: [
            "/env/nvidia/cuda_runtime/lib/libcudart.so.12",
            "/env/cuquantum/lib/libcutensornet.so.3",
            "/env/torch/lib/libcudart.so.12",
        ]
        .map(PathBuf::from)
        .to_vec(),
        install_command: None,
    };
    let no_package = sourced(search_candidates::<CuTensorNet>(
        &PackagedLibraries::default(),
    ));
    assert_eq!(
        sourced(search_candidates::<CudaRuntime>(&packaged)),
        std::iter::once((
            PathBuf::from("/env/nvidia/cuda_runtime/lib/libcudart.so.12"),
            LibrarySource::Packaged
        ))
        .chain(sourced(search_candidates::<CudaRuntime>(
            &PackagedLibraries::default()
        )))
        .collect::<Vec<_>>(),
        "the first file of its name, then the file name and the default paths"
    );
    assert_eq!(
        sourced(search_candidates::<CuTensorNet>(&packaged)),
        no_package,
        "no packaged file is tried"
    );
}

/// The packaged files `files`, with no install command.
fn packaged(files: &[&Path]) -> PackagedLibraries {
    PackagedLibraries {
        files: files.iter().map(|file| file.to_path_buf()).collect(),
        install_command: None,
    }
}

/// The other copies of `L` reported beside `loaded`, among the test's own
/// files (a host's system copies, if any, left out).
fn other_test_copies<L: NativeLibrary>(
    loaded: &Path,
    packaged: &PackagedLibraries,
) -> Vec<PathBuf> {
    let temporary = unique_temp_path("");
    let directory = temporary
        .parent()
        .expect("a temporary file has a directory");
    other_copies::<L>(loaded, packaged)
        .into_iter()
        .filter(|path| path.starts_with(directory))
        .collect()
}

/// A user who overrides the CUDA Runtime while a wheel's copy is installed
/// is told of the wheel's copy.
#[test]
fn a_wheels_copy_beside_an_override_is_another_copy() {
    let (loaded, _remove_loaded) = not_a_shared_object("loaded-copy");
    let (wheel, _remove_wheel) = packaged_file::<CudaRuntime>("wheel-copy");
    assert_eq!(
        other_test_copies::<CudaRuntime>(&loaded, &packaged(&[&wheel])),
        vec![wheel.clone()]
    );
}

/// A path that names the loaded file, through a link or not, or a file of
/// another library, is no other copy. A user with no override is told of
/// none when the CUDA Runtime was loaded from the wheel, when the wheel
/// holds a link to the file loaded, or when it was loaded through a link to
/// the wheel's file. cuTensorNet's other copies are looked for among its
/// own paths only, so the CUDA Runtime's wheel is none. Each row is a scene
/// and the other copies reported in it.
#[test]
fn a_path_to_the_loaded_file_or_another_library_is_no_other_copy() {
    let (wheel, _remove_wheel) = packaged_file::<CudaRuntime>("loaded-wheel-copy");
    let (cutensornet, _remove_cutensornet) = not_a_shared_object("loaded-cutensornet");
    let (loaded, _remove_loaded) = not_a_shared_object("loaded-linked");
    let (link_to_loaded, _remove_link) = packaged_path::<CudaRuntime>("link-to-loaded");
    std::os::unix::fs::symlink(&loaded, &link_to_loaded).expect("a link is made");
    let loaded_link = unique_temp_path("loaded-link");
    std::os::unix::fs::symlink(&wheel, &loaded_link).expect("a link is made");
    let _remove_loaded_link = RemoveFile(loaded_link.clone());
    for (scene, copies) in [
        (
            "the wheel's copy loaded",
            other_test_copies::<CudaRuntime>(&wheel, &packaged(&[&wheel])),
        ),
        (
            "a link in the wheel to the file loaded",
            other_test_copies::<CudaRuntime>(&loaded, &packaged(&[&link_to_loaded])),
        ),
        (
            "the wheel's file loaded through a link",
            other_test_copies::<CudaRuntime>(&loaded_link, &packaged(&[&wheel])),
        ),
        (
            "cuTensorNet beside the CUDA Runtime's wheel",
            other_test_copies::<CuTensorNet>(&cutensornet, &packaged(&[&wheel])),
        ),
    ] {
        assert_eq!(copies, Vec::<PathBuf>::new(), "{scene}");
    }
}

/// A library with no fault is bound to its table, and its versions are
/// reported.
#[test]
fn a_library_without_a_fault_is_bound_to_its_table() {
    let mut report = opened::<CuTensorNet>();
    let functions = inspect::<CuTensorNet, _>(&StandInResolver::audited(), &mut report);
    assert!(functions.is_some(), "the library has no fault");
    assert_eq!(report.faults, []);
    assert_eq!(
        report.versions,
        [
            Version {
                component: "cuTensorNet",
                value: 21_300
            },
            Version {
                component: "cuTensorNet's CUDA Runtime",
                value: 12_090
            },
        ]
    );
}

/// A library at fault is not bound, and every fault is reported, so the
/// user learns the cause beside the symptom. A cuTensorNet 2.14 that lacks
/// functions the crate binds reports both the missing functions and its
/// version, the cause. One with every function but that version is refused
/// all the same.
#[test]
fn a_library_at_fault_is_not_bound_and_reports_every_fault() {
    let cutensornet_2_14 = || {
        StandInResolver::audited().with(
            "cutensornetGetVersion",
            cutensornet_version::<21_400> as *const (),
        )
    };
    let missing = |symbol| LibraryFault::MissingRequiredSymbol { symbol };
    let unsupported = LibraryFault::UnsupportedVersion {
        component: AuditedComponent::CuTensorNet,
        found: 21_400,
        supported: 21_300,
    };
    for (resolver, faults) in [
        (
            cutensornet_2_14()
                .without("cutensornetGateSplit")
                .without("cutensornetTensorQR"),
            vec![
                missing("cutensornetGateSplit"),
                missing("cutensornetTensorQR"),
                unsupported.clone(),
            ],
        ),
        (cutensornet_2_14(), vec![unsupported]),
    ] {
        let mut report = opened::<CuTensorNet>();
        let functions = inspect::<CuTensorNet, _>(&resolver, &mut report);
        assert!(functions.is_none(), "the library is at fault: {faults:?}");
        assert_eq!(report.faults, faults);
        assert_eq!(report.version("cuTensorNet"), Some(21_400));
    }
}

/// Checks a resolver's functions as one library's, and returns its report.
type Inspect = fn(&StandInResolver) -> LibraryReport;

/// The report of `L` once `resolver`'s functions are checked as `L`'s.
fn inspected<L: NativeLibrary>(resolver: &StandInResolver) -> LibraryReport {
    let mut report = opened::<L>();
    let functions = inspect::<L, _>(resolver, &mut report);
    assert!(functions.is_none(), "a required function is missing");
    report
}

/// A library without one of its version functions has that version not
/// read, and the missing function is its fault. Every other version is
/// still read and checked, so a wrong one is reported beside it. That holds
/// also when the CUDA Runtime lacks `cudaGetErrorString`, which only words
/// a failed read.
#[test]
fn a_missing_version_function_hides_only_its_own_version() {
    /// A library checked with some of its functions withheld or replaced,
    /// the faults it must report, a version it must leave unread, and one
    /// it must still read.
    struct Case {
        inspected: Inspect,
        resolver: StandInResolver,
        faults: Vec<LibraryFault>,
        unread: Option<&'static str>,
        read: &'static str,
    }
    let missing = |symbol| LibraryFault::MissingRequiredSymbol { symbol };
    let unsupported = |component, found, supported| LibraryFault::UnsupportedVersion {
        component,
        found,
        supported,
    };
    let cases = [
        Case {
            inspected: inspected::<CuTensorNet>,
            resolver: StandInResolver::audited()
                .without("cutensornetGetVersion")
                .with(
                    "cutensornetGetCudartVersion",
                    cutensornet_version::<12_080> as *const (),
                ),
            faults: vec![
                missing("cutensornetGetVersion"),
                unsupported(AuditedComponent::CuTensorNetCudaRuntime, 12_080, 12_090),
            ],
            unread: Some("cuTensorNet"),
            read: "cuTensorNet's CUDA Runtime",
        },
        Case {
            inspected: inspected::<CuTensorNet>,
            resolver: StandInResolver::audited()
                .without("cutensornetGetCudartVersion")
                .with(
                    "cutensornetGetVersion",
                    cutensornet_version::<21_400> as *const (),
                ),
            faults: vec![
                missing("cutensornetGetCudartVersion"),
                unsupported(AuditedComponent::CuTensorNet, 21_400, 21_300),
            ],
            unread: Some("cuTensorNet's CUDA Runtime"),
            read: "cuTensorNet",
        },
        Case {
            inspected: inspected::<CudaRuntime>,
            resolver: StandInResolver::audited().without("cudaRuntimeGetVersion"),
            faults: vec![missing("cudaRuntimeGetVersion")],
            unread: Some("CUDA Runtime"),
            read: "CUDA driver",
        },
        Case {
            inspected: inspected::<CudaRuntime>,
            resolver: StandInResolver::audited()
                .without("cudaDriverGetVersion")
                .with("cudaRuntimeGetVersion", cuda_version::<13_000> as *const ()),
            faults: vec![
                missing("cudaDriverGetVersion"),
                unsupported(AuditedComponent::CudaRuntime, 13_000, 12_090),
            ],
            unread: Some("CUDA driver"),
            read: "CUDA Runtime",
        },
        Case {
            inspected: inspected::<CudaRuntime>,
            resolver: StandInResolver::audited()
                .without("cudaGetErrorString")
                .with("cudaRuntimeGetVersion", cuda_version::<13_000> as *const ()),
            faults: vec![
                missing("cudaGetErrorString"),
                unsupported(AuditedComponent::CudaRuntime, 13_000, 12_090),
            ],
            unread: None,
            read: "CUDA driver",
        },
    ];
    for Case {
        inspected,
        resolver,
        faults,
        unread,
        read,
    } in cases
    {
        let report = inspected(&resolver);
        assert_eq!(report.faults, faults);
        if let Some(unread) = unread {
            assert_eq!(report.version(unread), None);
        }
        assert!(report.version(read).is_some(), "{read} is read");
    }
}
