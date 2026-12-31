# The CUDA algebra: phases, native calls and numerics

The details behind the README's
[MPS engine](../README.md#the-mps-engine): the algebra's terms; the
phases each `SiteAlgebra` method of the CUDA algebra runs, how and why;
when each guarantee holds; what
follows a failure; and the numerics of its gate split and move of the
center.

## The algebra's terms

The algebra keeps these to bridge the engine's synchronous calls and
cuTensorNet's asynchronous ones:

- **CUDA device:** one GPU, as CUDA numbers them. The algebra runs on
  device 0 ([`settings.rs`](../src/engine/cuda_algebra/settings.rs)).
- **CUDA stream:** a queue of work for a device. A call queued on it
  returns at once, and the device runs the queue in order. The host waits
  for the queue (synchronizes it) only when it needs a result. This is
  what makes cuTensorNet's calls asynchronous.
- **Device session:** the algebra's device, stream and cuTensorNet handle
  ([`DeviceSession`](../src/engine/cuda_algebra/device_session.rs)). The
  algebra queues its work on the session's stream. The handle is the
  library's context, on which each native object is created. The algebra
  shares the session with its tensors, so it closes after the last of
  them.
- **Device tensor:** one site, a device buffer of complex doubles in the
  contract's layout
  ([`DeviceTensor`](../src/engine/cuda_algebra/device_tensor.rs)). It keeps
  the session alive, so it may outlive the algebra. Only the algebra that
  made it accepts it.
- **Workspace:** the memory cuTensorNet asks its caller to lend a call, in
  four slots: device or host, scratch or cache. The algebra keeps one
  workspace descriptor and one buffer per slot, its
  [scratch](../src/engine/cuda_algebra/scratch.rs), grown to the largest
  call's and never shrunk.
- **Prepared contraction network:** cuTensorNet's object for contracting
  two tensors, its path found by cuTensorNet and prepared once, then
  reused with new buffers. The algebra keeps one per shape, meaning the
  inputs' extents and the tensors' labels
  ([`contraction.rs`](../src/engine/cuda_algebra/contraction.rs)). Once it
  holds the bound in [`settings.rs`](../src/engine/cuda_algebra/settings.rs),
  it releases them all and starts over.
- **Call scope:** what one method creates (descriptors, SVD settings,
  intermediate buffers, its outputs), released in one place when it
  returns ([`call_scope.rs`](../src/engine/cuda_algebra/call_scope.rs)).
- **Poison:** a failed method that cannot wait for the device cannot tell
  when the device is done with its buffers. The algebra is then poisoned:
  every later method returns `CudaAlgebraError::Poisoned`
  ([`algebra_session.rs`](../src/engine/cuda_algebra/algebra_session.rs)).

The settings the algebra fixes, and how each was chosen, are in
[`settings.rs`](../src/engine/cuda_algebra/settings.rs).
[`cuda_algebra.rs`](../src/engine/cuda_algebra.rs) maps its files.

## The phases

Each `SiteAlgebra` method of the algebra runs some of these phases,
bind first ([the table below](#how-each-sitealgebra-method-is-implemented)).

- **bind**: the algebra's device selected, as CUDA's current device is
  per thread. A successful bind leaves it current, and the previous
  device is not restored.
- **copy**: values copied to the device, to the host or on the device,
  then waited for. The copies run on CUDA's legacy default stream, which
  the algebra's stream does not wait for.
- **describe**: a descriptor per tensor of the call (its extents and mode
  labels). A gate split also gets its SVD's settings and a record of its
  truncation.
- **lend**: cuTensorNet sizes the call's workspace. The algebra lends
  each slot the call asks memory for from its scratch, grown if needed. A
  device growth beyond the free memory CUDA reports just before is refused
  (`CudaAlgebraError::WorkspaceLimitExceeded`). If `cudaMalloc` then
  reports no memory for it (`cudaErrorMemoryAllocation`), the growth fails
  as any such device allocation does
  ([`CudaAlgebraError::DeviceAllocationFailed`](../src/engine/cuda_algebra_error.rs));
  another `cudaMalloc` failure is `CudaAlgebraError::NativeCallFailed`. A
  host growth the allocator refuses fails the call
  (`CudaAlgebraError::HostAllocationFailed`).
- **factor**: one `GateSplit` or one `TensorQR`, waited for.
- **prepare**: for a contraction of a shape not kept yet, a network made,
  its path found, its workspace sized and lent (as in **lend**), and the
  network prepared, then kept for that shape.
- **contract**: a kept network's workspace sized and lent (as in
  **lend**), then one pairwise contraction on it, waited for.
- **release**: the call scope's descriptors, settings and intermediate
  buffers released.

## How each `SiteAlgebra` method is implemented

The algebra's implementation of each `SiteAlgebra` method runs the phases
its row names. Of its arguments, it checks the tensors it reads
([`device_tensor.rs`](../src/engine/cuda_algebra/device_tensor.rs)), the
extents of a gate split or a move of the center, and a gate split's
cutoff.

| `SiteAlgebra` method | Phases                                                                                                 | How                                                                                                                                                                                                | Why                                                                                                                                                                                              |
| -------------------- | ------------------------------------------------------------------------------------------------------ | -------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- | ------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------ |
| `upload`             | bind; copy                                                                                             | a new device buffer, the host values copied into it                                                                                                                                                | the sites live on the device, where they are factored                                                                                                                                            |
| `read`               | bind; copy                                                                                             | the first `len` elements copied to a host vector; refused when the tensor holds fewer                                                                                                              | the engine contracts on the host the sites a read needs; the check keeps the device from reading memory the tensor does not own                                                                  |
| `duplicate`          | bind; copy                                                                                             | a new device buffer, the first `len` elements copied into it on the device; refused as `read` is                                                                                                   | a fork's sites change apart from its parent's, with no round trip through the host                                                                                                               |
| `gate_split`         | bind; describe; copy (the gate); lend; factor; release                                                 | one `GateSplit`, its report checked ([`gate_split.rs`](../src/engine/cuda_algebra/gate_split.rs), [Numerics](#numerics))                                                                           | one native call contracts the gate and splits the pair; a reported bond or discarded weight outside the contract's bounds is `CudaAlgebraError::InvalidNativeResult`, never passed to the engine |
| `qr_move`            | bind; copy, prepare and contract (a one-site gate); describe; lend; factor; prepare; contract; release | the gate, if any, contracted into the site the center leaves; one `TensorQR` of that site; its small factor contracted into the other site ([`qr_move.rs`](../src/engine/cuda_algebra/qr_move.rs)) | a QR moves the center without truncating; a network costs a path search and a preparation, so each shape's is made once, as a run's moves repeat their shapes                                    |

Dropping a tensor or the algebra releases what it holds, outside the
`SiteAlgebra` methods. A `Drop` cannot return an error;
[At a drop](#when-each-guarantee-holds) says what a failed release does.

- **a tensor:** bind, then `cudaFree`
  ([`device_tensor.rs`](../src/engine/cuda_algebra/device_tensor.rs)). A
  poisoned algebra keeps the buffer instead
  ([below](#when-a-method-or-a-release-fails)). If the bind fails, the
  buffer is leaked, since only its device can free it.
- **the algebra:** bind, then the networks, the workspace descriptor, the
  lent memory and the gate's and singular values' buffers released
  ([`cuda_algebra.rs`](../src/engine/cuda_algebra.rs)).

## When each guarantee holds

A caller can rely on each from the step named, whatever the method.

- **At the opening** (`CudaAlgebra::new`, `CudaMpsEngine::try_from`):
  - a host without device 0 gets `CudaAlgebraError::NoDevice` (the CUDA
    Runtime counts no device, or reports none). One where counting the
    devices (`cudaGetDeviceCount`) fails because CUDA could not
    initialize, or its driver is a stub or older than the runtime, gets
    [`CudaAlgebraError::UnusableDriver`](../src/engine/cuda_algebra_error.rs).
    Both come before any device is selected;
  - a failed opening attempts to release what it made, by the rules of a
    close below.
- **At each method:**
  - a poisoned algebra returns `CudaAlgebraError::Poisoned`, before any
    other check;
  - another engine's tensor is refused before the device is selected;
  - a tensor shorter than the call reads, an upload or a duplicate of no
    element, an extent of 0, extents whose product overflows, and a gate
    split's cutoff not in $[0, 1)$ are refused before any native object
    is made;
  - the inputs are left unchanged, as
    [the contract](../../canonical_mps/README.md#the-operations) asks
    ([`call_scope.rs`](../src/engine/cuda_algebra/call_scope.rs)), and the
    method returns once its work on the device is done, so the engine may
    use a tensor at once.
- **When a method fails, and at a drop:** as
  [`CudaAlgebra`'s doc](../src/engine/cuda_algebra.rs) says under "When
  CUDA or cuTensorNet fails", and [below](#when-a-method-or-a-release-fails)
  in the order the algebra acts.

## When a method or a release fails

When a method fails, its release phase first waits for the device
(`cudaStreamSynchronize`, and on the legacy stream too if the method
copied), since the failed work may still write the call's buffers. It
then frees the outputs too.

If that wait fails, the algebra is poisoned: every later method returns
`CudaAlgebraError::Poisoned`. The call's objects and buffers, the tensors
dropped since and the algebra's own memory are then freed only after a
successful wait for the device (its stream and its copies). That wait is
tried at the algebra's close, then at the session's; if neither succeeds,
they are leaked, and so are the session's stream and handle, since the
device may still run work that uses them. The libraries then stay loaded
for the rest of the process.

A release that fails with no work of the algebra pending leaks its
object, never retried. What that object may still point into is leaked
with it: a workspace's memory, or an optimizer info's network. Every
independent release is still attempted. In a method (a
call's descriptor, or a kept network when the cache starts again), the
refusal fails only that method, and alone poisons nothing.

The session's close attempts to destroy the handle, then the stream, only
once it has selected the device and its wait for the stream has succeeded;
otherwise it leaks them, as above. After a release that leaked an object,
it still attempts the handle's destroy. cuTensorNet's reference requires that
destroy to be the last call with the handle
([`cutensornetDestroy`](https://docs.nvidia.com/cuda/cuquantum/latest/cutensornet/api/functions.html#cutensornetdestroy)),
and a leaked object is never called again. The reference does not say
whether the destroy frees the objects leaked with the handle. The
session's close logs a refusal as a warning, as every `Drop` logs a
failed release.

## Numerics

Every tensor holds complex doubles (`CUDA_C_64F`), its first mode fastest,
as [the contract's layout](../../canonical_mps/README.md#the-layout) says, and every call computes in double
precision (`CUTENSORNET_COMPUTE_64F`).

**A gate split** is one `GateSplit`, with cuTensorNet's reduced algorithm,
into $U$ and $V$ allocated at the largest bond $k$ the split may keep.
[`gate_split.rs`](../src/engine/cuda_algebra/gate_split.rs) gives the
algorithm, the tensors' extents and $k$. The SVD's settings, each a
`CUTENSORNET_TENSOR_SVD_…` value of cuTensorNet's SVD configuration:

- `ALGO_GESVD`, cuSOLVER's `gesvd`, chosen in
  [`settings.rs`](../src/engine/cuda_algebra/settings.rs);
- `NORMALIZATION_L2`: the kept singular values are divided by their L2
  norm, as the contract asks;
- `PARTITION_US` or `PARTITION_SV`: they are absorbed into $U$ when the
  center is on the left, into $V$ when it is on the right;
- `CONFIG_DISCARDED_WEIGHT_CUTOFF`, the call's cutoff: the smallest
  singular values whose squares sum to at most that share of all the
  squares are dropped;
- `CONFIG_REL_CUTOFF`,
  $\min\big(\max(2l, 2r)\,\varepsilon,\ \sqrt{s / n}\big)$ for a
  $2l \times 2r$ product $\theta$ whose SVD gives $n$ values, $s$ being
  `ROUNDING_SHARE` ([`settings.rs`](../src/engine/cuda_algebra/settings.rs)):
  the values of the computed spectrum below that share of its largest are
  dropped. $\max(2l, 2r)\,\varepsilon$ is the usual threshold of
  $\theta$'s numerical rank. Values below it are of rounding's size, which
  [the contract](../../canonical_mps/docs/site_algebra.md#the-gate-split)
  lets a split drop at any cutoff, up to a share of the squares the
  conformance kit bounds. The cap $\sqrt{s / n}$ keeps the values this
  setting drops, at most $n - 1$, within $s$ of the computed spectrum's
  squares ([`gate_split.rs`](../src/engine/cuda_algebra/gate_split.rs)).
  It bounds only this setting's drop, not the SVD's own error, nor what
  the cutoff or $k$ drops. Without this setting, a cutoff of 0, which
  drops nothing in cuTensorNet, would keep such values up to $k$, and a
  rank-deficient pair would grow its bond to $k$.

cuTensorNet keeps the fewest values both cutoffs and $k$ allow.

cuTensorNet packs $U$ and $V$ at the kept bond, and reports that bond,
the full extent and the discarded weight $w$. The algebra checks the
report, then returns the bond and the retained fraction $1 - w$. It
accepts:

- a bond between 1 and $k$, and at most the full extent;
- $w$ in $[0, 1)$, or below 0 by at most the tolerance in
  [`settings.rs`](../src/engine/cuda_algebra/settings.rs), read as 0 (a
  retained fraction of exactly 1).

Any other report is `CudaAlgebraError::InvalidNativeResult`. The
tolerance takes in cuTensorNet's rounding: a split that discards nothing
may report $w$ just below 0. The upper end is strict: the split keeps at
least the largest singular value, so a true $w$ is at most $1 - 1/n$ for
$n$ values.

**A move of the center** truncates nothing: it rewrites the state's
representation without changing the state, apart from its rounding. The
site the center leaves, gated first if the call says so, is factored by one
`TensorQR`. Its small factor is contracted into the other site, the new
center. [`qr_move.rs`](../src/engine/cuda_algebra/qr_move.rs) gives the
tensors' extents. The gate and the product with the small factor are pairwise
contractions. Each contraction network is prepared once per shape (its
inputs' extents and the three tensors' mode labels) and kept, up to the
bound of [`settings.rs`](../src/engine/cuda_algebra/settings.rs). Beyond it,
all are released and the cache starts again.

The gates arrive row-major, as the contract gives them. The algebra
reorders each into a descriptor's layout, first mode fastest, before
copying it to the device
([`gate_split.rs`](../src/engine/cuda_algebra/gate_split.rs),
[`qr_move.rs`](../src/engine/cuda_algebra/qr_move.rs)).
