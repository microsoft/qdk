// Copyright (c) Microsoft Corporation.
// Licensed under the MIT License.

//! [`PackagedLibraries`]: the library files a package manager installed,
//! which a caller gives discovery to try before the system loader's search
//! and the default paths. It sits at the crate's root, not in `libraries`,
//! because callers name it on every platform, while `libraries` compiles
//! only where the libraries load.

use std::path::PathBuf;

/// The library files a package manager installed, for
/// [`discover_with`](crate::discover_with), and the command that installs
/// them.
///
/// A package manager can install the libraries where no default path
/// reaches. NVIDIA's Python wheels (`cutensornet-cu12`,
/// `nvidia-cuda-runtime-cu12`) put them inside a Python environment, whose
/// files a caller that reads the environment can name. For each library
/// without an override, the first absolute file of its file name
/// (`libcutensornet.so.2`, `libcudart.so.12`) is tried before the system
/// loader's search and the default paths. A relative file, a later file of
/// that name, or a file of another name, is not tried. `Default` is no
/// file and no command, which is what [`discover`](crate::discover) uses.
///
/// The files are the libraries discovery opens. The libraries those depend
/// on are not taken from the files: the system loader must find them.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct PackagedLibraries {
    /// The paths of the library files installed; a relative one is
    /// skipped. Order matters only between files of one name. Set only by
    /// [`from_files`](Self::from_files).
    files: Vec<PathBuf>,
    /// The command that installs the libraries with the caller's package
    /// manager, or `None`. The setup check's advice gives it as an example.
    /// It is only shown, never run, so any value is safe.
    pub install_command: Option<String>,
}

impl PackagedLibraries {
    /// The library files `files`, with no install command.
    ///
    /// # Safety
    ///
    /// Discovery opens the files the type's doc says are tried, which runs
    /// their code and that of the libraries they load, then calls their
    /// functions with the audited bindings' types. Neither can be checked, so
    /// the caller must ensure that:
    ///
    /// - each such file is the NVIDIA library of its file name, whose
    ///   functions have the bindings' ABI;
    /// - every library it loads has initializers and finalizers that are
    ///   sound to run.
    #[must_use]
    pub unsafe fn from_files(files: Vec<PathBuf>) -> Self {
        Self {
            files,
            install_command: None,
        }
    }

    /// The library files, for discovery to pick each library's file.
    #[cfg(any(all(test, unix), all(target_os = "linux", target_arch = "x86_64")))]
    pub(crate) fn files(&self) -> &[PathBuf] {
        &self.files
    }
}
