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
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct PackagedLibraries {
    /// The absolute paths of the library files installed; a relative one
    /// is skipped. Order matters only between files of one name.
    pub files: Vec<PathBuf>,
    /// The command that installs the libraries with the caller's package
    /// manager, or `None`. The setup check's advice gives it as an example.
    pub install_command: Option<String>,
}
