// Copyright (c) Microsoft Corporation.
// Licensed under the MIT License.

//! A real library standing in for an NVIDIA library, for the tests that
//! need one open: glibc's C library, which every glibc process has loaded.
//! Its parent declares it only on Linux with glibc.

use crate::{
    LibrarySource,
    libraries::loader::{Candidate, OpenLibraryFile, open_library_file},
};
use std::path::PathBuf;

/// The C library of glibc, which the system loader always opens: the test
/// binary itself is linked against it. If its name ever changed, the tests
/// that open it would fail, not pass unchecked.
pub(crate) const ALWAYS_PRESENT_LIBRARY: &str = "libc.so.6";

/// A real open library, standing in for an NVIDIA library where a test needs
/// one open.
pub(crate) fn always_present_library() -> OpenLibraryFile {
    open_library_file(vec![Candidate {
        path: PathBuf::from(ALWAYS_PRESENT_LIBRARY),
        source: LibrarySource::SystemSearch,
    }])
    .expect("the C library is loaded in every glibc process")
    .0
}
