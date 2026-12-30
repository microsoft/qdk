// Copyright (c) Microsoft Corporation.
// Licensed under the MIT License.

//! Discovery where the libraries can be loaded: each library opened and
//! checked, then the [`Availability`] or the error built from the result.
//!
//! It exists so that [`discover`](crate::discover) can run where the
//! libraries load (Linux x86-64), and its tests on any Unix host, while the
//! public types stay on every platform. Its parent declares it under that
//! condition once.

#[cfg(test)]
mod tests;

use super::Availability;
use crate::libraries::{CheckLibrary, InstalledLibraries, LoadedLibraries, Opening};
use crate::{AvailabilityError, AvailabilityReport};
use std::ffi::OsString;

/// Discovery, with the override variables read by `read_variable`.
pub(super) fn discover_from(
    read_variable: impl Fn(&'static str) -> Option<OsString>,
) -> Result<Availability, AvailabilityError> {
    availability_of(InstalledLibraries(read_variable))
}

/// Discovery, with `checker` opening and checking each library: an
/// [`Availability`] when every library is usable, or else the report of
/// every library, the usable ones included.
fn availability_of<C: CheckLibrary>(checker: C) -> Result<Availability, AvailabilityError> {
    let mut opening = Opening::new(checker);
    let libraries = LoadedLibraries::open(&mut opening);
    let report = AvailabilityReport {
        libraries: opening.into_reports(),
    };
    match libraries {
        Some(libraries) => Ok(Availability {
            report,
            libraries: std::sync::Arc::new(libraries),
        }),
        None => Err(AvailabilityError::Unusable(report)),
    }
}
