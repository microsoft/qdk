// Copyright (c) Microsoft Corporation.
// Licensed under the MIT License.

//! `TensorCalls` on the loaded libraries, called on stand-in functions:
//! what our wrappers pass a native call, and what they do with the status
//! it returns.

use crate::engine::cuda_algebra_error::CudaAlgebraError;
use crate::engine::native_calls::{
    NativePointer,
    loaded_libraries::on_stand_ins,
    session_calls::CuTensorNetHandle,
    tensor_calls::{SvdSetting, TensorCalls, TensorSvdConfig},
};
use crate::libraries::{LoadedLibraries, cutensornet::v2_13};
use crate::test_utils::stand_ins::StandInResolver;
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
        SvdSetting::DiscardedWeightCutoff(DISCARDED_WEIGHT_CUTOFF),
        SvdSetting::RelativeCutoff(RELATIVE_CUTOFF),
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
    on_stand_ins(
        &StandInResolver::audited()
            .with(
                "cutensornetTensorSVDConfigSetAttribute",
                refuse_setting as *const (),
            )
            .with("cutensornetGetErrorString", refusal_message as *const ())
            .without("cutensornetGetLastError"),
    )
}

/// The relative cutoff the tests set, of a numerical-rank threshold's
/// size; the stand-in [`accept_each_cutoff_as_a_double`] accepts it.
const RELATIVE_CUTOFF: f64 = 3.0e-11;

/// The discarded-weight cutoff the tests set; the stand-in
/// [`accept_each_cutoff_as_a_double`] accepts it.
const DISCARDED_WEIGHT_CUTOFF: f64 = 0.125;

/// cuTensorNet reads each cutoff as a double under its own attribute
/// (`CUTENSORNET_TENSOR_SVD_CONFIG_REL_CUTOFF` and
/// `…_DISCARDED_WEIGHT_CUTOFF`): another attribute, such as the absolute
/// cutoff, or another size or value, would truncate the split by a rule
/// the algebra did not ask for. So `configure_svd` passes each cutoff under
/// its attribute, as the 8 bytes of its `f64`. The stand-in accepts only
/// those two settings: each cutoff at its value is accepted, and each at
/// the other's value is refused, which shows the stand-in reads the value.
#[test]
fn each_cutoff_reaches_cutensornet_as_a_double_under_its_attribute() {
    let libraries = on_stand_ins(
        &StandInResolver::audited()
            .with(
                "cutensornetTensorSVDConfigSetAttribute",
                accept_each_cutoff_as_a_double as *const (),
            )
            .with("cutensornetGetErrorString", refusal_message as *const ())
            .without("cutensornetGetLastError"),
    );
    let handle = CuTensorNetHandle::from_pointer(NonNull::dangling());
    let config = TensorSvdConfig::from_pointer(NonNull::dangling());
    for (setting, accepted) in [
        (SvdSetting::RelativeCutoff(RELATIVE_CUTOFF), true),
        (
            SvdSetting::DiscardedWeightCutoff(DISCARDED_WEIGHT_CUTOFF),
            true,
        ),
        (SvdSetting::RelativeCutoff(DISCARDED_WEIGHT_CUTOFF), false),
        (SvdSetting::DiscardedWeightCutoff(RELATIVE_CUTOFF), false),
    ] {
        let configured = libraries.configure_svd(handle, config, setting);
        assert_eq!(configured.is_ok(), accepted, "{setting:?}: {configured:?}");
    }
}

/// `cutensornetTensorSVDConfigSetAttribute`, accepting the relative cutoff
/// [`RELATIVE_CUTOFF`] and the discarded-weight cutoff
/// [`DISCARDED_WEIGHT_CUTOFF`], each as the 8 bytes of a double, and
/// refusing every other attribute, size or value.
unsafe extern "C" fn accept_each_cutoff_as_a_double(
    _handle: v2_13::cutensornetHandle_t,
    _config: v2_13::cutensornetTensorSVDConfig_t,
    attribute: v2_13::cutensornetTensorSVDConfigAttributes_t,
    value: *const c_void,
    bytes: usize,
) -> v2_13::cutensornetStatus_t {
    let expected = match attribute {
        v2_13::cutensornetTensorSVDConfigAttributes_t_CUTENSORNET_TENSOR_SVD_CONFIG_REL_CUTOFF => {
            RELATIVE_CUTOFF
        }
        v2_13::cutensornetTensorSVDConfigAttributes_t_CUTENSORNET_TENSOR_SVD_CONFIG_DISCARDED_WEIGHT_CUTOFF => {
            DISCARDED_WEIGHT_CUTOFF
        }
        _ => return REFUSED,
    };
    if bytes != size_of::<f64>() {
        return REFUSED;
    }
    // SAFETY: `configure_svd` passes `bytes` readable bytes at `value`, and
    // `bytes` is a double's size.
    let given = unsafe { value.cast::<f64>().read_unaligned() };
    if given.to_bits() == expected.to_bits() {
        v2_13::cutensornetStatus_t_CUTENSORNET_STATUS_SUCCESS
    } else {
        REFUSED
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
