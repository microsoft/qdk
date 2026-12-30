// Copyright (c) Microsoft Corporation.
// Licensed under the MIT License.

//! `TensorCalls` on the loaded libraries, called on stand-in functions:
//! what our wrappers do with the status a native call returns.

use crate::engine::cuda_algebra_error::CudaAlgebraError;
use crate::engine::native_calls::{
    NativePointer,
    session_calls::CuTensorNetHandle,
    tensor_calls::{SvdSetting, TensorCalls, TensorSvdConfig},
};
use crate::libraries::{
    BoundLibrary, LoadedLibraries,
    cuda_runtime::CudaFunctions,
    cutensornet::{CuTensorNetFunctions, v2_13},
    function_table::FunctionTable,
};
use crate::test_utils::stand_ins::{StandInResolver, always_present_library};
use std::ffi::{c_char, c_void};
use std::ptr::NonNull;

/// The status the stand-in `cutensornetTensorSVDConfigSetAttribute`
/// returns: any but `CUTENSORNET_STATUS_SUCCESS` (0).
const REFUSED: v2_13::cutensornetStatus_t = 7;

/// A gate split runs its SVD with the settings the algebra asked for, or
/// fails: were a refusal ignored, the algebra could not tell which
/// settings the split runs with. So `configure_svd` returns the library's
/// refusal as a failed native call, with its status. The rows cover both
/// ways a setting is passed: an enumerated choice (the algorithm, the
/// norm, each partition) and a double (each cutoff).
#[test]
fn a_refused_svd_setting_fails_the_call() {
    let libraries = refusing_every_svd_setting();
    let handle = CuTensorNetHandle::from_pointer(NonNull::dangling());
    let config = TensorSvdConfig::from_pointer(NonNull::dangling());
    for setting in [
        SvdSetting::AlgorithmGesvd,
        SvdSetting::NormalizationL2,
        SvdSetting::PartitionUs,
        SvdSetting::PartitionSv,
        SvdSetting::DiscardedWeightCutoff(0.125),
        SvdSetting::RelativeCutoff(0.125),
    ] {
        let refused = libraries.configure_svd(handle, config, setting);
        assert!(
            matches!(
                refused,
                Err(CudaAlgebraError::NativeCallFailed {
                    component: "cuTensorNet",
                    operation: "cutensornetTensorSVDConfigSetAttribute",
                    status: REFUSED,
                    ..
                })
            ),
            "{setting:?}: {refused:?}"
        );
    }
}

/// Libraries whose `cutensornetTensorSVDConfigSetAttribute` refuses every
/// setting. Of their other functions, only those that word the refusal
/// may be called.
fn refusing_every_svd_setting() -> LoadedLibraries {
    let resolver = StandInResolver::audited()
        .with(
            "cutensornetTensorSVDConfigSetAttribute",
            refuse_setting as *const (),
        )
        .with("cutensornetGetErrorString", refusal_message as *const ())
        .without("cutensornetGetLastError");
    LoadedLibraries {
        cutensornet: BoundLibrary {
            functions: CuTensorNetFunctions::resolve(&resolver)
                .expect("the stand-ins resolve every required name"),
            library: always_present_library(),
        },
        cuda_runtime: BoundLibrary {
            functions: CudaFunctions::resolve(&resolver)
                .expect("the stand-ins resolve every required name"),
            library: always_present_library(),
        },
    }
}

/// `cutensornetTensorSVDConfigSetAttribute`, refusing.
unsafe extern "C" fn refuse_setting(
    _handle: v2_13::cutensornetHandle_t,
    _config: v2_13::cutensornetTensorSVDConfig_t,
    _attribute: v2_13::cutensornetTensorSVDConfigAttributes_t,
    _value: *const c_void,
    _bytes: usize,
) -> v2_13::cutensornetStatus_t {
    REFUSED
}

/// `cutensornetGetErrorString`, wording every status the same way.
unsafe extern "C" fn refusal_message(_status: v2_13::cutensornetStatus_t) -> *const c_char {
    c"a refused setting".as_ptr()
}
