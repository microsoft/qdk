// Copyright (c) Microsoft Corporation.
// Licensed under the MIT License.

//! [`GpuSetup`]: that a user reads what was found, whether the setup is
//! ready, and for each kind of problem, the fix that applies to it.
//!
//! The tests check what each message names (a library, a variable, a
//! path, a version, `nvidia-smi`, a command), the word that tells one kind
//! of remedy or outcome from another (restart, unset, not read, not tried)
//! and the report's labels. They never check a message's full text, so
//! that a reworded message keeps its tests.
//!
//! This file tests the report and whether the setup is ready;
//! `tests/advice.rs` tests the fix for each kind of problem, and
//! `tests/scenarios.rs` builds the setups both check. The reading of the
//! devices is tested beside it (`device_report/tests.rs`).

#[cfg(unix)]
mod advice;
#[cfg(unix)]
mod scenarios;

use crate::{AvailabilityError, GpuSetup, gpu_setup::LoadedSetup, setup_guide::SetupGuide};

/// The setup of a host where discovery gave `loaded`, with the setup
/// guides `guides`, checked with no packager's install command. It is the
/// one place the tests build a [`GpuSetup`] from its parts, so that a
/// change of its fields changes the scenarios' helpers alone.
fn checked(loaded: Result<LoadedSetup, AvailabilityError>, guides: Vec<SetupGuide>) -> GpuSetup {
    GpuSetup {
        loaded,
        guides,
        install_command: None,
    }
}

/// The advice of `setup`, which has a problem. The asserts are
/// preconditions every advice test shares, not the rule a test checks. A
/// problem leaves the setup unready, and the report ends with that status
/// and its fix.
fn advice(setup: &GpuSetup) -> String {
    assert!(!setup.is_ready(), "a problem leaves the setup unready");
    let advice = setup.advice().expect("a problem has advice");
    assert!(
        setup
            .to_string()
            .ends_with(&format!("\nGPU setup: not ready\nto fix: {advice}")),
        "the report ends with the status and the fix: {setup}"
    );
    advice
}

/// Off Linux x86-64 the advice says where the GPU engine runs. There, the
/// check stops at discovery, with no device read and no trial run, and
/// advises so.
#[test]
fn an_unsupported_platform_is_advised_where_the_engine_runs() {
    let mut setups = vec![checked(
        Err(AvailabilityError::UnsupportedPlatform {
            platform: "macos aarch64".to_string(),
        }),
        Vec::new(),
    )];
    if cfg!(not(all(target_os = "linux", target_arch = "x86_64"))) {
        setups.push(GpuSetup::check(&crate::PackagedLibraries::default()));
    }
    for setup in &setups {
        let advice = advice(setup);
        assert!(advice.contains("Linux x86-64"), "{advice}");
    }
}

/// The tests of the report and the readiness on a host that can load
/// libraries.
#[cfg(unix)]
mod on_unix {
    use std::{error::Error, path::PathBuf, sync::Arc};

    use canonical_mps::CanonicalMpsEngine;

    use super::{
        advice,
        scenarios::{
            GateSplitIgnoringItsGate, INVALID_ELF_HEADER, NO_SUCH_FILE, PERMISSION_DENIED,
            WRONG_ELF_CLASS, a100, audited_report, audited_with, capability, cuda_runtime_12_8,
            device_of, failed, failed_trial_run, fake_algebra, fake_algebra_on, found,
            found_but_not_loaded, loaded, loaded_after_two_failed_attempts, not_found,
            override_not_loaded, setup, shows_with_its_causes, unreadable_devices, unusable,
            with_devices, with_driver, with_trial_run,
        },
    };
    use crate::{
        AvailabilityError, CudaMpsEngine, GpuSetup, LibraryFault,
        engine::native_calls::fake_libraries::FakeLibraries,
        gpu_setup::{device_report::DeviceReport, run_trial},
    };

    /// The line of `report` that starts with `label`.
    fn line<'a>(report: &'a str, label: &str) -> &'a str {
        report
            .lines()
            .find(|line| line.starts_with(label))
            .unwrap_or_else(|| panic!("a line {label:?} in {report}"))
    }

    /// A user whose libraries were found and whose device ran the trial run
    /// reads each library's path and version, the driver's CUDA, how many
    /// devices there are, which one the GPU engine runs on with its compute
    /// capability and memory, that the trial run passed, and that the setup
    /// is ready, with nothing to fix.
    #[test]
    fn a_ready_setup_lists_what_was_found_and_nothing_to_fix() {
        let ready = setup(with_devices(
            loaded(audited_report(), Some(a100())),
            Ok(DeviceReport {
                count: 2,
                engine_device: Some(a100()),
            }),
        ));
        assert!(ready.is_ready());
        assert_eq!(ready.advice(), None);
        let report = ready.to_string();
        for (label, items) in [
            (
                "cuTensorNet:",
                &["/env/cuquantum/lib/libcutensornet.so.2", "2.13.0", "12.9"][..],
            ),
            (
                "CUDA Runtime:",
                &["/env/nvidia/cuda_runtime/lib/libcudart.so.12", "12.9"],
            ),
            ("CUDA driver:", &["12.8"]),
            ("CUDA devices: 2", &["8.0", "79.0", "80.0"]),
            ("trial run on CUDA device 0:", &["passed"]),
            ("GPU setup:", &["ready"]),
        ] {
            let line = line(&report, label);
            for item in items {
                assert!(line.contains(item), "{item:?} in {line:?}");
            }
        }
        assert!(
            !report.contains("not ready") && !report.contains("to fix"),
            "{report}"
        );
    }

    /// The trial run, on an engine whose libraries compute right (the fake
    /// libraries, which simulate cuTensorNet and the CUDA Runtime on the CPU),
    /// reads a probability the check takes for right. A check that took its
    /// own run for wrong would refuse every sound host.
    #[test]
    fn a_trial_run_on_an_engine_that_computes_right_is_ready() {
        let engine = CudaMpsEngine::new(fake_algebra());
        let setup = setup(with_trial_run(
            loaded(audited_report(), Some(a100())),
            run_trial(&engine),
        ));
        assert!(setup.is_ready(), "{setup}");
    }

    /// Libraries whose tensor computation is broken can still upload and
    /// read sites right. The trial run makes them compute an entangling
    /// gate. So a gate split that fails, or that ignores its gate, leaves
    /// the setup unready, advised by the trial run. Each row is the trial
    /// run on such libraries.
    #[test]
    fn a_trial_run_on_libraries_whose_gate_split_is_faulty_is_not_ready() {
        let failing = Arc::new(FakeLibraries::new());
        failing.fail("gate_split", 1);
        let gateless = GateSplitIgnoringItsGate(fake_algebra());
        for trial_run in [
            run_trial(&CudaMpsEngine::new(fake_algebra_on(failing))),
            run_trial(&CanonicalMpsEngine::new(gateless)),
        ] {
            let setup = setup(with_trial_run(
                loaded(audited_report(), Some(a100())),
                trial_run,
            ));
            assert!(!setup.is_ready(), "{setup}");
            let advice = advice(&setup);
            assert!(advice.contains("trial run"), "{advice}");
        }
    }

    /// The trial run's line speaks of the trial run alone, and the status
    /// line of the whole setup: a trial run that passed after an earlier
    /// step met a problem reads `passed`, while the setup reads not ready
    /// and is advised that step's fix. The rows partition the devices
    /// step's problems: a device read below the compute capability floor,
    /// and devices that could not be read. Each row is the scenario, the
    /// devices step's outcome, and what its fix names.
    #[test]
    fn a_passing_trial_run_leaves_a_setup_with_an_earlier_problem_not_ready() {
        let unreadable = unreadable_devices().to_string();
        let rows = [
            (
                "a device of compute capability 7.0",
                Ok(DeviceReport {
                    count: 1,
                    engine_device: Some(device_of(capability(7, 0))),
                }),
                "7.0",
            ),
            (
                "devices that could not be read",
                Err(unreadable_devices()),
                unreadable.as_str(),
            ),
        ];
        for (scenario, devices, fix_names) in rows {
            let setup = setup(with_trial_run(
                with_devices(loaded(audited_report(), Some(a100())), devices),
                run_trial(&CudaMpsEngine::new(fake_algebra())),
            ));
            let report = setup.to_string();
            let trial_run = line(&report, "trial run on CUDA device 0:");
            let status = line(&report, "GPU setup:");
            assert!(
                trial_run.contains("passed") && status.contains("not ready"),
                "{scenario}: {report}"
            );
            let advice = advice(&setup);
            assert!(advice.contains(fix_names), "{scenario}: {advice}");
        }
    }

    /// A failed discovery reports what it found of each library beside each
    /// fault: the usable one's path and versions, and those a library at
    /// fault reported (a library not loaded shows its attempts and that it
    /// was not loaded, with no path). It also reports that no device was
    /// read and no trial run tried.
    #[test]
    fn a_failed_discovery_reports_what_it_found_its_faults_and_no_trial_run() {
        let missing_cutensornet = audited_with("cuTensorNet", |cutensornet| {
            cutensornet.faults = vec![not_found("libcutensornet.so.2")];
            cutensornet.path = None;
            cutensornet.source = None;
            cutensornet.versions.clear();
        });
        let old_cuda_runtime = audited_with("CUDA Runtime", |cuda_runtime| {
            cuda_runtime.faults = vec![cuda_runtime_12_8()];
            cuda_runtime.path = Some(PathBuf::from("/opt/cuda-12.8/libcudart.so.12"));
            cuda_runtime.versions[0].value = 12_080;
        });
        let old_version = cuda_runtime_12_8().to_string();
        for (report, expected, absent) in [
            (
                missing_cutensornet,
                vec![
                    (
                        "CUDA Runtime:",
                        vec!["/env/nvidia/cuda_runtime/lib/libcudart.so.12", "12.9"],
                    ),
                    ("CUDA driver:", vec!["12.8"]),
                    ("cuTensorNet failed to load", vec!["libcutensornet.so.2"]),
                    ("cuTensorNet: not loaded", vec![]),
                ],
                Some("cuTensorNet: `"),
            ),
            (
                old_cuda_runtime,
                vec![
                    (
                        "CUDA Runtime:",
                        vec!["/opt/cuda-12.8/libcudart.so.12", "12.8"],
                    ),
                    ("CUDA Runtime at fault:", vec![old_version.as_str()]),
                    (
                        "cuTensorNet:",
                        vec!["/env/cuquantum/lib/libcutensornet.so.2", "2.13.0", "12.9"],
                    ),
                ],
                None,
            ),
        ] {
            let report = failed(AvailabilityError::Unusable(report)).to_string();
            for (label, items) in expected.into_iter().chain([
                ("CUDA devices:", vec!["not read"]),
                ("trial run on CUDA device 0:", vec!["not tried"]),
            ]) {
                let line = line(&report, label);
                for item in items {
                    assert!(line.contains(item), "{item:?} in {line:?}");
                }
            }
            if let Some(absent) = absent {
                assert!(
                    !report.lines().any(|line| line.starts_with(absent)),
                    "no {absent:?} in {report}"
                );
            }
        }
    }

    /// A host with no CUDA device, or with no NVIDIA driver, for which CUDA
    /// reports version 0, reads "none" on that item's line, never a zero
    /// version (a driver for CUDA 0.0). Each row is the line's label and the
    /// host's report.
    #[test]
    fn an_absent_device_or_driver_is_shown_as_none() {
        for (label, report) in [
            ("CUDA devices:", audited_report()),
            ("CUDA driver:", with_driver(0)),
        ] {
            let report = found(report, None).to_string();
            let line = line(&report, label);
            assert!(line.contains("none") && !line.contains("0.0"), "{line:?}");
        }
    }

    /// A step that failed is shown on its line with its error and each of
    /// the error's causes. The devices line shows the CUDA Runtime's error.
    /// The trial run's line shows the engine's error, which says only that
    /// its algebra failed, then the algebra's, which says why. Each row is
    /// the line's label, the setup, and the error the step failed with.
    #[test]
    fn a_failed_step_is_shown_on_its_line_with_its_error_and_causes() {
        let trial_run_error = failed_trial_run().expect_err("the trial run failed");
        assert!(
            trial_run_error.source().is_some(),
            "the engine's error has the algebra's as its cause"
        );
        let rows: [(&str, GpuSetup, &dyn Error); 2] = [
            (
                "CUDA devices:",
                setup(with_devices(
                    loaded(audited_report(), Some(a100())),
                    Err(unreadable_devices()),
                )),
                &unreadable_devices(),
            ),
            (
                "trial run on CUDA device 0:",
                setup(with_trial_run(
                    loaded(audited_report(), Some(a100())),
                    failed_trial_run(),
                )),
                &trial_run_error,
            ),
        ];
        for (label, setup, error) in rows {
            let report = setup.to_string();
            let line = line(&report, label);
            assert!(shows_with_its_causes(line, error), "{line:?}");
        }
    }

    /// Each candidate the system loader failed to open is shown on a line of
    /// its own, in the order tried, naming where it comes from, its path or
    /// file name, and the loader's message recorded for it; then the copy
    /// loaded, or that the library was not loaded, which repeats no
    /// attempt. The rows partition the attempts' outcomes: failed attempts
    /// before a fallback loaded, attempts of which none loaded, and an
    /// override that did not load. Each row is the scenario, then each
    /// attempt's source word, path and message, in order, then the line
    /// that follows them. Each attempt's message differs from the others
    /// of its row and does not hold its path, so a report that shows a
    /// reason of its own, rather than the one recorded, fails. A packaged
    /// candidate is named a path, since nothing may be there.
    #[test]
    fn each_failed_attempt_is_shown_in_order_with_its_source_path_and_message() {
        /// A scenario, each attempt's source word, path and message, and the
        /// next line.
        type Row<'a> = (GpuSetup, &'a [(&'a str, &'a str, &'a str)], &'a str);
        let (search, default) = ("libcutensornet.so.2", "/usr/lib/libcutensornet.so.2");
        let rows: [Row<'_>; 3] = [
            (
                found(loaded_after_two_failed_attempts(), Some(a100())),
                &[
                    (
                        "packaged path",
                        "/env/cuquantum/lib/libcutensornet.so.2",
                        NO_SUCH_FILE,
                    ),
                    ("search", search, INVALID_ELF_HEADER),
                ],
                "cuTensorNet: `/usr/lib/libcutensornet.so.2`",
            ),
            (
                failed(unusable("cuTensorNet", vec![found_but_not_loaded()])),
                &[
                    ("search", search, NO_SUCH_FILE),
                    ("default", default, WRONG_ELF_CLASS),
                ],
                "cuTensorNet: not loaded",
            ),
            (
                failed(unusable("cuTensorNet", vec![override_not_loaded()])),
                &[(
                    "override",
                    "/opt/override/libcutensornet.so.2",
                    PERMISSION_DENIED,
                )],
                "cuTensorNet: not loaded",
            ),
        ];
        for (setup, attempts, next) in rows {
            let report = setup.to_string();
            let shown: Vec<(&str, &str, &str)> = report
                .lines()
                .filter_map(|line| line.strip_prefix("cuTensorNet failed to load from "))
                .map(|attempt| {
                    let (source, rest) = attempt.split_once(" `").expect("a source, then a path");
                    let (path, message) = rest.split_once("`: ").expect("a path, then a message");
                    (source, path, message)
                })
                .collect();
            assert_eq!(shown.len(), attempts.len(), "{report}");
            for ((source, path, message), (word, expected_path, expected_message)) in
                shown.iter().zip(attempts)
            {
                assert!(
                    source.contains(word) && path == expected_path && message == expected_message,
                    "{word:?} `{expected_path}`: {expected_message} in {report}"
                );
            }
            let lines: Vec<&str> = report.lines().collect();
            let last = lines
                .iter()
                .rposition(|line| line.starts_with("cuTensorNet failed to load"))
                .expect("an attempt is shown");
            let after = &lines[last + 1..];
            assert!(
                after.first().is_some_and(|line| line.starts_with(next)),
                "{next:?} after the attempts: {report}"
            );
            assert!(
                shown
                    .iter()
                    .all(|(_, _, message)| !after.iter().any(|line| line.contains(message))),
                "no attempt is shown again: {report}"
            );
        }
    }

    /// An override that is not an absolute path to a file is no candidate:
    /// the library is shown as not loaded, then the override as its fault,
    /// with its path and the reason, and the system loader's message only
    /// when the path was given to it. The rows partition such overrides: an
    /// absolute path with nothing there, which the loader was given, a
    /// relative one and an empty one, which it was not, so nothing follows
    /// their reason.
    #[test]
    fn an_invalid_override_is_shown_as_its_fault_after_the_library_not_loaded() {
        let invalid =
            |path: &str, reason, loader_message: Option<&str>| LibraryFault::InvalidOverride {
                variable: "QDK_CUTENSORNET_LIBRARY",
                path: PathBuf::from(path),
                reason,
                loader_message: loader_message.map(str::to_string),
            };
        let missing = "/opt/missing/libcutensornet.so.2: cannot open shared object file";
        let rows = [
            invalid(
                "/opt/missing/libcutensornet.so.2",
                "path does not exist",
                Some(missing),
            ),
            invalid("libcutensornet.so.2", "path must be absolute", None),
            invalid("", "path must be absolute", None),
        ];
        for fault in rows {
            let LibraryFault::InvalidOverride {
                path,
                reason,
                loader_message,
                ..
            } = &fault
            else {
                unreachable!("each row is an invalid override")
            };
            let report = failed(unusable("cuTensorNet", vec![fault.clone()])).to_string();
            let mut lines = report
                .lines()
                .skip_while(|line| !line.starts_with("cuTensorNet"));
            assert_eq!(lines.next(), Some("cuTensorNet: not loaded"), "{report}");
            let shown = lines.next().unwrap_or_default();
            assert!(
                shown.starts_with("cuTensorNet at fault:")
                    && shown.contains(&format!("`{}`", path.display()))
                    && shown.contains(reason),
                "{shown:?} in {report}"
            );
            match loader_message.as_deref() {
                Some(said) => assert!(shown.contains(said), "{shown:?} in {report}"),
                None => assert!(
                    shown.ends_with(reason),
                    "no loader message after the reason: {shown:?} in {report}"
                ),
            }
            assert!(
                !report.contains("failed to load from"),
                "an invalid override is no attempt: {report}"
            );
        }
    }

    /// A candidate that failed to open before the copy loaded leaves the
    /// setup ready: the loader took a later candidate, and the attempt is
    /// shown only to say which copy it did not take.
    #[test]
    fn failed_attempts_before_a_load_leave_the_setup_ready() {
        let setup = found(loaded_after_two_failed_attempts(), Some(a100()));
        assert!(setup.is_ready(), "{setup}");
        assert_eq!(setup.advice(), None);
    }

    /// A packager's files and install command reach the check. It reports
    /// what discovery finds given those files, and advises a failure with the
    /// packager's command. Here, with no override set, each library's
    /// packaged path is the copy loaded: a link to the C library, which the
    /// system loader opens and which lacks the libraries' functions. So no
    /// search reaches the host's installations, and discovery fails on the
    /// packaged copies alone.
    #[cfg(all(target_os = "linux", target_env = "gnu"))]
    #[test]
    fn the_check_discovers_with_the_packaged_files() {
        use super::scenarios::PIP_INSTALL;
        use crate::LibrarySource;
        use crate::libraries::{cuda_runtime::CudaRuntime, cutensornet::CuTensorNet};
        use crate::test_utils::c_library::packaged_c_library;
        use crate::test_utils::packaged_libraries_for_tests;

        let (cudart, _remove_cudart) = packaged_c_library::<CudaRuntime>("check-packaged-cudart");
        let (cutensornet, _remove_cutensornet) =
            packaged_c_library::<CuTensorNet>("check-packaged-cutensornet");
        let mut packaged = packaged_libraries_for_tests([cudart, cutensornet]);
        packaged.install_command = Some(PIP_INSTALL.to_string());
        let setup = GpuSetup::from_discovery(
            crate::discovery::discover_from(|_| None, &packaged),
            &packaged,
        );
        let advice = advice(&setup);
        let Err(AvailabilityError::Unusable(report)) = &setup.loaded else {
            panic!("discovery refuses the packaged copies: {setup}");
        };
        assert!(
            report
                .libraries
                .iter()
                .all(|library| library.source == Some(LibrarySource::Packaged)),
            "each library's packaged path is the copy loaded: {report:?}"
        );
        assert!(advice.contains(PIP_INSTALL), "{advice}");
    }
}
