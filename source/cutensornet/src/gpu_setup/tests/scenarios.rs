// Copyright (c) Microsoft Corporation.
// Licensed under the MIT License.

//! The scenarios the GPU setup check's tests build: what discovery found or
//! the faults it met, the devices read, the trial run's result and the
//! libraries' setup guides; an algebra whose gate split ignores its gate;
//! and a check that a text shows an error with its causes.

use std::{borrow::Cow, ffi::OsString, path::PathBuf, sync::Arc};

use canonical_mps::{
    CanonicalMpsError,
    site_algebra::{GateSplitCall, GateSplitOutcome, QrMoveCall, QrMoveOutcome, SiteAlgebra},
};
use num_complex::Complex64;

use super::checked;
use crate::{
    AuditedComponent, AvailabilityError, AvailabilityReport, CudaAlgebra, CudaAlgebraError,
    DeviceTensor, FoundAtPath, GpuSetup, LibraryFault, LibraryReport, LibrarySource, LoadAttempt,
    PackagedLibraries, Version,
    engine::native_calls::fake_libraries::FakeLibraries,
    gpu_setup::{
        LoadedSetup,
        device_report::{DeviceReport, EngineDevice},
    },
    setup_guide::{ComputeCapability, SetupGuide},
};

/// The compute capability `major.minor`.
pub(super) const fn capability(major: i32, minor: i32) -> ComputeCapability {
    ComputeCapability { major, minor }
}

/// The command a Python packager gives for its install.
pub(super) const PIP_INSTALL: &str = "pip install \"qdk[tensornetwork]\"";

/// The report of the library `name`, usable, loaded from `path`, a
/// packaged file, with `versions`.
pub(super) fn usable(
    name: &'static str,
    path: &str,
    versions: [(&'static str, i128); 2],
) -> LibraryReport {
    LibraryReport {
        name,
        path: Some(PathBuf::from(path)),
        attempts_before_load: Vec::new(),
        versions: versions
            .map(|(component, value)| Version { component, value })
            .to_vec(),
        faults: Vec::new(),
        source: Some(LibrarySource::Packaged),
    }
}

/// The report of the audited libraries, found at `/env/…`, with a driver
/// that supports CUDA 12.8. The CUDA Runtime comes first, then
/// cuTensorNet, in the order discovery opens them.
pub(super) fn audited_report() -> AvailabilityReport {
    AvailabilityReport {
        libraries: vec![
            usable(
                "CUDA Runtime",
                "/env/nvidia/cuda_runtime/lib/libcudart.so.12",
                [("CUDA Runtime", 12_090), ("CUDA driver", 12_080)],
            ),
            usable(
                "cuTensorNet",
                "/env/cuquantum/lib/libcutensornet.so.2",
                [
                    ("cuTensorNet", 21_300),
                    ("cuTensorNet's CUDA Runtime", 12_090),
                ],
            ),
        ],
    }
}

/// The audited report with a driver that supports CUDA `driver`.
pub(super) fn with_driver(driver: i128) -> AvailabilityReport {
    audited_with("CUDA Runtime", |cuda_runtime| {
        cuda_runtime.versions[1].value = driver;
    })
}

/// The audited report, with the report of `library` changed by `edit`:
/// a scenario's one difference from the audited libraries.
pub(super) fn audited_with(
    library: &str,
    edit: impl FnOnce(&mut LibraryReport),
) -> AvailabilityReport {
    let mut report = audited_report();
    edit(
        report
            .libraries
            .iter_mut()
            .find(|report| report.name == library)
            .expect("discovery opens the library"),
    );
    report
}

/// The error of a discovery where `library` has `faults` and the other
/// library is usable. A library whose fault kept it from loading (an
/// invalid override, or no copy loaded) has no path, source or version.
pub(super) fn unusable(library: &str, faults: Vec<LibraryFault>) -> AvailabilityError {
    AvailabilityError::Unusable(audited_with(library, |at_fault| {
        if faults.iter().any(kept_it_from_loading) {
            at_fault.path = None;
            at_fault.source = None;
            at_fault.versions.clear();
        }
        at_fault.faults = faults;
    }))
}

/// Whether `fault` is one that keeps a library from loading.
fn kept_it_from_loading(fault: &LibraryFault) -> bool {
    matches!(
        fault,
        LibraryFault::InvalidOverride { .. }
            | LibraryFault::NoCandidateLoaded { .. }
            | LibraryFault::LoadFailed { .. }
    )
}

/// The error of a discovery where both libraries are at fault: the CUDA
/// Runtime, opened first, with `cuda_runtime`, then cuTensorNet with
/// `cutensornet`.
pub(super) fn both_unusable(
    cuda_runtime: LibraryFault,
    cutensornet: LibraryFault,
) -> AvailabilityError {
    let mut report = audited_report();
    report.libraries[0].faults = vec![cuda_runtime];
    report.libraries[1].faults = vec![cutensornet];
    AvailabilityError::Unusable(report)
}

/// A library found nowhere: the system loader's search for its file name
/// `file`, the one candidate tried, found nothing.
pub(super) fn not_found(file: &str) -> LibraryFault {
    LibraryFault::NoCandidateLoaded {
        attempts: vec![failed_attempt(
            file,
            LibrarySource::SystemSearch,
            None,
            NO_SUCH_FILE,
        )],
    }
}

/// An attempt to load `path`, from `source`, that the system loader
/// refused with `message`, with what was found at the path (`None` for a
/// file name). The scenarios give each attempt one of the messages below,
/// which do not hold its path, so a report that shows the path with a
/// made-up reason, rather than the recorded message, is told apart.
pub(super) fn failed_attempt(
    path: &str,
    source: LibrarySource,
    found: Option<FoundAtPath>,
    message: &str,
) -> LoadAttempt {
    LoadAttempt {
        path: PathBuf::from(path),
        source,
        message: message.to_string(),
        found,
    }
}

/// The system loader's message when it finds no file.
pub(super) const NO_SUCH_FILE: &str = "cannot open shared object file: No such file or directory";

/// The system loader's message for a file built for another architecture.
pub(super) const WRONG_ELF_CLASS: &str = "wrong ELF class: ELFCLASS32";

/// The system loader's message for a file it may not read.
pub(super) const PERMISSION_DENIED: &str = "cannot open shared object file: Permission denied";

/// The system loader's message for a file that is not a shared object.
pub(super) const INVALID_ELF_HEADER: &str = "invalid ELF header";

/// cuTensorNet found at a default path, `/usr/lib/libcutensornet.so.2`,
/// that the system loader refused. The system loader's search for its file
/// name, tried first, found nothing.
pub(super) fn found_but_not_loaded() -> LibraryFault {
    LibraryFault::NoCandidateLoaded {
        attempts: vec![
            failed_attempt(
                "libcutensornet.so.2",
                LibrarySource::SystemSearch,
                None,
                NO_SUCH_FILE,
            ),
            failed_attempt(
                "/usr/lib/libcutensornet.so.2",
                LibrarySource::DefaultPath,
                Some(FoundAtPath::Something),
                WRONG_ELF_CLASS,
            ),
        ],
    }
}

/// The copy cuTensorNet's override names, which the system loader
/// refused.
pub(super) fn override_not_loaded() -> LibraryFault {
    LibraryFault::LoadFailed {
        attempt: failed_attempt(
            "/opt/override/libcutensornet.so.2",
            LibrarySource::Override,
            Some(FoundAtPath::Something),
            PERMISSION_DENIED,
        ),
    }
}

/// The override `variable`, set to the file name `path` rather than an
/// absolute path.
pub(super) fn relative_override(variable: &'static str, path: &str) -> LibraryFault {
    LibraryFault::InvalidOverride {
        variable,
        path: PathBuf::from(path),
        reason: "path must be absolute",
        loader_message: None,
    }
}

/// A CUDA Runtime of release 12.8, where 12.9 is audited.
pub(super) fn cuda_runtime_12_8() -> LibraryFault {
    LibraryFault::UnsupportedVersion {
        component: AuditedComponent::CudaRuntime,
        found: 12_080,
        supported: 12_090,
    }
}

/// The driver's CUDA version not read: `cudaDriverGetVersion` failed with
/// `status`, and CUDA's message for it.
pub(super) fn driver_probe_failed(status: u32) -> LibraryFault {
    LibraryFault::VersionProbeFailed {
        component: "CUDA driver",
        status,
        message: cuda_message(status).to_string(),
    }
}

/// CUDA's message for `status`, among the statuses the scenarios use: 1, an
/// invalid value; 3, CUDA could not initialize; 34, the driver is a stub;
/// 35, the driver is older than the CUDA Runtime; any other, unknown.
pub(super) fn cuda_message(status: u32) -> &'static str {
    match status {
        1 => "invalid argument",
        3 => "initialization error",
        34 => "CUDA driver is a stub library",
        35 => "CUDA driver version is insufficient for CUDA runtime version",
        _ => "unknown error",
    }
}

/// Whether `text` shows `error`, then each error it was caused by, in
/// order: a wrapping error does not hide why it failed.
pub(super) fn shows_with_its_causes(text: &str, error: &dyn std::error::Error) -> bool {
    after_its_causes(text, error).is_some()
}

/// What `text` says after showing `error` and each of its causes, in
/// order, or `None` when it does not show them: the action an advice adds
/// to an observed failure.
pub(super) fn after_its_causes<'a>(
    text: &'a str,
    error: &dyn std::error::Error,
) -> Option<&'a str> {
    let mut rest = text;
    let mut cause = Some(error);
    while let Some(error) = cause {
        let message = error.to_string();
        let at = rest.find(&message)?;
        rest = &rest[at + message.len()..];
        cause = error.source();
    }
    Some(rest)
}

/// The faults of cuTensorNet's copy once loaded: it is of another version,
/// or it lacks a function.
pub(super) fn copy_faults() -> [LibraryFault; 2] {
    [
        LibraryFault::UnsupportedVersion {
            component: AuditedComponent::CuTensorNet,
            found: 21_400,
            supported: 21_300,
        },
        LibraryFault::MissingRequiredSymbol {
            symbol: "cutensornetCreate",
        },
    ]
}

/// An A100 with 80 GiB, 79 free: compute capability 8.0.
pub(super) fn a100() -> EngineDevice {
    EngineDevice {
        compute_capability: capability(8, 0),
        free_bytes: 79 << 30,
        total_bytes: 80 << 30,
    }
}

/// An A100's memory on a device of `compute_capability`.
pub(super) fn device_of(compute_capability: ComputeCapability) -> EngineDevice {
    EngineDevice {
        compute_capability,
        ..a100()
    }
}

/// What the steps find on a host where discovery found `report`. The
/// process sees `engine_device` alone, if any, and the trial run read
/// the exact probability.
pub(super) fn loaded(
    report: AvailabilityReport,
    engine_device: Option<EngineDevice>,
) -> LoadedSetup {
    LoadedSetup {
        libraries: report,
        devices: Ok(DeviceReport {
            count: i32::from(engine_device.is_some()),
            engine_device,
        }),
        trial_run: Ok(0.5),
    }
}

/// `loaded`, with the devices step's outcome `devices`.
pub(super) fn with_devices(
    loaded: LoadedSetup,
    devices: Result<DeviceReport, CudaAlgebraError>,
) -> LoadedSetup {
    LoadedSetup { devices, ..loaded }
}

/// `loaded`, with the trial run's outcome `trial_run`.
pub(super) fn with_trial_run(
    loaded: LoadedSetup,
    trial_run: Result<f64, CanonicalMpsError<CudaAlgebraError>>,
) -> LoadedSetup {
    LoadedSetup {
        trial_run,
        ..loaded
    }
}

/// The setup guides discovery gives the check, one per library it opens,
/// in the order opened. Relative overrides make discovery open every
/// library without reading a file.
pub(super) fn guides() -> Vec<SetupGuide> {
    let relative = |_: &'static str| Some(OsString::from("relative.so"));
    crate::discovery::discover_from(relative, &PackagedLibraries::default()).guides
}

/// The setup of a host whose libraries loaded and whose steps found
/// `loaded`, checked with no packager's install command.
pub(super) fn setup(loaded: LoadedSetup) -> GpuSetup {
    checked(Ok(loaded), guides())
}

/// The setup of a host where discovery found `report`. The process sees
/// `engine_device` alone, if any, and the trial run succeeded.
pub(super) fn found(report: AvailabilityReport, engine_device: Option<EngineDevice>) -> GpuSetup {
    setup(loaded(report, engine_device))
}

/// The setup of a host where discovery failed with `error`, checked with no
/// packager's install command.
pub(super) fn failed(error: AvailabilityError) -> GpuSetup {
    checked(Err(error), guides())
}

/// `setup`, checked with the packager's install command `install_command`,
/// if any.
pub(super) fn with_install_command(setup: GpuSetup, install_command: Option<&str>) -> GpuSetup {
    GpuSetup {
        install_command: install_command.map(str::to_string),
        ..setup
    }
}

/// The libraries whose floors a scenario sets, in the order of its rows'
/// floors.
pub(super) const FLOORED_LIBRARIES: [&str; 2] = ["CUDA Runtime", "cuTensorNet"];

/// The guide of `library` among `setup`'s.
pub(super) fn guide_of<'s>(setup: &'s mut GpuSetup, library: &str) -> &'s mut SetupGuide {
    setup
        .guides
        .iter_mut()
        .find(|guide| guide.library == library)
        .unwrap_or_else(|| panic!("discovery opens {library}"))
}

/// `setup`, with the oldest compute capability each library runs on
/// replaced by `floors`: the CUDA Runtime's, then cuTensorNet's.
pub(super) fn with_compute_capability_floors(
    mut setup: GpuSetup,
    floors: [Option<ComputeCapability>; 2],
) -> GpuSetup {
    for (library, floor) in FLOORED_LIBRARIES.into_iter().zip(floors) {
        guide_of(&mut setup, library).minimum_compute_capability = floor;
    }
    setup
}

/// The error of a device count that failed with `status`, which CUDA
/// gives for the driver: for instance 35, the driver is too old for the
/// CUDA Runtime, so CUDA cannot count the devices.
pub(super) fn unusable_driver(status: u32) -> CudaAlgebraError {
    CudaAlgebraError::UnusableDriver {
        status,
        message: cuda_message(status).to_string(),
    }
}

/// The error of a device count that failed: the driver is too old for the
/// CUDA Runtime (status 35), so CUDA cannot count the devices.
pub(super) fn unreadable_devices() -> CudaAlgebraError {
    unusable_driver(35)
}

/// The error of a CUDA Runtime call on the engine's device that failed
/// once the devices were counted: `operation`, with status 999.
pub(super) fn failed_device_call(operation: &'static str) -> CudaAlgebraError {
    CudaAlgebraError::NativeCallFailed {
        component: "CUDA Runtime",
        operation,
        status: 999,
        message: cuda_message(999).to_string(),
    }
}

/// The CUDA Runtime's own version not read: `cudaRuntimeGetVersion`
/// failed with status 999.
pub(super) fn runtime_probe_failed() -> LibraryFault {
    LibraryFault::VersionProbeFailed {
        component: "CUDA Runtime",
        status: 999,
        message: cuda_message(999).to_string(),
    }
}

/// A trial run that failed with an error the earlier steps cannot foresee:
/// `cudaMalloc` could not allocate the requested bytes, out of memory.
pub(super) fn failed_trial_run() -> Result<f64, CanonicalMpsError<CudaAlgebraError>> {
    Err(CanonicalMpsError::Algebra(device_out_of_memory()))
}

/// The error of a `cudaMalloc` that could not allocate the requested
/// bytes, out of memory.
pub(super) fn device_out_of_memory() -> CudaAlgebraError {
    CudaAlgebraError::DeviceAllocationFailed {
        bytes: 1 << 20,
        message: "out of memory".to_string(),
    }
}

/// The error of a cuTensorNet call whose workspace needs more memory than
/// CUDA reported free on the device.
pub(super) fn workspace_beyond_free_memory() -> CudaAlgebraError {
    CudaAlgebraError::WorkspaceLimitExceeded {
        required: 1 << 30,
        maximum: 1 << 20,
    }
}

/// The error of an operation that failed with `execution`, whose cleanup
/// then failed with `cleanup`: both are kept.
pub(super) fn with_failed_cleanup(
    execution: CudaAlgebraError,
    cleanup: CudaAlgebraError,
) -> CudaAlgebraError {
    CudaAlgebraError::ExecutionAndCleanupFailed {
        execution: Box::new(execution),
        cleanup: Box::new(cleanup),
    }
}

/// An algebra on `libraries`.
pub(super) fn fake_algebra_on(libraries: Arc<FakeLibraries>) -> CudaAlgebra {
    CudaAlgebra::on_fake_libraries(libraries)
}

/// An algebra on fresh fake libraries.
pub(super) fn fake_algebra() -> CudaAlgebra {
    fake_algebra_on(Arc::new(FakeLibraries::new()))
}

/// An algebra whose gate split applies the identity whatever its gate,
/// as libraries whose split dropped the gate would. Every other call
/// is the inner algebra's.
pub(super) struct GateSplitIgnoringItsGate(pub(super) CudaAlgebra);

impl SiteAlgebra for GateSplitIgnoringItsGate {
    type Tensor = DeviceTensor;
    type Error = CudaAlgebraError;

    fn upload(&self, values: &[Complex64]) -> Result<DeviceTensor, CudaAlgebraError> {
        self.0.upload(values)
    }

    fn read<'t>(
        &self,
        tensor: &'t DeviceTensor,
        len: usize,
    ) -> Result<Cow<'t, [Complex64]>, CudaAlgebraError> {
        self.0.read(tensor, len)
    }

    fn duplicate(
        &self,
        tensor: &DeviceTensor,
        len: usize,
    ) -> Result<DeviceTensor, CudaAlgebraError> {
        self.0.duplicate(tensor, len)
    }

    fn gate_split(
        &self,
        call: &GateSplitCall<'_, DeviceTensor>,
    ) -> Result<GateSplitOutcome<DeviceTensor>, CudaAlgebraError> {
        let (zero, one) = (Complex64::new(0.0, 0.0), Complex64::new(1.0, 0.0));
        let identity = std::array::from_fn(|i| if i % 5 == 0 { one } else { zero });
        self.0.gate_split(&GateSplitCall {
            gate: identity,
            ..*call
        })
    }

    fn qr_move(
        &self,
        call: &QrMoveCall<'_, DeviceTensor>,
    ) -> Result<QrMoveOutcome<DeviceTensor>, CudaAlgebraError> {
        self.0.qr_move(call)
    }
}

/// The audited report, where cuTensorNet loaded from a default path after
/// its packaged file and the system loader's search both failed.
pub(super) fn loaded_after_two_failed_attempts() -> AvailabilityReport {
    audited_with("cuTensorNet", |cutensornet| {
        cutensornet.attempts_before_load = vec![
            failed_attempt(
                "/env/cuquantum/lib/libcutensornet.so.2",
                LibrarySource::Packaged,
                Some(FoundAtPath::Nothing),
                NO_SUCH_FILE,
            ),
            failed_attempt(
                "libcutensornet.so.2",
                LibrarySource::SystemSearch,
                None,
                INVALID_ELF_HEADER,
            ),
        ];
        cutensornet.path = Some(PathBuf::from("/usr/lib/libcutensornet.so.2"));
        cutensornet.source = Some(LibrarySource::DefaultPath);
    })
}
