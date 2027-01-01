// Copyright (c) Microsoft Corporation.
// Licensed under the MIT License.

//! [`SetupGuide`]: what the setup check tells a user about one library, as
//! the library's module declares it in its `LibrarySetupGuide`.
//!
//! The setup check shows each library and advises what to fix, and names
//! none. Each library's module implements `LibrarySetupGuide` beside its
//! `NativeLibrary`. It says what the check shows of the library, what to
//! install, what to do when a CUDA call about the driver fails, the
//! problems of the host its report reveals, and the oldest device it runs
//! on.
//! The variable that overrides it comes from its `NativeLibrary`.
//! Discovery keeps the guide of each library it opens, in the order
//! opened, and gives them to the check. The check finds each library's
//! guide by its name ([`SetupGuide::for_library`]). So a library bound
//! later brings its own guide, and the check does not change. The guides
//! sit at the crate's root, not in `libraries`, because discovery and the
//! check keep and read them on every platform, while `libraries` compiles
//! only where the libraries load.
//!
//! [`DriverFloor`] is how a guide names the driver it needs, and
//! [`ComputeCapability`] the type of a guide's device floor. [`or_unread`]
//! and [`path_or_unread`] are how a guide, and the check, show one of a
//! report's values; a version is shown by its [`VersionEncoding`].

use crate::library_report::{LibraryReport, VersionEncoding};
use std::fmt;

/// What the setup check tells a user about one library, beside what
/// discovery needs of it (its `NativeLibrary`). It is read only through
/// [`SetupGuide::of`], whose guides the check shows and advises from.
#[cfg(any(all(test, unix), all(target_os = "linux", target_arch = "x86_64")))]
pub(crate) trait LibrarySetupGuide: crate::libraries::NativeLibrary {
    /// The oldest compute capability of a CUDA device it runs on, or `None`
    /// when it sets no floor.
    const MINIMUM_COMPUTE_CAPABILITY: Option<ComputeCapability> = None;
    /// The component of its report that is the NVIDIA driver's version,
    /// if it reads one, for instance `CUDA driver`. A failed probe of it
    /// is advised by `failed_driver_call_advice`, by CUDA's status, rather
    /// than with the remedy of the library's copy.
    const DRIVER_VERSION: Option<&'static str> = None;

    /// What to install: the exact build discovery accepts, written from the
    /// audited versions discovery checks, so that the advice never names a
    /// build discovery refuses. For instance `cuTensorNet 2.13.0 (21300)
    /// built against the CUDA Runtime 12.9 (12090)`.
    fn install() -> String;

    /// What to do when a CUDA call about the NVIDIA driver failed with
    /// CUDA's `status`: the probe of `DRIVER_VERSION`, or the count of the
    /// devices (`UnusableDriver`). The advice follows the error, which
    /// quotes the call, the status and CUDA's message. `report` is the
    /// library's, which holds the driver's version when it was read. A
    /// driver version is advised only when that version, or the status,
    /// shows one is needed. `None` when the library says nothing of the
    /// driver.
    fn failed_driver_call_advice(_report: &LibraryReport, _status: u32) -> Option<String> {
        None
    }

    /// What the check shows of the library once loaded (its report has a
    /// source), whether or not discovery succeeded, one line per item. That
    /// is where it was loaded from, and its versions, each `unread` when
    /// the report lacks it.
    fn describe(report: &LibraryReport) -> Vec<String>;

    /// A problem of the host that the usable library's report reveals, in
    /// words for the user with its fix. None by default.
    fn host_problem(_report: &LibraryReport) -> Option<String> {
        None
    }
}

/// A library's `LibrarySetupGuide` as a value, so that the guides of
/// different libraries sit in one list, kept by discovery as it opens
/// them. `SetupGuide::of` copies each field from the library's items.
#[derive(Clone, Debug)]
pub(crate) struct SetupGuide {
    /// The library's name, its `NativeLibrary::NAME`, by which
    /// [`SetupGuide::for_library`] finds the guide.
    pub(crate) library: &'static str,
    /// The variable that overrides the library, its
    /// `NativeLibrary::VARIABLE`, which the advice names.
    pub(crate) variable: &'static str,
    /// What to install, `LibrarySetupGuide::install`.
    pub(crate) install: fn() -> String,
    /// The oldest compute capability of a device it runs on, if it sets
    /// one.
    pub(crate) minimum_compute_capability: Option<ComputeCapability>,
    /// The component of its report that is the NVIDIA driver's version, if
    /// it reads one.
    pub(crate) driver_version: Option<&'static str>,
    /// What to do when a CUDA call about the driver failed with a status,
    /// if it says.
    pub(crate) failed_driver_call_advice: fn(&LibraryReport, u32) -> Option<String>,
    /// The lines the check shows of the library once loaded.
    pub(crate) describe: fn(&LibraryReport) -> Vec<String>,
    /// The problem of the host its report reveals, if any.
    pub(crate) host_problem: fn(&LibraryReport) -> Option<String>,
}

impl SetupGuide {
    /// The guide in `guides` of the library `library` reports on. It is
    /// found by the library's name, so that no caller pairs guides with
    /// reports by their order.
    ///
    /// # Panics
    ///
    /// When `guides` has no guide of that name: discovery keeps the guide
    /// of each library it opens, so each report it makes has one.
    pub(crate) fn for_library<'g>(guides: &'g [Self], library: &LibraryReport) -> &'g Self {
        guides
            .iter()
            .find(|guide| guide.library == library.name)
            .unwrap_or_else(|| {
                panic!(
                    "discovery keeps the guide of each library it opens, \
                     so one of {}",
                    library.name
                )
            })
    }
}

#[cfg(any(all(test, unix), all(target_os = "linux", target_arch = "x86_64")))]
impl SetupGuide {
    /// The guide that `L`'s module declares.
    pub(crate) const fn of<L: LibrarySetupGuide>() -> Self {
        Self {
            library: L::NAME,
            variable: L::VARIABLE,
            install: L::install,
            minimum_compute_capability: L::MINIMUM_COMPUTE_CAPABILITY,
            driver_version: L::DRIVER_VERSION,
            failed_driver_call_advice: L::failed_driver_call_advice,
            describe: L::describe,
            host_problem: L::host_problem,
        }
    }
}

/// The oldest NVIDIA driver a library runs on: the CUDA it must support,
/// and NVIDIA's first Linux driver release that supports it. A user
/// compares that release with `nvidia-smi`'s.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct DriverFloor {
    /// The CUDA the driver must support, as CUDA encodes it
    /// ([`VersionEncoding::Cuda`]).
    pub(crate) cuda: i128,
    /// NVIDIA's first Linux driver release that supports it, for instance
    /// `525.60.13`.
    pub(crate) release: &'static str,
}

/// For instance `a driver for CUDA 12.0 (12000), release 525.60.13 or
/// later`.
impl fmt::Display for DriverFloor {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "a driver for CUDA {}, release {} or later",
            VersionEncoding::Cuda.shown(self.cuda),
            self.release
        )
    }
}

/// A CUDA device's compute capability, the version of its architecture,
/// for instance 7.5. A library's floor and the engine's device compare by
/// it: by major, then minor.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) struct ComputeCapability {
    /// The major revision, the core architecture: the 7 of 7.5.
    pub(crate) major: i32,
    /// The minor revision, an improvement of that architecture: the 5 of
    /// 7.5.
    pub(crate) minor: i32,
}

/// For instance `7.5`.
impl fmt::Display for ComputeCapability {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}.{}", self.major, self.minor)
    }
}

/// `value`, or `unread` when the report lacks it. The setup check also
/// shows a library at fault, whose report lacks the versions it did not
/// read.
pub(crate) fn or_unread(value: Option<impl fmt::Display>) -> String {
    value.map_or_else(|| "unread".to_string(), |value| value.to_string())
}

/// The path `report`'s library was loaded from, in backticks as in the
/// faults, or `unread` when it has none. Each guide's `describe` shows it
/// so.
pub(crate) fn path_or_unread(report: &LibraryReport) -> String {
    or_unread(
        report
            .path
            .as_ref()
            .map(|path| format!("`{}`", path.display())),
    )
}
