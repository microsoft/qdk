// Copyright (c) Microsoft Corporation.
// Licensed under the MIT License.

//! The CUDA Runtime, NVIDIA's API to the GPU, on which cuTensorNet runs.
//!
//! This module holds what discovery and the setup check's library steps
//! assume of the CUDA Runtime. Its `NativeLibrary` says where it is looked
//! for, the functions looked up in it (`CudaFunctions`), and its versions.
//! Its versions are `CUDA Runtime`, which must be 12.9, and `CUDA driver`,
//! reported only. Its `LibrarySetupGuide` says what the setup check shows
//! of it and advises. CUDA encodes a version as `1000·major + 10·minor`
//! (`12090` is 12.9).
//!
//! One file per family of the table's functions declares their
//! function-pointer types (for instance `memory`: free memory, allocation,
//! release and copies). Each type is named as its function, as the table's
//! fields are.
//!
//! `cudart_12`, in `generated/`, declares the CUDA Runtime 12's API: the
//! functions, types and constants of its header. A function pointer is only
//! as right as the C signature it was declared with. `cudart_12` is
//! bindgen's output of `scripts/generate_bindings.py`, from what
//! `bindings.toml` in this module's folder pins. It also declares the CUDA
//! stream type that cuTensorNet's bindings import. It declares the header's
//! version too: the crate does not compile unless it is the accepted one.

#![allow(
    non_camel_case_types,
    reason = "each function-pointer type is named as its C function"
)]

pub(crate) mod device;
pub(crate) mod error_strings;
pub(crate) mod memory;
pub(crate) mod stream;
#[cfg(test)]
mod tests;
pub(crate) mod versions;

/// The output of `scripts/generate_bindings.py`.
mod generated {
    #[allow(
        clippy::all,
        clippy::pedantic,
        dead_code,
        rustdoc::all,
        non_camel_case_types,
        non_snake_case,
        non_upper_case_globals,
        unused_imports,
        reason = "bindgen's output, not reviewed, keeps NVIDIA's C identifiers and documentation"
    )]
    pub(crate) mod cudart_12;
}
pub(crate) use generated::cudart_12;

use super::{
    NativeLibrary, ProbedVersions,
    setup_guide::{DriverFloor, LibrarySetupGuide, or_unread, path_or_unread},
};
use crate::{
    AuditedComponent, LibraryFault, LibraryReport,
    libraries::function_table::{FunctionTable, SymbolResolver},
    library_report::VersionEncoding,
};
use std::ffi::CStr;

/// The CUDA Runtime library (libcudart): where its file is looked for, the
/// version it must have, and the tables of the functions looked up in it.
///
/// [`discover`](crate::discover) opens it first, through
/// [`LoadedLibraries::open`](super::LoadedLibraries::open), as cuTensorNet
/// runs on it. Discovery's steps are in docs/loading.md, "The steps of
/// discovery".
pub(crate) struct CudaRuntime;

/// NVIDIA's floor for CUDA 12 on Linux, 525.60.13: the oldest driver of
/// CUDA 12's minor version compatibility (NVIDIA's CUDA 12.9 release
/// notes, "CUDA Toolkit and Minimum Required Driver Version for CUDA Minor
/// Version Compatibility"). A driver older than it runs no CUDA 12
/// Runtime. A driver at or above it may still lack features the CUDA
/// Runtime 12.9 uses; those release notes also give the driver of the CUDA
/// 12.9 release itself. The QDK adds no floor of its own.
const DRIVER_FLOOR: DriverFloor = DriverFloor {
    cuda: 12_000,
    release: "525.60.13",
};

/// The component of the CUDA Runtime's report that is the driver's
/// version.
const DRIVER: &str = "CUDA driver";

/// The driver version CUDA reports, with success, when no NVIDIA driver is
/// installed (`cudaDriverGetVersion`'s documentation).
const NO_DRIVER: i128 = 0;

/// The CUDA Runtime 12.9, the release the bindings were audited against.
/// cuTensorNet must also have been built against it.
pub(super) const AUDITED_VERSION: i32 = 12_090;

// The bindings must come from the audited release's header, which declares
// its version. A new header changes the bindings, which must be audited
// before this version is changed to accept it.
const _: () = assert!(
    cudart_12::CUDART_VERSION.cast_signed() == AUDITED_VERSION,
    "the bindings come from another CUDA Runtime release than the audited one"
);

impl NativeLibrary for CudaRuntime {
    const NAME: &'static str = "CUDA Runtime";
    const VARIABLE: &'static str = "QDK_CUDART_LIBRARY";
    const FILE_NAME: &'static str = "libcudart.so.12";
    const DEFAULTS: &'static [&'static str] =
        &["/usr/local/cuda-12.9/targets/x86_64-linux/lib/libcudart.so.12"];
    type Functions = CudaFunctions;

    /// Reads the CUDA Runtime's version, which must be 12.9, and the
    /// driver's, which is not checked. Each is read when its function is
    /// found, whether or not the other functions are.
    fn probe_versions<R: SymbolResolver>(resolver: &R) -> ProbedVersions {
        let mut probed = ProbedVersions::default();
        let functions = CudaVersionFunctions::resolve(resolver)
            .expect("a table of optional rows is resolved whatever is missing");
        if let Some(runtime_get_version) = functions.cudaRuntimeGetVersion {
            let runtime = probe_version(
                "CUDA Runtime",
                runtime_get_version,
                functions.cudaGetErrorString,
            );
            match runtime {
                Ok(found) => probed.audited(
                    AuditedComponent::CudaRuntime,
                    found.into(),
                    AUDITED_VERSION.into(),
                ),
                Err(fault) => probed.faults.push(fault),
            }
        }
        if let Some(driver_get_version) = functions.cudaDriverGetVersion {
            let driver = probe_version(
                "CUDA driver",
                driver_get_version,
                functions.cudaGetErrorString,
            );
            match driver {
                Ok(found) => probed.reported("CUDA driver", found.into()),
                Err(fault) => probed.faults.push(fault),
            }
        }
        probed
    }
}

impl LibrarySetupGuide for CudaRuntime {
    const DRIVER_VERSION: Option<&'static str> = Some(DRIVER);

    /// The audited CUDA Runtime release, the version `probe_versions`
    /// checks.
    fn install() -> String {
        format!(
            "the CUDA Runtime {}",
            AuditedComponent::CudaRuntime
                .encoding()
                .shown(AUDITED_VERSION.into())
        )
    }

    /// A driver version is advised only on evidence of one:
    ///
    /// - the driver read is below the floor, whatever `status`: the floor;
    /// - CUDA reports the driver insufficient
    ///   (`cudaErrorInsufficientDriver`), and no read shows that it
    ///   supports the audited CUDA Runtime's CUDA: a driver for that CUDA,
    ///   saying that the read meets the floor when it does;
    /// - any other status (CUDA could not initialize, a stub driver, a
    ///   call that failed otherwise), or a read that already supports that
    ///   CUDA: no version, a check of the driver's installation.
    fn failed_driver_call_advice(report: &LibraryReport, status: u32) -> Option<String> {
        let driver = report
            .version(DRIVER)
            .filter(|&driver| VersionEncoding::Cuda.readable(driver).is_some());
        if let Some(below) = driver.and_then(below_floor) {
            return Some(below);
        }
        let insufficient = status == cudart_12::cudaError_cudaErrorInsufficientDriver;
        let cuda = |version: i128| VersionEncoding::Cuda.shown(version);
        Some(match driver {
            _ if !insufficient => CHECK_THE_DRIVER.to_string(),
            Some(driver) if driver >= i128::from(AUDITED_VERSION) => format!(
                "the NVIDIA driver supports CUDA {}, at or above the CUDA \
                 Runtime's {}: {CHECK_THE_DRIVER}",
                cuda(driver),
                cuda(i128::from(AUDITED_VERSION))
            ),
            Some(driver) => format!(
                "the NVIDIA driver supports CUDA {}, which meets CUDA 12's \
                 floor: {}",
                cuda(driver),
                audited_runtime_driver()
            ),
            None => audited_runtime_driver(),
        })
    }

    /// Its path and version, and the CUDA the driver supports, that there
    /// is no driver, or the value the driver reported when it is no CUDA
    /// version.
    fn describe(report: &LibraryReport) -> Vec<String> {
        let cuda = |version: i128| VersionEncoding::Cuda.shown(version);
        let driver = match report.version(DRIVER) {
            None => "unread".to_string(),
            Some(NO_DRIVER) => "none".to_string(),
            Some(driver) if VersionEncoding::Cuda.readable(driver).is_some() => {
                format!("supports CUDA {}", cuda(driver))
            }
            Some(driver) => format!("reports {}", cuda(driver)),
        };
        vec![
            format!(
                "CUDA Runtime: {}, version {}",
                path_or_unread(report),
                or_unread(
                    report
                        .version(AuditedComponent::CudaRuntime.name())
                        .map(cuda)
                ),
            ),
            format!("{DRIVER}: {driver}"),
        ]
    }

    /// No NVIDIA driver, or one whose CUDA is below the floor. A value
    /// that is no CUDA version shows nothing of the driver, so it is no
    /// problem here: the later steps observe whether CUDA accepts the
    /// driver.
    fn host_problem(report: &LibraryReport) -> Option<String> {
        below_floor(report.version(DRIVER)?)
    }
}

/// The problem of `driver`, the driver version CUDA reported, when it is
/// below [`DRIVER_FLOOR`], with the floor to install: no driver, or a
/// CUDA below the floor's. `None` when it meets the floor or is no CUDA
/// version.
fn below_floor(driver: i128) -> Option<String> {
    if driver == NO_DRIVER {
        return Some(format!(
            "no NVIDIA driver was found: install {DRIVER_FLOOR}"
        ));
    }
    let readable = VersionEncoding::Cuda.readable(driver).is_some();
    (readable && driver < DRIVER_FLOOR.cuda).then(|| {
        format!(
            "the NVIDIA driver supports CUDA {} only: install {DRIVER_FLOOR}",
            VersionEncoding::Cuda.shown(driver)
        )
    })
}

/// What to install when CUDA reports insufficient a driver the floor does
/// not rule out: a driver for the audited CUDA Runtime's CUDA. Its release
/// is NVIDIA's to state, in the table of each CUDA Toolkit's driver
/// versions in its release notes.
fn audited_runtime_driver() -> String {
    format!(
        "install a driver that supports CUDA {}, the CUDA Runtime's: the \
         table of each CUDA Toolkit's driver versions, in NVIDIA's CUDA \
         Toolkit release notes, gives its oldest release, and `nvidia-smi` \
         shows the one installed",
        VersionEncoding::Cuda.shown(i128::from(AUDITED_VERSION))
    )
}

/// The advice when a failed CUDA call about the driver shows no driver
/// version to install.
const CHECK_THE_DRIVER: &str = "check the NVIDIA driver's installation with `nvidia-smi`";

/// `cudaStreamLegacy`, `((cudaStream_t)0x1)`: the legacy default stream,
/// which `cudaMemcpy` runs on. `cudart_12` lacks it, as bindgen does not
/// translate a macro that casts. Compiled wherever `loaded_libraries` is,
/// its one user.
#[cfg(any(
    all(test, target_os = "linux", target_env = "gnu"),
    all(target_os = "linux", target_arch = "x86_64")
))]
pub(crate) const STREAM_LEGACY: usize = 1;

super::function_table::function_table! {
    /// Every CUDA Runtime function discovery looks up.
    #[expect(
        dead_code,
        reason = "the version rows are only looked up, so that a missing \
                  one is reported (the versions are read through \
                  CudaVersionFunctions)"
    )]
    struct CudaFunctions, declared in cudart_12 {
        required versions::cudaRuntimeGetVersion,
        required versions::cudaDriverGetVersion,
        required device::cudaGetDeviceCount,
        required device::cudaSetDevice,
        required device::cudaDeviceGetAttribute,
        required error_strings::cudaGetErrorString,
        required memory::cudaMemGetInfo,
        required memory::cudaMalloc,
        required memory::cudaFree,
        required memory::cudaMemcpy,
        required stream::cudaStreamCreateWithFlags,
        required stream::cudaStreamSynchronize,
        required stream::cudaStreamDestroy,
    }
}

super::function_table::function_table! {
    /// The functions that read the versions, each optional, looked up on
    /// their own (`NativeLibrary::probe_versions` says why). The main table
    /// reports those missing.
    struct CudaVersionFunctions, declared in cudart_12 {
        optional versions::cudaRuntimeGetVersion,
        optional versions::cudaDriverGetVersion,
        optional error_strings::cudaGetErrorString,
    }
}

/// Calls a CUDA version function, `cudaRuntimeGetVersion` or
/// `cudaDriverGetVersion`, and returns the version it writes, or its failure
/// with CUDA's status and text (when `cudaGetErrorString` was found).
fn probe_version(
    component: &'static str,
    probe: versions::VersionProbeFn,
    get_error_string: Option<error_strings::cudaGetErrorString>,
) -> Result<i32, LibraryFault> {
    let mut version = 0;
    // SAFETY: `version` is a valid writable `int` and both pointers were
    // resolved with their exact audited signatures from a retained library.
    let status = unsafe { probe(&raw mut version) };
    if status == cudart_12::cudaError_cudaSuccess {
        return Ok(version);
    }
    let Some(get_error_string) = get_error_string else {
        return Err(LibraryFault::VersionProbeFailed {
            component,
            status,
            message: "no text: cudaGetErrorString is missing".to_string(),
        });
    };
    // SAFETY: CUDA owns the returned null-terminated string; it is copied
    // immediately and never retained as a borrowed pointer.
    let message_ptr = unsafe { get_error_string(status) };
    let message = if message_ptr.is_null() {
        "CUDA returned a null error string".to_string()
    } else {
        // SAFETY: non-null CUDA error strings are documented as
        // null-terminated and library-owned.
        unsafe { CStr::from_ptr(message_ptr) }
            .to_string_lossy()
            .into_owned()
    };
    Err(LibraryFault::VersionProbeFailed {
        component,
        status,
        message,
    })
}
