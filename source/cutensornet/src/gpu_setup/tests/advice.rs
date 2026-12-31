// Copyright (c) Microsoft Corporation.
// Licensed under the MIT License.

//! The advice of [`GpuSetup`](crate::GpuSetup): for each fault of a
//! library, for the device and the driver, and for a failed trial run, the
//! fix that applies to it. On a host that can load libraries; the advice
//! off Linux x86-64 is tested beside the report.

use canonical_mps::CanonicalMpsError;

use super::{
    advice,
    scenarios::{
        NO_SUCH_FILE, PIP_INSTALL, WRONG_ELF_CLASS, a100, after_its_causes, audited_report,
        audited_with, both_unusable, capability, copy_faults, cuda_message, device_of,
        device_out_of_memory, driver_probe_failed, failed, failed_attempt, failed_device_call,
        failed_trial_run, found, found_but_not_loaded, guides, loaded, not_found,
        override_not_loaded, relative_override, runtime_probe_failed, setup, unusable,
        unusable_driver, with_compute_capability_floors, with_devices, with_driver,
        with_failed_cleanup, with_install_command, with_trial_run, workspace_beyond_free_memory,
    },
};
use crate::{
    AuditedComponent, AvailabilityError, CudaAlgebraError, FoundAtPath, LibraryFault, LibrarySource,
};

/// Each library and the exact build its install names: the versions
/// discovery accepts, as its messages show them. cuTensorNet comes first,
/// as its build also names the CUDA Runtime's.
const INSTALLS: [(&str, &str); 2] = [
    (
        "cuTensorNet",
        "cuTensorNet 2.13.0 (21300) built against the CUDA Runtime 12.9 (12090)",
    ),
    ("CUDA Runtime", "the CUDA Runtime 12.9 (12090)"),
];

/// The libraries whose exact build `advice` advises to install.
fn installed(advice: &str) -> Vec<&'static str> {
    if !advice.contains("install ") {
        return Vec::new();
    }
    let mut rest = advice.to_string();
    INSTALLS
        .iter()
        .filter_map(|(library, build)| {
            let named = rest.contains(build);
            rest = rest.replace(build, "");
            named.then_some(*library)
        })
        .collect()
}

/// Whether `advice` advises the install of `library` alone, at its exact
/// audited build.
fn advises_install_of(advice: &str, library: &str) -> bool {
    installed(advice) == [library]
}

/// Whether `advice` advises the install of every library, at its exact
/// audited build.
fn advises_every_install(advice: &str) -> bool {
    installed(advice).len() == INSTALLS.len()
}

/// Whether `advice` advises the install of any library.
fn advises_an_install(advice: &str) -> bool {
    !installed(advice).is_empty()
}

/// Whether `advice` says to restart the process, which loads what an
/// install brings.
fn advises_restart(advice: &str) -> bool {
    advice.contains("restart")
}

/// A library of which no candidate loaded is advised the install of that
/// library alone, at its exact audited build, or its override, named by
/// its variable. The advice is the same whatever the attempts found: it
/// names no attempt's path, since the report shows each. The rows
/// partition what a candidate's attempt found: a file name the system
/// loader searched for, nothing at an absolute path, something there, or
/// a path that cannot be inspected.
#[test]
fn a_library_not_loaded_is_advised_its_install_or_its_override() {
    for (library, variable, file) in [
        (
            "cuTensorNet",
            "QDK_CUTENSORNET_LIBRARY",
            "libcutensornet.so.2",
        ),
        ("CUDA Runtime", "QDK_CUDART_LIBRARY", "libcudart.so.12"),
    ] {
        let path = format!("/usr/lib/{file}");
        let at_path = |found| {
            failed_attempt(
                &path,
                LibrarySource::DefaultPath,
                Some(found),
                WRONG_ELF_CLASS,
            )
        };
        for (found_at_path, attempt) in [
            (
                "a file name",
                failed_attempt(file, LibrarySource::SystemSearch, None, NO_SUCH_FILE),
            ),
            ("nothing at a path", at_path(FoundAtPath::Nothing)),
            ("something at a path", at_path(FoundAtPath::Something)),
            (
                "a path that cannot be inspected",
                at_path(FoundAtPath::CannotInspect),
            ),
        ] {
            let fault = LibraryFault::NoCandidateLoaded {
                attempts: vec![attempt],
            };
            let advice = advice(&failed(unusable(library, vec![fault])));
            assert!(
                advises_install_of(&advice, library)
                    && advice.contains(variable)
                    && !advice.contains(&path),
                "{library}, {found_at_path}: {advice}"
            );
        }
    }
}

/// A library loaded but not the audited version, or lacking a function,
/// is advised the install of its exact audited build, or its override,
/// wherever the copy was found. When its override named the copy, no
/// install displaces it, so only the override is advised: set it to the
/// audited build, or unset it. So is an override whose copy did not load.
/// Each fault of a loaded copy is tried from each source.
#[test]
fn a_copy_at_fault_is_advised_the_install_unless_its_override_named_it() {
    let sources = [
        LibrarySource::Override,
        LibrarySource::Packaged,
        LibrarySource::DefaultPath,
        LibrarySource::SystemSearch,
    ];
    let loaded_copy = copy_faults().into_iter().flat_map(|fault| {
        sources.map(|source| {
            let report = audited_with("cuTensorNet", |cutensornet| {
                cutensornet.faults = vec![fault.clone()];
                cutensornet.source = Some(source);
            });
            let of_the_override = source == LibrarySource::Override;
            (format!("{fault:?} of {source:?}"), report, of_the_override)
        })
    });
    let AvailabilityError::Unusable(not_loaded) =
        unusable("cuTensorNet", vec![override_not_loaded()])
    else {
        unreachable!("the scenario is a fault of a library")
    };
    let rows = loaded_copy.chain([("an override not loaded".to_string(), not_loaded, true)]);
    for (scenario, report, of_the_override) in rows {
        let advice = advice(&failed(AvailabilityError::Unusable(report)));
        let advised = advice.contains("QDK_CUTENSORNET_LIBRARY")
            && if of_the_override {
                advice.contains("unset") && !advises_an_install(&advice)
            } else {
                advises_install_of(&advice, "cuTensorNet")
            };
        assert!(advised, "{scenario}: {advice}");
    }
}

/// The advice of a library's fault names no cause discovery did not
/// observe: the report already shows what discovery recorded, so the
/// advice gives the remedy alone.
/// The rows partition the library faults by kind: an invalid override, no
/// candidate loaded, the override's copy not loaded, a missing function, a
/// version other than the audited one, and a failed version call.
#[test]
fn the_advice_of_a_library_fault_guesses_no_cause() {
    let not_loaded = LibraryFault::NoCandidateLoaded {
        attempts: vec![failed_attempt(
            "libcutensornet.so.2",
            LibrarySource::SystemSearch,
            None,
            NO_SUCH_FILE,
        )],
    };
    let rows = [
        relative_override("QDK_CUTENSORNET_LIBRARY", "libcutensornet.so.2"),
        not_loaded,
        override_not_loaded(),
    ]
    .into_iter()
    .chain(copy_faults())
    .map(|fault| (format!("{fault:?}"), unusable("cuTensorNet", vec![fault])))
    .chain([(
        "a failed version call".to_string(),
        unusable("CUDA Runtime", vec![driver_probe_failed(35)]),
    )]);
    for (scenario, error) in rows {
        let advice = advice(&failed(error));
        let guesses = ["usually", "often", "likely", "probably", "dependenc"];
        assert!(
            !guesses.iter().any(|guess| advice.contains(guess)),
            "{scenario}: {advice}"
        );
    }
}

/// A version other than the audited one is advised the install of its
/// library's exact audited build, which holds the version the fault
/// requires, as the fault shows it. A missing function found first does
/// not change that install. Each row is the library, the component at
/// fault, the version found, and the audited one, as reported and as
/// shown.
#[test]
fn a_version_at_fault_is_advised_the_exact_audited_build() {
    for (library, component, found, (supported, required)) in [
        (
            "cuTensorNet",
            AuditedComponent::CuTensorNetCudaRuntime,
            11_080,
            (12_090, "12.9 (12090)"),
        ),
        (
            "cuTensorNet",
            AuditedComponent::CuTensorNet,
            21_400,
            (21_300, "2.13.0 (21300)"),
        ),
        (
            "CUDA Runtime",
            AuditedComponent::CudaRuntime,
            12_080,
            (12_090, "12.9 (12090)"),
        ),
    ] {
        let version_fault = LibraryFault::UnsupportedVersion {
            component,
            found,
            supported,
        };
        assert!(
            version_fault.to_string().contains(required),
            "the fault shows {required}"
        );
        let faults = vec![
            LibraryFault::MissingRequiredSymbol { symbol: "a_symbol" },
            version_fault,
        ];
        let advice = advice(&failed(unusable(library, faults)));
        assert!(
            advice.contains(required) && advises_install_of(&advice, library),
            "{component:?}: {advice}"
        );
    }
}

/// An override that is not an absolute path to a file is advised to be
/// set right, or unset, naming the variable.
#[test]
fn an_invalid_override_is_advised_by_its_variable() {
    let advice = advice(&failed(unusable(
        "CUDA Runtime",
        vec![relative_override("QDK_CUDART_LIBRARY", "libcudart.so.12")],
    )));
    assert!(advice.contains("QDK_CUDART_LIBRARY"), "{advice}");
}

/// The advice is about the first problem met, in the order of the steps.
/// Within the libraries step, an invalid override comes first, then the
/// first fault of the first library at fault. A later problem can be the
/// earlier one's consequence (CUDA cannot count the devices with a
/// driver too old for the runtime; no device fails the trial run),
/// and the user fixes one thing at a time.
///
/// Each row is a scenario, a word of the advice about the problem met first,
/// and one of the advice about the problem after it.
#[test]
fn the_first_problem_in_step_order_is_advised() {
    let mistyped_override = both_unusable(
        not_found("libcudart.so.12"),
        relative_override("QDK_CUTENSORNET_LIBRARY", "libcutensornet.so.2"),
    );
    let cuda_runtime_did_not_load = LibraryFault::NoCandidateLoaded {
        attempts: vec![failed_attempt(
            "/usr/lib/libcudart.so.12",
            LibrarySource::DefaultPath,
            Some(FoundAtPath::Something),
            WRONG_ELF_CLASS,
        )],
    };
    let both_at_fault = both_unusable(cuda_runtime_did_not_load, not_found("libcutensornet.so.2"));
    let other_release = unusable(
        "CUDA Runtime",
        vec![
            LibraryFault::MissingRequiredSymbol {
                symbol: "cudaMemGetInfo",
            },
            driver_probe_failed(35),
        ],
    );
    let rows = [
        (
            "a mistyped cuTensorNet override, then no CUDA Runtime",
            failed(mistyped_override),
            "QDK_CUTENSORNET_LIBRARY",
            "QDK_CUDART_LIBRARY",
        ),
        (
            "a CUDA Runtime that did not load, then no cuTensorNet",
            failed(both_at_fault),
            "QDK_CUDART_LIBRARY",
            "QDK_CUTENSORNET_LIBRARY",
        ),
        (
            "a missing function, then a failed version probe",
            failed(other_release),
            "CUDA Runtime 12.9",
            "nvidia-smi",
        ),
        (
            "a driver for CUDA 11.8, then no device",
            found(with_driver(11_080), None),
            "11.8",
            "nvidia-smi",
        ),
        (
            "no device, then a failed trial run",
            setup(with_trial_run(
                loaded(audited_report(), None),
                failed_trial_run(),
            )),
            "nvidia-smi",
            "out of memory",
        ),
        (
            "a device of compute capability 7.0, then a failed trial run",
            setup(with_trial_run(
                loaded(audited_report(), Some(device_of(capability(7, 0)))),
                failed_trial_run(),
            )),
            "7.0",
            "out of memory",
        ),
    ];
    for (scenario, setup, first, later) in rows {
        let advice = advice(&setup);
        assert!(
            advice.contains(first) && !advice.contains(later),
            "{scenario}: {advice}"
        );
    }
}

/// A failed call that reads a version is advised with its fault, which
/// quotes CUDA's status and message. When the call reads the driver's
/// version, the advice is about the driver, wherever the copy came from:
/// not the install, nor the override that named it, nor a floor the
/// driver was not seen below. A driver version is named only when CUDA
/// reports the driver insufficient (status 35): a driver for the CUDA
/// Runtime's CUDA, 12.9. Any other status (3, CUDA could not initialize;
/// 34, a stub driver; 1, a failure that says nothing of the version) gets
/// a check of the driver's installation, with no version. When the call
/// reads the CUDA Runtime's own version, nothing points at the driver, so
/// the advice is the copy's remedy, as for any fault of the copy: the
/// install, or the override set or unset when it named the copy. Each
/// row is the fault, the copy's source, and the words the advice must and
/// must not have.
#[test]
fn a_failed_version_call_is_advised_with_its_fault() {
    let driver_floor = "525.60.13";
    let audited_cuda = "CUDA 12.9 (12090)";
    let driver_named: &[&str] = &[audited_cuda, "nvidia-smi"];
    let not_the_copy: &[&str] = &[driver_floor, "QDK_CUDART_LIBRARY", "the CUDA Runtime 12.9"];
    let installation: &[&str] = &["installation", "nvidia-smi"];
    let no_version: &[&str] = &[
        driver_floor,
        audited_cuda,
        "install a driver",
        "QDK_CUDART_LIBRARY",
        "the CUDA Runtime 12.9",
    ];
    let rows: [(LibraryFault, LibrarySource, &[&str], &[&str]); 7] = [
        (
            driver_probe_failed(35),
            LibrarySource::Override,
            driver_named,
            not_the_copy,
        ),
        (
            driver_probe_failed(35),
            LibrarySource::Packaged,
            driver_named,
            not_the_copy,
        ),
        (
            driver_probe_failed(3),
            LibrarySource::Packaged,
            installation,
            no_version,
        ),
        (
            driver_probe_failed(34),
            LibrarySource::Override,
            installation,
            no_version,
        ),
        (
            driver_probe_failed(1),
            LibrarySource::Packaged,
            installation,
            no_version,
        ),
        (
            runtime_probe_failed(),
            LibrarySource::Override,
            &["QDK_CUDART_LIBRARY", "or unset it"],
            &[driver_floor, "nvidia-smi", "restart"],
        ),
        (
            runtime_probe_failed(),
            LibrarySource::Packaged,
            &["the CUDA Runtime 12.9 (12090)", "restart"],
            &[driver_floor, "nvidia-smi"],
        ),
    ];
    for (fault, source, says, never) in rows {
        let LibraryFault::VersionProbeFailed {
            component, status, ..
        } = &fault
        else {
            unreachable!("each row is a failed version call")
        };
        let report = audited_with("CUDA Runtime", |cuda_runtime| {
            cuda_runtime.faults = vec![fault.clone()];
            cuda_runtime
                .versions
                .retain(|version| version.component != *component);
            cuda_runtime.source = Some(source);
        });
        let advice = advice(&failed(AvailabilityError::Unusable(report)));
        assert!(
            quotes_cuda(&advice, *status)
                && says.iter().all(|word| advice.contains(word))
                && !never.iter().any(|word| advice.contains(word)),
            "{fault:?} from {source:?}: {advice}"
        );
    }
}

/// Whether `advice` quotes a failed CUDA call's `status` and CUDA's
/// message for it, as the scenarios give it.
fn quotes_cuda(advice: &str, status: u32) -> bool {
    advice.contains(&format!("status {status}")) && advice.contains(cuda_message(status))
}

/// A user who installs or upgrades a library is told to restart the
/// process (in a notebook, the kernel), so that it does not reuse a copy
/// it may still hold: the system loader returns a library already loaded
/// in it. Advice that
/// installs nothing (an override) gives no restart. A library with no
/// advice for a failed version probe, such as cuTensorNet, whose version
/// calls cannot fail, is advised the install should one fail anyway
/// (`probe_failed`). The faults are cuTensorNet's, first those whose
/// advice installs, then those whose advice does not.
#[test]
fn the_advice_to_install_says_to_restart_the_process() {
    let probe_failed = LibraryFault::VersionProbeFailed {
        component: "cuTensorNet",
        status: 1,
        message: "not initialized".to_string(),
    };
    let installs = [not_found("libcutensornet.so.2"), found_but_not_loaded()]
        .into_iter()
        .chain(copy_faults())
        .chain([probe_failed]);
    let installs_nothing = [
        relative_override("QDK_CUTENSORNET_LIBRARY", "libcutensornet.so.2"),
        override_not_loaded(),
    ];
    let rows = installs
        .map(|fault| (fault, true))
        .chain(installs_nothing.map(|fault| (fault, false)));
    for (fault, installs) in rows {
        let advice = advice(&failed(unusable("cuTensorNet", vec![fault.clone()])));
        assert_eq!(
            advises_install_of(&advice, "cuTensorNet"),
            installs,
            "{fault:?}: {advice}"
        );
        assert_eq!(advises_restart(&advice), installs, "{fault:?}: {advice}");
    }
}

/// A trial run that fails after the libraries and the device passed their
/// checks is advised with its error and causes, which no earlier step
/// foresaw, never a driver check or an install. When the error holds a
/// shortage of device memory, even wrapped in failed cleanups, the advice
/// adds a retry on the engine's device. The rows partition the run's
/// errors: a shortage alone, a shortage wrapped in failed cleanups, and
/// errors with no shortage, alone or wrapped.
#[test]
fn a_failed_trial_run_is_advised_with_its_error() {
    type MakeError = fn() -> CudaAlgebraError;
    let rows: [(&str, MakeError, bool); 7] = [
        ("a device allocation refused", device_out_of_memory, true),
        (
            "a workspace beyond the free memory",
            workspace_beyond_free_memory,
            true,
        ),
        (
            "a workspace beyond the free memory, then a failed cleanup",
            || {
                with_failed_cleanup(
                    workspace_beyond_free_memory(),
                    failed_device_call("cudaFree"),
                )
            },
            true,
        ),
        (
            "a failed CUDA call, then a cleanup's allocation refused",
            || {
                with_failed_cleanup(
                    failed_device_call("cudaStreamSynchronize"),
                    device_out_of_memory(),
                )
            },
            true,
        ),
        (
            "a device allocation refused, then two failed cleanups",
            || {
                with_failed_cleanup(
                    with_failed_cleanup(
                        device_out_of_memory(),
                        failed_device_call("cudaStreamSynchronize"),
                    ),
                    failed_device_call("cudaFree"),
                )
            },
            true,
        ),
        (
            "a failed CUDA call",
            || failed_device_call("cudaStreamSynchronize"),
            false,
        ),
        (
            "a failed CUDA call, then a failed cleanup",
            || {
                with_failed_cleanup(
                    failed_device_call("cudaStreamSynchronize"),
                    failed_device_call("cudaFree"),
                )
            },
            false,
        ),
    ];
    for (scenario, error, retries) in rows {
        let advice = advice(&setup(with_trial_run(
            loaded(audited_report(), Some(a100())),
            Err(CanonicalMpsError::Algebra(error())),
        )));
        let action = after_its_causes(&advice, &CanonicalMpsError::Algebra(error()))
            .unwrap_or_else(|| panic!("{scenario}: the error with its causes: {advice}"));
        assert!(
            !advice.contains("nvidia-smi") && !advises_an_install(&advice),
            "{scenario}: {advice}"
        );
        assert_eq!(
            advises_a_retry_on_the_engines_device(action),
            retries,
            "{scenario}: {advice}"
        );
    }
}

/// Whether `action`, what an advice adds to an observed failure, says to
/// retry on CUDA device 0, where the GPU engine runs, once it has more
/// memory free.
fn advises_a_retry_on_the_engines_device(action: &str) -> bool {
    action.contains("retry") && action.contains("memory") && action.contains("CUDA device 0")
}

/// A trial run that finds no device, as the devices step would have, gets
/// that step's advice, the same as a host whose process sees no device.
#[test]
fn a_trial_run_that_finds_no_device_is_advised_as_no_device() {
    let trial_run_advice = advice(&setup(with_trial_run(
        loaded(audited_report(), Some(a100())),
        Err(CanonicalMpsError::Algebra(CudaAlgebraError::NoDevice)),
    )));
    assert_eq!(
        trial_run_advice,
        advice(&found(audited_report(), None)),
        "the advice of a host with no device"
    );
}

/// A trial run that reads a probability of One other than 1/2, beyond the
/// check's margin, leaves the setup unready, though every other check
/// passed. Its advice states the value read and the exact one, then a
/// reinstall of the libraries to try again on fresh copies, and names no
/// cause the check did not observe. Each row is the value read, and
/// whether it is within that margin of 1/2.
#[test]
fn a_trial_run_that_reads_a_wrong_probability_is_advised_a_reinstall() {
    for (probability, right) in [
        (0.5 + 1e-9, true),
        (0.5 - 1e-9, true),
        (0.5 + 1e-3, false),
        (0.73, false),
        (0.0, false),
        (f64::NAN, false),
    ] {
        let setup = setup(with_trial_run(
            loaded(audited_report(), Some(a100())),
            Ok(probability),
        ));
        if right {
            assert!(setup.is_ready(), "{probability}: {setup}");
            continue;
        }
        let advice = advice(&setup);
        assert!(
            advice.contains(&probability.to_string())
                && advice.contains("0.5 is exact")
                && advises_every_install(&advice)
                && advises_restart(&advice)
                && !advice.contains("wrong results"),
            "{advice}"
        );
    }
}

/// A wrong probability read with copies that overrides named is advised
/// to point each such override at the new copy, or to unset it: an
/// install does not displace the copy an override names, and unsetting it
/// lets the search run, which may find the old copy again. With no copy
/// named by an override, no variable is named, and no unset is advised.
/// The rows partition the sources of the two copies: neither from an
/// override, one library's alone (each), and both. Each row is the scenario,
/// each library's source, and the variables the advice names.
#[test]
fn a_wrong_probability_read_names_the_overrides_that_chose_the_copies() {
    let rows: [(&str, [LibrarySource; 2], &[&str]); 4] = [
        (
            "packaged copies",
            [LibrarySource::Packaged, LibrarySource::Packaged],
            &[],
        ),
        (
            "the CUDA Runtime's override",
            [LibrarySource::Override, LibrarySource::Packaged],
            &["QDK_CUDART_LIBRARY"],
        ),
        (
            "cuTensorNet's override",
            [LibrarySource::Packaged, LibrarySource::Override],
            &["QDK_CUTENSORNET_LIBRARY"],
        ),
        (
            "both overrides",
            [LibrarySource::Override, LibrarySource::Override],
            &["QDK_CUDART_LIBRARY", "QDK_CUTENSORNET_LIBRARY"],
        ),
    ];
    for (scenario, sources, variables) in rows {
        let mut report = audited_report();
        for (library, source) in report.libraries.iter_mut().zip(sources) {
            library.source = Some(source);
        }
        let advice = advice(&setup(with_trial_run(
            loaded(report, Some(a100())),
            Ok(0.73),
        )));
        let named: Vec<&str> = ["QDK_CUDART_LIBRARY", "QDK_CUTENSORNET_LIBRARY"]
            .into_iter()
            .filter(|variable| advice.contains(variable))
            .collect();
        let repointing: &[&str] = match variables.len() {
            0 => &[],
            1 => &["point it at the new copy", "or unset it"],
            _ => &["point them at the new copies", "or unset them"],
        };
        assert!(
            named == variables
                && advises_every_install(&advice)
                && repointing.iter().all(|words| advice.contains(words))
                && (!variables.is_empty() || !advice.contains("unset")),
            "{scenario}: {advice}"
        );
    }
}

/// NVIDIA supports cuTensorNet on compute capability 7.5 and later. A
/// GPU engine's device of 6.1, 7.0 or 7.4 is a problem naming its
/// capability and the minimum. One of 7.5, 8.0 or 9.0 is ready.
#[test]
fn cutensornet_runs_from_compute_capability_7_5_on() {
    for (compute_capability, supported) in [
        (capability(6, 1), false),
        (capability(7, 0), false),
        (capability(7, 4), false),
        (capability(7, 5), true),
        (capability(8, 0), true),
        (capability(9, 0), true),
    ] {
        let setup = found(audited_report(), Some(device_of(compute_capability)));
        assert_eq!(setup.is_ready(), supported, "{compute_capability:?}");
        if !supported {
            let advice = advice(&setup);
            assert!(
                advice.contains(&compute_capability.to_string())
                    && advice.contains("cuTensorNet")
                    && advice.contains("7.5"),
                "{advice}"
            );
        }
    }
}

/// Each library declares, in its setup guide, the oldest compute
/// capability it runs on. The GPU engine's device must meet the most
/// demanding, which the advice names with its library. So a library
/// bound later adds its floor without changing the check. Each row gives
/// the floors of the CUDA Runtime and cuTensorNet, the device's compute
/// capability, and the library and floor advised, if any.
#[test]
fn the_device_must_meet_the_most_demanding_compute_capability_floor() {
    let rows = [
        (
            [Some(capability(8, 0)), Some(capability(7, 5))],
            capability(7, 5),
            Some(("CUDA Runtime", "8.0")),
        ),
        (
            [Some(capability(8, 0)), Some(capability(7, 5))],
            capability(8, 0),
            None,
        ),
        (
            [None, Some(capability(7, 5))],
            capability(7, 4),
            Some(("cuTensorNet", "7.5")),
        ),
        ([None, None], capability(6, 1), None),
    ];
    for (floors, compute_capability, advised) in rows {
        let setup = with_compute_capability_floors(
            found(audited_report(), Some(device_of(compute_capability))),
            floors,
        );
        let Some((library, floor)) = advised else {
            assert!(
                setup.is_ready(),
                "{floors:?}, {compute_capability:?}: {setup}"
            );
            continue;
        };
        let advice = advice(&setup);
        assert!(
            advice.contains(library) && advice.contains(floor),
            "{floors:?}: {advice}"
        );
    }
}

/// The driver's floor is advised only for a driver observed below it,
/// whatever CUDA's status. When CUDA could not count the devices, the
/// advice quotes that error, its status and CUDA's message, then follows
/// the status: for an insufficient driver (35), a driver for the CUDA
/// Runtime's own CUDA, 12.9, saying the driver meets the floor when the
/// driver read does, or a check of the driver's installation when the
/// read already supports 12.9; for any other status (3, CUDA could not
/// initialize; 34, a stub driver), a check of the installation, with no
/// version. The rows partition CUDA's failures to count the devices by
/// status and by the driver read: at or above the floor, below it, at or
/// above 12.9, unread, or no CUDA version. A driver below the floor is
/// advised at the host step first, so its rows read the devices step's
/// advice alone.
#[test]
fn only_a_driver_observed_below_the_floor_is_advised_the_floor() {
    const FLOOR: &str = "525.60.13";
    const AUDITED_CUDA: &str = "CUDA 12.9 (12090)";
    const NO_VERSION: &[&str] = &[FLOOR, AUDITED_CUDA, "install a driver"];
    let refused = |report, status| {
        advice(&setup(with_devices(
            loaded(report, Some(a100())),
            Err(unusable_driver(status)),
        )))
    };
    let devices_step_alone = |report, status| {
        crate::gpu_setup::advice::device_advice(&Err(unusable_driver(status)), &report, &guides())
            .expect("a refused driver is a problem")
    };
    let driver_unread = audited_with("CUDA Runtime", |cuda_runtime| {
        cuda_runtime.versions.truncate(1);
    });
    let rows: [AdvisedScenario; 10] = [
        (
            "35, the driver at or above the floor",
            refused(with_driver(12_080), 35),
            Some(35),
            &["12.8 (12080), which meets", AUDITED_CUDA],
            &[FLOOR],
        ),
        (
            "35, the driver below the floor",
            devices_step_alone(with_driver(11_080), 35),
            Some(35),
            &["11.8 (11080) only", FLOOR],
            &["meets"],
        ),
        (
            "3, the driver below the floor",
            devices_step_alone(with_driver(11_080), 3),
            Some(3),
            &["11.8 (11080) only", FLOOR],
            &["meets"],
        ),
        (
            "35, the driver at or above 12.9",
            refused(with_driver(12_090), 35),
            Some(35),
            &["12.9 (12090), at or above", "installation", "nvidia-smi"],
            &[FLOOR, "install a driver"],
        ),
        (
            "35, the driver above 12.9",
            refused(with_driver(13_000), 35),
            Some(35),
            &["13.0 (13000), at or above", "installation", "nvidia-smi"],
            &[FLOOR, "install a driver"],
        ),
        (
            "35, the driver unread",
            refused(driver_unread.clone(), 35),
            Some(35),
            &[AUDITED_CUDA],
            &[FLOOR, "meets"],
        ),
        (
            "35, the driver no CUDA version",
            refused(with_driver(12_095), 35),
            Some(35),
            &[AUDITED_CUDA],
            &[FLOOR, "meets"],
        ),
        (
            "3, the driver at or above the floor",
            refused(with_driver(12_080), 3),
            Some(3),
            &["installation", "nvidia-smi"],
            NO_VERSION,
        ),
        (
            "34, the driver at or above the floor",
            refused(with_driver(12_080), 34),
            Some(34),
            &["installation", "nvidia-smi"],
            NO_VERSION,
        ),
        (
            "34, the driver unread",
            refused(driver_unread, 34),
            Some(34),
            &["installation", "nvidia-smi"],
            NO_VERSION,
        ),
    ];
    assert_advised(rows);
}

/// Every failure of the devices step other than CUDA's failure to count
/// them is advised with what was observed and a check of the GPUs with
/// `nvidia-smi`, naming neither a driver version, which no read shows
/// wrong, nor a device, which CUDA may not have counted. The rows
/// partition those failures: `cudaGetDeviceCount` failed otherwise, a call
/// on the engine's device failed (`cudaSetDevice`,
/// `cudaDeviceGetAttribute`, `cudaMemGetInfo`), or there is no device.
#[test]
fn other_device_failures_are_advised_to_check_the_gpus() {
    let call_failed = |operation| {
        advice(&setup(with_devices(
            loaded(audited_report(), Some(a100())),
            Err(failed_device_call(operation)),
        )))
    };
    let other_call: &[&str] = &["525.60.13", "CUDA 12.9 (12090)", "CUDA device 0"];
    let rows: [AdvisedScenario; 5] = [
        (
            "cudaGetDeviceCount failed",
            call_failed("cudaGetDeviceCount"),
            Some(999),
            &["cudaGetDeviceCount failed", "nvidia-smi"],
            other_call,
        ),
        (
            "cudaSetDevice failed",
            call_failed("cudaSetDevice"),
            Some(999),
            &["cudaSetDevice failed", "nvidia-smi"],
            other_call,
        ),
        (
            "cudaDeviceGetAttribute failed",
            call_failed("cudaDeviceGetAttribute"),
            Some(999),
            &["cudaDeviceGetAttribute failed", "nvidia-smi"],
            other_call,
        ),
        (
            "cudaMemGetInfo failed",
            call_failed("cudaMemGetInfo"),
            Some(999),
            &["cudaMemGetInfo failed", "nvidia-smi"],
            other_call,
        ),
        (
            "no device",
            advice(&found(audited_report(), None)),
            None,
            &["no CUDA device", "nvidia-smi"],
            &["525.60.13", "CUDA 12.9 (12090)"],
        ),
    ];
    assert_advised(rows);
}

/// A scenario, its advice, the CUDA status the advice quotes with CUDA's
/// message (`None` when no CUDA call failed), and the words the advice
/// must and must not have.
type AdvisedScenario = (
    &'static str,
    String,
    Option<u32>,
    &'static [&'static str],
    &'static [&'static str],
);

/// Asserts each row of `rows` (see [`AdvisedScenario`]).
fn assert_advised<const N: usize>(rows: [AdvisedScenario; N]) {
    for (scenario, advice, status, says, never) in rows {
        assert!(
            status.is_none_or(|status| quotes_cuda(&advice, status))
                && says.iter().all(|word| advice.contains(word))
                && !never.iter().any(|word| advice.contains(word)),
            "{scenario}: {advice}"
        );
    }
}

/// A driver below the CUDA Runtime's floor, CUDA 12.0, is a problem. It
/// names the floor's driver release, and the CUDA the driver supports or
/// that there is no driver (CUDA reports version 0), never CUDA 0.0. A
/// driver at the floor is not a problem, nor is a value that is no CUDA
/// version: it shows nothing of the driver, so the report shows it as
/// reported, and the later steps observe whether CUDA accepts the driver.
/// The rows partition the values: no driver, below the floor, at it, and
/// no CUDA version, below the floor's value or above it. Each row is the
/// value, its report line, and what the advice shows of it when it is a
/// problem.
#[test]
fn a_driver_below_the_cuda_runtimes_floor_is_a_problem_naming_the_floor() {
    for (driver, line, shown) in [
        (11_080, "supports CUDA 11.8 (11080)", Some("11.8")),
        (0, "none", Some("no NVIDIA driver")),
        (12_000, "supports CUDA 12.0 (12000)", None),
        (11_085, "reports 11085 (invalid)", None),
        (12_095, "reports 12095 (invalid)", None),
    ] {
        let setup = found(with_driver(driver), Some(a100()));
        assert!(
            setup
                .to_string()
                .contains(&format!("CUDA driver: {line}\n")),
            "{setup}"
        );
        let Some(shown) = shown else {
            assert!(setup.is_ready(), "{setup}");
            continue;
        };
        let advice = advice(&setup);
        assert!(
            advice.contains("525.60.13") && advice.contains(shown) && !advice.contains("0.0"),
            "{advice}"
        );
    }
}

/// The install advised gives the caller's command, and only it. A user
/// who installed through a packager, here Python's, is advised the
/// packager's own command, so they can run it as is. A Rust caller that
/// gives none is advised what to install, the libraries and their
/// versions, with no command it did not give. Each fault is one whose
/// advice installs: a library not found, and one found but not loaded.
#[test]
fn the_install_advice_gives_the_callers_command_only() {
    for fault in [not_found("libcutensornet.so.2"), found_but_not_loaded()] {
        for install_command in [Some(PIP_INSTALL), None] {
            let advice = advice(&with_install_command(
                failed(unusable("cuTensorNet", vec![fault.clone()])),
                install_command,
            ));
            let command_shown = install_command.map_or(!advice.contains("with `"), |command| {
                advice.contains(&format!("`{command}`"))
            });
            assert!(
                advises_install_of(&advice, "cuTensorNet") && command_shown,
                "{fault:?}: {advice}"
            );
        }
    }
}
