// Copyright (c) Microsoft Corporation.
// Licensed under the MIT License.

//! What [`discover`](crate::discover) promises its callers on every
//! platform: where it refuses to run, and that its result can be shared.
//! What it promises where the libraries load is tested in `loading`'s
//! tests. How a caller reads the report, and the error's message, are
//! tested in their modules' files.

use crate::Availability;

fn assert_send_sync<T: Send + Sync>() {}

/// A caller discovers once and hands the result to the threads that run
/// shots.
#[test]
fn availability_can_be_shared_across_threads() {
    assert_send_sync::<Availability>();
}

/// Off Linux x86-64 (macOS, Windows, Linux on ARM), a GPU run is refused at
/// once, naming the platform: this host's OS and architecture (the
/// message's wording is tested with the error).
#[cfg(not(all(target_os = "linux", target_arch = "x86_64")))]
#[test]
fn discovery_off_linux_x86_64_is_unsupported() {
    let Err(crate::AvailabilityError::UnsupportedPlatform { platform }) = crate::discover() else {
        panic!("discovery runs only on Linux x86-64");
    };
    assert_eq!(
        platform,
        format!("{} {}", std::env::consts::OS, std::env::consts::ARCH)
    );
}
