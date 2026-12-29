// Copyright (c) Microsoft Corporation.
// Licensed under the MIT License.

//! The rules every library shares, shown on cuTensorNet and the CUDA
//! Runtime. They are how its paths are chosen (the override variable,
//! checked before anything is loaded, or else the library's defaults), and
//! how an open library is checked and reported. Each library's own rules
//! (its table, probes and versions) are tested in its module's file.

#[cfg(all(target_os = "linux", target_env = "gnu"))]
use crate::test_utils::stand_ins::{ALWAYS_PRESENT_LIBRARY, always_present_library};
#[cfg(unix)]
use crate::test_utils::stand_ins::{StandInResolver, cuda_version, cutensornet_version};
use crate::test_utils::unique_temp_path;
#[cfg(unix)]
use crate::test_utils::{RemoveFile, not_a_shared_object};
#[cfg(unix)]
use crate::{
    AuditedComponent, LibraryReport, LibrarySource, Version,
    libraries::{
        Candidate, NativeLibrary, candidates, cuda_runtime::CudaRuntime, cutensornet::CuTensorNet,
        inspect,
    },
};
use crate::{LibraryFault, libraries::validate_override_path};
#[cfg(all(target_os = "linux", target_env = "gnu"))]
use crate::{
    libraries::function_table::{FunctionTable, SymbolResolver, resolve_required},
    libraries::{ProbedVersions, open},
};
use std::ffi::OsString;
use std::path::PathBuf;

/// An empty report of `L`, as discovery starts it once `L` is open.
#[cfg(unix)]
fn opened<L: NativeLibrary>() -> LibraryReport {
    LibraryReport {
        name: L::NAME,
        path: Some(PathBuf::from("/fixture/library.so")),
        versions: Vec::new(),
        faults: Vec::new(),
    }
}

/// The reason `validate_override_path` gives for refusing `value` as
/// `QDK_CUDART_LIBRARY`, once the fault is checked to be an invalid
/// override whose message names the variable and the path as written (on
/// Windows, with its single backslashes).
fn refusal_reason(value: impl Into<OsString>) -> &'static str {
    let value = value.into();
    let refused = validate_override_path("QDK_CUDART_LIBRARY", Some(value.clone()));
    let Err(
        fault @ LibraryFault::InvalidOverride {
            variable: "QDK_CUDART_LIBRARY",
            path,
            reason,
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
    reason
}

/// A user sets the variable to the library's path in their installation,
/// or to a link to it: installations name a library by a link to its
/// versioned file (`libcudart.so.12` is a link). The path is kept as set.
#[test]
fn an_absolute_path_to_a_file_or_a_link_to_one_is_the_override() {
    let file = unique_temp_path("override-file");
    std::fs::write(&file, b"").expect("the temporary directory is writable");
    #[cfg_attr(not(unix), expect(unused_mut, reason = "only Unix adds rows"))]
    let mut overrides = vec![file.clone()];
    #[cfg(unix)]
    let link = {
        let link = unique_temp_path("link-to-file");
        std::os::unix::fs::symlink(&file, &link).expect("the temporary directory is writable");
        overrides.push(link.clone());
        link
    };
    let found: Vec<_> = overrides
        .iter()
        .map(|path| validate_override_path("QDK_CUDART_LIBRARY", Some(path.clone().into())))
        .collect();
    #[cfg(unix)]
    std::fs::remove_file(&link).expect("the test created the link");
    std::fs::remove_file(&file).expect("the test created the file");
    for (path, found) in overrides.into_iter().zip(found) {
        assert_eq!(found.expect("the path names a file"), Some(path));
    }
}

/// A user who sets the variable wrong is refused, and the reason alone says
/// which mistake to fix: a relative path (`libcudart.so.12` would let the
/// system loader pick any copy on its search path), a mistyped path, a
/// folder, a link left behind by an uninstalled library, a path through a
/// file, or a path that exists but cannot be read. Each kind of mistake has
/// its own reason. The mistakes that leave no file there share one.
#[test]
fn an_invalid_override_is_refused_with_why() {
    #[cfg_attr(not(unix), expect(unused_mut, reason = "only Unix adds rows"))]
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
    #[cfg(unix)]
    let _remove = {
        let dangling = unique_temp_path("dangling-link");
        std::os::unix::fs::symlink(unique_temp_path("removed-target"), &dangling)
            .expect("the temporary directory is writable");
        rows.push(("a dangling link", dangling.clone(), "does not exist"));
        let (file, remove_file) = not_a_shared_object("override-parent-file");
        rows.push((
            "a path through a file",
            file.join("libcudart.so.12"),
            "does not exist",
        ));
        let (looping, locked_dir, guard) = unreadable_paths();
        rows.push(("a symlink loop", looping, "cannot be read"));
        // Root reads a directory whatever its mode, so the row runs only
        // where the mode applies.
        if std::fs::read_dir(&locked_dir).is_err() {
            rows.push((
                "a file in a directory the user cannot search",
                locked_dir.join("libcudart.so.12"),
                "permission denied",
            ));
        }
        (RemoveFile(dangling), remove_file, guard)
    };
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

/// Two links naming each other, and a directory with no permissions,
/// removed (the directory's permissions restored first) when the guard is
/// dropped.
#[cfg(unix)]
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

#[cfg(unix)]
pub(super) struct RemoveUnreadable {
    links: [PathBuf; 2],
    locked_dir: PathBuf,
}

#[cfg(unix)]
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
/// loaded from, and only that: cuTensorNet is still looked for at its
/// defaults.
#[cfg(unix)]
#[test]
fn each_library_is_overridden_by_its_own_variable() {
    let (path, _remove) = not_a_shared_object("override-candidate");
    let read_variable =
        |variable: &'static str| (variable == "QDK_CUDART_LIBRARY").then(|| OsString::from(&path));
    let cudart = candidates::<CudaRuntime>(read_variable).expect("the override names a file");
    let cutensornet =
        candidates::<CuTensorNet>(read_variable).expect("no cuTensorNet override is set");
    assert_eq!(sourced(cudart), [(path.clone(), LibrarySource::Override)]);
    assert!(
        sourced(cutensornet)
            .iter()
            .all(|(candidate, source)| *candidate != path && *source != LibrarySource::Override)
    );
}

/// Each candidate's path and source, to compare whole lists.
#[cfg(unix)]
fn sourced(candidates: Vec<Candidate>) -> Vec<(PathBuf, LibrarySource)> {
    candidates
        .into_iter()
        .map(|candidate| (candidate.path, candidate.source))
        .collect()
}

/// Without an override, each library's file name is tried first, so the
/// system loader's search (`LD_LIBRARY_PATH`, a library's run path, the
/// loader's cache) decides, then the paths NVIDIA's packages install it
/// at. Each candidate says which of the two it is.
#[cfg(unix)]
#[test]
fn without_an_override_the_file_name_is_tried_before_the_default_paths() {
    let cudart = candidates::<CudaRuntime>(|_| None).expect("no override is set");
    let cutensornet = candidates::<CuTensorNet>(|_| None).expect("no override is set");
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

/// A library with no fault is bound to its table, and its versions are
/// reported.
#[cfg(unix)]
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
#[cfg(unix)]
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
#[cfg(unix)]
type Inspect = fn(&StandInResolver) -> LibraryReport;

/// The report of `L` once `resolver`'s functions are checked as `L`'s.
#[cfg(unix)]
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
#[cfg(unix)]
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

/// A library that the system loader opens but that lacks a function: the C
/// library, standing in for an NVIDIA library, and a function it does not
/// export.
#[cfg(all(target_os = "linux", target_env = "gnu"))]
struct OpenedWithoutItsFunction;

#[cfg(all(target_os = "linux", target_env = "gnu"))]
struct AbsentFunctionTable;

#[cfg(all(target_os = "linux", target_env = "gnu"))]
impl FunctionTable for AbsentFunctionTable {
    fn resolve<R: SymbolResolver>(resolver: &R) -> Result<Self, Vec<LibraryFault>> {
        let mut missing = Vec::new();
        resolve_required::<R, unsafe extern "C" fn()>(
            resolver,
            &mut missing,
            "qdk_cutensornet_test_absent_function",
        );
        if missing.is_empty() {
            Ok(Self)
        } else {
            Err(missing)
        }
    }
}

#[cfg(all(target_os = "linux", target_env = "gnu"))]
impl NativeLibrary for OpenedWithoutItsFunction {
    const NAME: &'static str = "C library";
    const VARIABLE: &'static str = "QDK_CUTENSORNET_TEST_UNSET_VARIABLE";
    const FILE_NAME: &'static str = ALWAYS_PRESENT_LIBRARY;
    const DEFAULTS: &'static [&'static str] = &[];
    type Functions = AbsentFunctionTable;

    fn probe_versions<R: SymbolResolver>(_resolver: &R) -> ProbedVersions {
        ProbedVersions::default()
    }
}

/// A library that was opened is reported with the path of the file the
/// system loader opened, whatever its faults, so the user sees which copy
/// is at fault.
#[cfg(all(target_os = "linux", target_env = "gnu"))]
#[test]
fn an_opened_library_at_fault_is_reported_with_its_path() {
    let (report, bound) = open::<OpenedWithoutItsFunction>(|_| None);
    assert!(bound.is_none(), "the library lacks a required function");
    assert_eq!(
        report.path.as_deref(),
        Some(always_present_library().path())
    );
    assert_eq!(
        report.faults,
        [LibraryFault::MissingRequiredSymbol {
            symbol: "qdk_cutensornet_test_absent_function"
        }]
    );
}
