// Copyright (c) Microsoft Corporation.
// Licensed under the MIT License.

//! Finding the native libraries a GPU run needs on the host, today the CUDA
//! Runtime and cuTensorNet, and checking that the run can use them.
//!
//! A caller preparing a GPU run calls [`discover`], or [`discover_with`]
//! when a package manager installed the libraries where no default path
//! reaches. It gets an [`Availability`], which keeps the libraries loaded
//! with the table of each one's functions. Or it gets an
//! [`AvailabilityError`] saying everything that is wrong, so that it can
//! tell the user or run on the CPU instead. An `Availability` can be
//! relied on: every required function of each table was found, and each
//! library is the audited version.
//!
//! An `Availability`, and the error when a library is at fault
//! ([`AvailabilityError::Unusable`]), carry an [`AvailabilityReport`].
//!
//! Discovery names no library: `libraries::LoadedLibraries` lists them.
//! Each library is opened and checked even when one before it is at fault,
//! so the report lists every fault found. A failed discovery closes the
//! libraries it opened.

pub(crate) mod error;
#[cfg(any(all(test, unix), all(target_os = "linux", target_arch = "x86_64")))]
mod loading;
pub(crate) mod report;
#[cfg(test)]
mod tests;

use crate::setup_guide::SetupGuide;
use crate::{AvailabilityError, AvailabilityReport, PackagedLibraries};
#[cfg(any(all(test, unix), all(target_os = "linux", target_arch = "x86_64")))]
pub(crate) use loading::discover_from;
use std::fmt;

/// The loaded and checked libraries, with their [`AvailabilityReport`].
///
/// Holding it keeps the libraries loaded, and with them every function of
/// their tables. It is `Send` and `Sync`, so one discovery serves every
/// thread.
pub struct Availability {
    report: AvailabilityReport,
    #[cfg(any(all(test, unix), all(target_os = "linux", target_arch = "x86_64")))]
    #[cfg_attr(
        not(all(target_os = "linux", target_arch = "x86_64")),
        allow(
            dead_code,
            reason = "off Linux x86-64 nothing in the crate calls the libraries"
        )
    )]
    libraries: std::sync::Arc<crate::libraries::LoadedLibraries>,
}

impl Availability {
    /// The paths and versions [`discover`] or [`discover_with`] found.
    #[must_use]
    pub fn report(&self) -> &AvailabilityReport {
        &self.report
    }

    /// The loaded libraries, for the CUDA algebra and the setup check. They
    /// stay private to the crate. A caller outside sees their paths and
    /// versions in [`report`](Self::report), and reaches them only through
    /// the crate's public types.
    #[cfg(all(target_os = "linux", target_arch = "x86_64"))]
    pub(crate) fn libraries(&self) -> &std::sync::Arc<crate::libraries::LoadedLibraries> {
        &self.libraries
    }
}

impl fmt::Debug for Availability {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("Availability")
            .field("report", &self.report)
            .finish_non_exhaustive()
    }
}

/// Finds, loads and checks the native libraries a GPU run needs, today the
/// CUDA Runtime and cuTensorNet, as [`discover_with`] does with no packaged
/// libraries.
///
/// It selects no device, allocates no GPU memory and runs no GPU work.
/// Each library has an override variable, today `QDK_CUDART_LIBRARY` and
/// `QDK_CUTENSORNET_LIBRARY`. When set, it names the one absolute path to
/// load. Otherwise the system loader searches for the library's file name,
/// then its default paths are tried in order (README, "Where the libraries
/// are looked for"). Each library is checked whatever the faults of the
/// others.
///
/// # Errors
///
/// [`AvailabilityError::UnsupportedPlatform`] off Linux x86-64. Otherwise
/// [`AvailabilityError::Unusable`] when a library is at fault;
/// [`LibraryFault`](crate::LibraryFault) lists the faults. Its report lists
/// every fault of every library.
pub fn discover() -> Result<Availability, AvailabilityError> {
    discover_with(&PackagedLibraries::default())
}

/// Finds, loads and checks the native libraries a GPU run needs, trying
/// each library's file in `packaged` as well as its override and default
/// paths, in the order `docs/loading.md` gives ("The steps of discovery").
/// So a user whose package manager installed the libraries where no
/// default path reaches, as NVIDIA's Python wheels do, needs no
/// `LD_LIBRARY_PATH` for the two libraries discovery opens.
///
/// # Errors
///
/// As [`discover`].
pub fn discover_with(packaged: &PackagedLibraries) -> Result<Availability, AvailabilityError> {
    discover_with_guides(packaged).availability
}

/// What [`discover_with`] finds, with the setup guide of each library
/// opened. Off Linux x86-64, no library is opened, so there is no guide.
#[cfg(all(target_os = "linux", target_arch = "x86_64"))]
pub(crate) fn discover_with_guides(packaged: &PackagedLibraries) -> Discovered {
    discover_from(std::env::var_os, packaged)
}

#[cfg(not(all(target_os = "linux", target_arch = "x86_64")))]
pub(crate) fn discover_with_guides(_packaged: &PackagedLibraries) -> Discovered {
    let unsupported = AvailabilityError::UnsupportedPlatform {
        platform: format!("{} {}", std::env::consts::OS, std::env::consts::ARCH),
    };
    Discovered {
        availability: Err(unsupported),
        guides: Vec::new(),
    }
}

/// What discovery found, with the setup guide of each library it opened.
/// The setup check shows those libraries and advises about them.
pub(crate) struct Discovered {
    /// The libraries, loaded and checked, or why they cannot be used.
    pub(crate) availability: Result<Availability, AvailabilityError>,
    /// The setup guide of each library opened, in the order opened.
    pub(crate) guides: Vec<SetupGuide>,
}
