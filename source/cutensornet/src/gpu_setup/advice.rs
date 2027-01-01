// Copyright (c) Microsoft Corporation.
// Licensed under the MIT License.

//! The setup check's advice: for each step that failed, what to do, in
//! words for the user.
//!
//! It exists so that a user reads one remedy per problem, the same for
//! every library: install the exact build discovery accepts, which the
//! library's `SetupGuide` names, or set the library's override variable.
//! The advice states what was observed and names a cause only when a check
//! observed it: the report already shows each attempt and fault as
//! discovery recorded it, and the advice quotes the error of a failed CUDA
//! call it acts on. An install is advised with a restart
//! (`then_restart` says why). The file also holds the advice of the steps
//! after discovery, which apply the floors the guides declare.

use super::device_report::{DeviceReport, EngineDevice};
use super::{is_right_trial_run, with_sources, wrong_probability};
use crate::engine::cuda_algebra::settings::DEVICE_ORDINAL;
use crate::setup_guide::{ComputeCapability, SetupGuide};
use crate::{
    AvailabilityError, AvailabilityReport, CudaAlgebraError, LibraryFault, LibraryReport,
    LibrarySource,
};
use canonical_mps::CanonicalMpsError;

/// What to do about the first fault of `error`, in the order of the
/// libraries step ([`GpuSetup`](super::GpuSetup)'s steps). `guides` holds
/// the guide of each library of its report. `install_command` is the
/// packager's, given as an example of the install.
pub(super) fn availability_advice(
    error: &AvailabilityError,
    guides: &[SetupGuide],
    install_command: Option<&str>,
) -> String {
    match error {
        AvailabilityError::UnsupportedPlatform { .. } => {
            "the MPS method's GPU engine runs on Linux x86-64 only".to_string()
        }
        AvailabilityError::Unusable(report) => first_fault_to_advise(report).map_or_else(
            || install_advice(guides, install_command),
            |(library, fault)| fault_advice(library, fault, guides, install_command),
        ),
    }
}

/// The fault of `report` advised first: an invalid override, since an
/// override decides what is loaded; otherwise the first fault, in the order
/// the libraries were opened.
fn first_fault_to_advise(report: &AvailabilityReport) -> Option<(&LibraryReport, &LibraryFault)> {
    report
        .faults()
        .find(|(_, fault)| matches!(fault, LibraryFault::InvalidOverride { .. }))
        .or_else(|| report.faults().next())
}

/// What to do about `fault` of `library`, whose guide is in `guides`, by
/// the fault's kind:
///
/// - an invalid override: set it to an absolute path, or unset it;
/// - a failed call that reads the driver's version: the fault, then the
///   guide's advice for a failed call about the driver, by its status;
/// - a failed call that reads another version: the fault, then the
///   remedy of the copy, as for any other fault;
/// - another fault of the copy the override names: set the override to the
///   audited build, or unset it, since an install does not displace it;
/// - any other fault: install the audited build, or set the override to it.
fn fault_advice(
    library: &LibraryReport,
    fault: &LibraryFault,
    guides: &[SetupGuide],
    install_command: Option<&str>,
) -> String {
    let guide = SetupGuide::for_library(guides, library);
    match fault {
        LibraryFault::InvalidOverride { variable, .. } => format!(
            "set {variable} to the absolute path of the library file, \
             or unset it"
        ),
        LibraryFault::VersionProbeFailed {
            component, status, ..
        } if guide.driver_version == Some(*component) => {
            format!(
                "{fault}; {}",
                (guide.failed_driver_call_advice)(library, *status)
                    .unwrap_or_else(|| LISTS_A_GPU.to_string())
            )
        }
        LibraryFault::VersionProbeFailed { .. } => format!(
            "{fault}; {}",
            copy_remedy(library, fault, guide, install_command)
        ),
        _ => copy_remedy(library, fault, guide, install_command),
    }
}

/// The remedy of `fault` of `library`'s copy, whose guide is `guide`: set
/// or unset the override when the copy is the one it names, since an
/// install does not displace it; otherwise install the audited build, or
/// set the override to it.
fn copy_remedy(
    library: &LibraryReport,
    fault: &LibraryFault,
    guide: &SetupGuide,
    install_command: Option<&str>,
) -> String {
    let build = (guide.install)();
    if is_of_the_override(library, fault) {
        format!(
            "set {} to the absolute path of the library file of {build}, \
             or unset it",
            guide.variable
        )
    } else {
        install_or_override(&build, guide.variable, install_command)
    }
}

/// The remedy of a library's fault when no override decides its copy:
/// install `build`, or set the override `variable` to a copy of it.
fn install_or_override(build: &str, variable: &str, install_command: Option<&str>) -> String {
    format!(
        "{}; or set {variable} to the absolute path of its library file",
        then_restart(&install_libraries(build, install_command))
    )
}

/// Whether `fault` of `library` is of the copy its override names. A copy
/// that did not load carries its source in its attempt, as none was
/// loaded.
fn is_of_the_override(library: &LibraryReport, fault: &LibraryFault) -> bool {
    match fault {
        LibraryFault::LoadFailed { attempt } => attempt.source == LibrarySource::Override,
        _ => library.source == Some(LibrarySource::Override),
    }
}

/// What to install, then the restart that loads it: every library of
/// `guides`, for when no one library is at fault.
fn install_advice(guides: &[SetupGuide], install_command: Option<&str>) -> String {
    let libraries: Vec<String> = guides.iter().map(|guide| (guide.install)()).collect();
    then_restart(&install_libraries(
        &libraries.join(" and "),
        install_command,
    ))
}

/// `install`, then a restart of the process. The system loader returns a
/// library already loaded in the process, so a restart avoids reusing a
/// copy the process may still hold.
fn then_restart(install: &str) -> String {
    format!(
        "{install}, then restart the process (in a notebook, the kernel), \
         so that it does not reuse a copy the process may still hold"
    )
}

/// What to install: `libraries`, each at its audited version. Then
/// `install_command` as an example, when the packager gave one.
fn install_libraries(libraries: &str, install_command: Option<&str>) -> String {
    match install_command {
        Some(command) => format!("install {libraries}, for instance with `{command}`"),
        None => format!("install {libraries}"),
    }
}

/// What to do about the devices step's outcome. `None` when the GPU
/// engine's device was read and has the compute capability each library
/// of `guides` needs. `libraries` holds the report of each library, from
/// which a guide reads the driver's version.
///
/// - CUDA could not count the devices (`UnusableDriver`): the error, then
///   the advice of the first guide that says what to do when a call about
///   the driver fails, by its status;
/// - another failed call: the error, then a check of the GPUs. It names no
///   device: the count may not be known, and CUDA's ordinal need not be
///   `nvidia-smi`'s;
/// - no device: a check that the driver lists a GPU;
/// - a device below a library's compute capability floor: that floor.
pub(super) fn device_advice(
    devices: &Result<DeviceReport, CudaAlgebraError>,
    libraries: &AvailabilityReport,
    guides: &[SetupGuide],
) -> Option<String> {
    match devices {
        Err(error @ CudaAlgebraError::UnusableDriver { status, .. }) => Some(format!(
            "{}; {}",
            with_sources(error),
            failed_driver_call_advice(libraries, guides, *status)
        )),
        Err(error) => Some(format!(
            "the CUDA devices could not be read: {}; check the GPUs with \
             `nvidia-smi`",
            with_sources(error)
        )),
        Ok(DeviceReport {
            engine_device: None,
            ..
        }) => Some(no_device_advice()),
        Ok(DeviceReport {
            engine_device: Some(device),
            ..
        }) => compute_capability_advice(device, guides),
    }
}

/// What to do when a CUDA call about the driver failed with `status`: the
/// advice of the first guide of `libraries` that gives one, from its
/// library's report, or else a check that the driver lists a GPU.
fn failed_driver_call_advice(
    libraries: &AvailabilityReport,
    guides: &[SetupGuide],
    status: u32,
) -> String {
    libraries
        .libraries
        .iter()
        .find_map(|library| {
            (SetupGuide::for_library(guides, library).failed_driver_call_advice)(library, status)
        })
        .unwrap_or_else(|| LISTS_A_GPU.to_string())
}

/// What to do when `device`, the GPU engine's, is older than the most
/// demanding compute capability floor of `guides`. `None` when it meets
/// every floor.
fn compute_capability_advice(device: &EngineDevice, guides: &[SetupGuide]) -> Option<String> {
    let (floor, library) = most_demanding_compute_capability(guides)?;
    (device.compute_capability < floor).then(|| {
        format!(
            "CUDA device {DEVICE_ORDINAL}, where the GPU engine runs, has \
             compute capability {}; {library} needs {floor} or later",
            device.compute_capability
        )
    })
}

/// The highest compute capability floor of `guides`, with the library that
/// sets it, which the advice names. `None` when no library sets one.
fn most_demanding_compute_capability(
    guides: &[SetupGuide],
) -> Option<(ComputeCapability, &'static str)> {
    guides
        .iter()
        .filter_map(|guide| Some((guide.minimum_compute_capability?, guide.library)))
        .max_by_key(|(floor, _)| *floor)
}

/// What to do about the trial run's outcome, reached once the libraries
/// and the device passed their checks. `None` when it read the right
/// probability. Otherwise:
///
/// - a run that found no device gets the devices step's advice;
/// - a run that failed gets its error with its causes, which those checks
///   did not foresee, and a retry when more device memory is free if the
///   device's memory could not hold what the run asked for;
/// - a wrong probability gets the probability read and the exact one, a
///   reinstall of the libraries of `guides` to try again on fresh copies,
///   with the overrides of `libraries` that named the copies loaded, then
///   a check of the device.
pub(super) fn trial_run_advice(
    outcome: &Result<f64, CanonicalMpsError<CudaAlgebraError>>,
    libraries: &AvailabilityReport,
    guides: &[SetupGuide],
    install_command: Option<&str>,
) -> Option<String> {
    match outcome {
        Ok(probability) if is_right_trial_run(*probability) => None,
        Ok(probability) => Some(wrong_result_advice(
            *probability,
            libraries,
            guides,
            install_command,
        )),
        Err(CanonicalMpsError::Algebra(CudaAlgebraError::NoDevice)) => Some(no_device_advice()),
        Err(error) => Some(failed_trial_run_advice(error)),
    }
}

/// What to do when the trial run read `probability`, a wrong one: the
/// probability read and the exact one, then a reinstall of the libraries
/// of `guides` to try again on fresh copies, then a check of the device if
/// the result stays the same. An override that named a copy loaded, in
/// `libraries`, still decides that copy after an install, so the advice
/// asks to point it at the new copy, or to unset it. It names no cause,
/// since the check observed none.
fn wrong_result_advice(
    probability: f64,
    libraries: &AvailabilityReport,
    guides: &[SetupGuide],
    install_command: Option<&str>,
) -> String {
    format!(
        "the trial run on CUDA device {DEVICE_ORDINAL} {}. To try again on \
         fresh copies, {}{}; if the result stays the same, check the device \
         with `nvidia-smi`",
        wrong_probability(probability),
        install_advice(guides, install_command),
        overrides_to_repoint(libraries, guides)
    )
}

/// The overrides of `libraries` that named the copies loaded, as a clause
/// asking to point them at the new copies or unset them, or nothing when
/// no override named one.
fn overrides_to_repoint(libraries: &AvailabilityReport, guides: &[SetupGuide]) -> String {
    let variables: Vec<&str> = libraries
        .libraries
        .iter()
        .filter(|library| library.source == Some(LibrarySource::Override))
        .map(|library| SetupGuide::for_library(guides, library).variable)
        .collect();
    match variables.as_slice() {
        [] => String::new(),
        [variable] => format!(
            "; {variable} named the copy loaded, so point it at the new \
             copy, or unset it"
        ),
        _ => format!(
            "; {} named the copies loaded, so point them at the new \
             copies, or unset them",
            variables.join(" and ")
        ),
    }
}

/// What to do when the trial run failed with `error`, which the checks of
/// the libraries and the device did not foresee: its error, with its
/// causes. When the device's memory could not hold what the run asked
/// for, it adds a retry when more of that memory is free, since other
/// processes share it; it names no process, and the retry may fail again.
fn failed_trial_run_advice(error: &CanonicalMpsError<CudaAlgebraError>) -> String {
    let failure = format!(
        "the trial run on CUDA device {DEVICE_ORDINAL} failed, though the \
         libraries and the device passed their checks: {}",
        with_sources(error)
    );
    if matches!(error, CanonicalMpsError::Algebra(algebra) if is_short_of_device_memory(algebra)) {
        format!(
            "{failure}; retry when more memory is free on CUDA device \
             {DEVICE_ORDINAL}"
        )
    } else {
        failure
    }
}

/// Whether `error` says the device's free memory could not hold what the
/// run asked for: `cudaMalloc` could not allocate a buffer, or cuTensorNet
/// asked for a workspace beyond the memory CUDA reported free. Either
/// counts on either side of an operation's error paired with its failed
/// cleanup's, at any depth, since the pairing keeps both errors.
fn is_short_of_device_memory(error: &CudaAlgebraError) -> bool {
    match error {
        CudaAlgebraError::DeviceAllocationFailed { .. }
        | CudaAlgebraError::WorkspaceLimitExceeded { .. } => true,
        CudaAlgebraError::ExecutionAndCleanupFailed { execution, cleanup } => {
            is_short_of_device_memory(execution) || is_short_of_device_memory(cleanup)
        }
        _ => false,
    }
}

/// What to do when the process sees no device for the GPU engine.
fn no_device_advice() -> String {
    format!("no CUDA device was found: {LISTS_A_GPU}")
}

/// The check of the host when no reading says more: that the driver sees
/// a GPU.
const LISTS_A_GPU: &str = "check that `nvidia-smi` lists a GPU";
