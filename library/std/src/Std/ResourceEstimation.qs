// Copyright (c) Microsoft Corporation.
// Licensed under the MIT License.



// Functionality needed to instruct the resource estimator to cache estimates of a code fragment
// and reuse these estimates without executing the code fragment repeatedly. This functionality
// is only available when using resource estimator execution target. `BeginCostCaching`
// and `EndCostCaching` are not defined for other execution targets.

/// # Summary
/// Used to specify that there's only one execution variant in `BeginEstimateCaching`
/// function
function SingleVariant() : Int {
    return 0;
}

/// # Summary
/// Informs the resource estimator of the start of the code fragment
/// for which estimates caching can be done. This function
/// is only available when using resource estimator execution target.
///
/// # Input
/// ## name
/// The name of the code fragment. Used to distinguish it from other code fragments.
/// Typically this is the name of the operation for which estimates can be cached.
/// ## variant
/// Specific variant of the execution. Cached estimates can only be reused if the
/// variant for which they were collected and the current variant is the same.
///
/// # Output
/// Returns `true` if the code fragment should run.
/// Returns `false` if the estimator has already included the cached costs and the fragment should be skipped.
///
/// # Remarks
/// The estimator runs the fragment while a `PostSelectZ` result is pending and does not cache
/// fragments that call `PostSelectZ`, including through nested calls.
/// With automatic LRU or LFU memory placement, the estimator must track each qubit access.
/// This function then returns `true` unless the fragment acts only on qubits that it allocates.
/// Running the fragment on every call can increase estimation time.
/// With manual memory placement or no memory placement, the estimator can reuse cached estimates for the same name and variant.
/// These do not depend on the qubits that the fragment acts on and can differ from the estimates of running it, for example in rotation depth.
/// They are reused without sampling fresh measurement outcomes.
/// Without memory placement, a cache hit adds the fragment's peak temporary qubit requirement to the number of qubits
/// live at that call when determining the overall peak. This assumes the same temporary requirement on each call.
/// Use `BeginEstimateCachingWithArguments` for a fragment that acts on other qubits than those it allocates.
/// Inside such a fragment, this function returns `true` and the code is estimated as part of that fragment.
function BeginEstimateCaching(name : String, variant : Int) : Bool {
    body intrinsic;
}

/// # Summary
/// Same as `BeginEstimateCaching`, for a code fragment that acts on `arguments`.
/// With automatic LRU or LFU memory placement or no memory placement, the estimator
/// skips the fragment by applying the gates of an earlier run to `arguments`, which
/// gives the same estimates as running the fragment.
///
/// # Description
/// If the code fragment measures at most one qubit itself, outside of nested cached
/// code fragments, the estimator reuses a run with the same measurement result and
/// runs the fragment again if there is none. A code fragment that measures more than
/// one qubit itself is run on every call.
///
/// # Input
/// ## name
/// The name of the code fragment.
/// ## variant
/// Specific variant of the execution.
/// ## table
/// Data that the code fragment looks up with `Std.TableLookup.Select`, or an empty array.
/// The gates of the code fragment must depend on `table` only through its dimensions and
/// through table lookups, which must receive its rows in order, each row once. The
/// estimator then reuses the gates for any table of the same dimensions. Together with
/// `name`, `variant` and the measurement results obtained in the code fragment, the
/// dimensions must determine which other gates the code fragment applies to which of
/// the `arguments` and of the qubits it allocates.
/// ## arguments
/// Distinct qubits. The code fragment must not act on other qubits, except for qubits
/// that it allocates.
///
/// # Remarks
/// With manual memory placement, `table` and `arguments` are not taken into account.
///
/// # Output
/// Returns `true` if the code fragment should run.
/// Returns `false` if the estimator has already included its costs and the fragment should be skipped.
function BeginEstimateCachingWithArguments(name : String, variant : Int, table : Bool[][], arguments : Qubit[]) : Bool {
    // Passed separately, so that the result only depends on `name` and `variant`.
    EstimateCachingArgumentsInternal(table, arguments, false);
    BeginEstimateCaching(name, variant)
}

/// # Summary
/// Same as `BeginEstimateCachingWithArguments`, but the estimator also skips a code
/// fragment that measures more than one qubit itself. The estimates are then approximate.
///
/// # Description
/// The estimator skips such a code fragment by applying the gates of one earlier run,
/// including those that the measurement results of that run selected, also in cached
/// code fragments nested in it. It does not count the gates that other measurement
/// results would select. If measurement results only select Clifford gates on
/// `arguments` and on qubits that the code fragment has allocated, the gate, measurement
/// and qubit counts are those of running the fragment, whereas rotation depth and
/// memory transfers are those of the reused run.
///
/// The logical counts report the number of code fragments skipped in this way as
/// `approximateReplayCount`.
///
/// # Input
/// ## name
/// The name of the code fragment.
/// ## variant
/// Specific variant of the execution.
/// ## table
/// Same as for `BeginEstimateCachingWithArguments`.
/// ## arguments
/// Same as for `BeginEstimateCachingWithArguments`.
///
/// # Remarks
/// With manual memory placement, `table` and `arguments` are not taken into account.
///
/// # Output
/// Returns `true` if the code fragment should run.
/// Returns `false` if the estimator has already included its costs and the fragment should be skipped.
function BeginApproximateEstimateCachingWithArguments(name : String, variant : Int, table : Bool[][], arguments : Qubit[]) : Bool {
    EstimateCachingArgumentsInternal(table, arguments, true);
    BeginEstimateCaching(name, variant)
}

internal function EstimateCachingArgumentsInternal(table : Bool[][], arguments : Qubit[], approximate : Bool) : Unit {
    body intrinsic;
}

// Tells the estimator that the gates just applied are X on the qubits of `target` that
// `row` selects, controlled on `control`, and that `row` is the next row of the table of
// the code fragment.
internal function EstimateCachingWriteInternal(control : Qubit, row : Bool[], target : Qubit[]) : Unit {
    body intrinsic;
}

/// # Summary
/// Instructs the resource estimator to stop estimates caching
/// because the code fragment in consideration is over. This function
/// is only available when using resource estimator execution target.
function EndEstimateCaching() : Unit {
    body intrinsic;
}

// Functionality needed to account for the resource estimates of an operation
// that is not implemented. Estimates that are obtained separately and passed to the
// `AccountForEstimates` become incorporated into the overall program estimates.
// This functionality is only available when using resource estimator execution target.
// `AccountForEstimates' is not defined for other execution targets.

/// # Summary
/// Returns a tuple that can be passed to the `AccountForEstimates` operation
/// to specify that the number of auxiliary qubits is equal to the `amount`.
function AuxQubitCount(amount : Int) : (Int, Int) {
    return (0, amount);
}

/// # Summary
/// Returns a tuple that can be passed to the `AccountForEstimates` operation
/// to specify that the number of the T gates is equal to the `amount`.
function TCount(amount : Int) : (Int, Int) {
    return (1, amount);
}

/// # Summary
/// Returns a tuple that can be passed to the `AccountForEstimates` operation
/// to specify that the number of rotations is equal to the `amount`.
function RotationCount(amount : Int) : (Int, Int) {
    return (2, amount);
}

/// # Summary
/// Returns a tuple that can be passed to the `AccountForEstimates` operation
/// to specify that the rotation depth is equal to the `amount`.
function RotationDepth(amount : Int) : (Int, Int) {
    return (3, amount);
}

/// # Summary
/// Returns a tuple that can be passed to the `AccountForEstimates` operation
/// to specify that the number of the CCZ gates is equal to the `amount`.
function CczCount(amount : Int) : (Int, Int) {
    return (4, amount);
}

/// # Summary
/// Returns a tuple that can be passed to the `AccountForEstimates` operation
/// to specify that the number Measurements is equal to the `amount`.
function MeasurementCount(amount : Int) : (Int, Int) {
    return (5, amount);
}

/// # Summary
/// Pass the value returned by the function to the `AccountForEstimates` operation
/// to indicate Parallel Synthesis Sequential Pauli Computation (PSSPC) layout.
/// See https://arxiv.org/pdf/2211.07629.pdf for details.
function PSSPCLayout() : Int {
    return 1;
}

/// # Summary
/// Account for the resource estimates of an unimplemented operation,
/// which were obtained separately. This operation is only available
/// when using resource estimator execution target.
/// # Input
/// ## cost
/// Array of tuples containing resource estimates of the operation. For example,
/// if the operation uses three T gates, pass the tuple returned by TCount(3)
/// as one of the array elements.
/// ## layout
/// Provides the layout scheme that is used to convert logical resource estimates
/// to physical resource estimates. Only PSSPCLayout() is supported at this time.
/// ## arguments
/// Operation takes these qubits as its arguments.
operation AccountForEstimates(estimates : (Int, Int)[], layout : Int, arguments : Qubit[]) : Unit is Adj {
    body ... {
        AccountForEstimatesInternal(estimates, layout, arguments);
    }
    adjoint self;
}

internal operation AccountForEstimatesInternal(estimates : (Int, Int)[], layout : Int, arguments : Qubit[]) : Unit {
    body intrinsic;
}

/// # Summary
/// Instructs the resource estimator to assume that the resources from the
/// call of this operation until a call to `EndRepeatEstimates` are
/// accounted for `count` times, without the need to execute the code that many
/// times. Calls to `BeginRepeatEstimates` and `EndRepeatEstimates` can be nested.
/// A helper operation `RepeatEstimates` allows to call the two functions in a
/// `within` block.
///
/// Native traces reuse the sampled body, including measurement-dependent gates.
/// For a fixed allocation and release pattern, tracing advances the temporary
/// qubit IDs across repetitions and subsequent allocations. A repeated body
/// must leave the same qubits live at its boundaries. Native tracing rejects
/// relabeling and postselection in repeated bodies, including nested ones.
/// Changing temporary IDs cannot be combined with manual transfers.
/// Automatic placement of changing IDs requires LRU.
///
/// With automatic LRU placement, the logical counter assumes that each
/// repetition accesses the same qubit IDs in the same order. Allocating
/// temporary qubits can change those IDs between iterations.
/// With automatic LFU placement, it multiplies the first iteration's transfers,
/// which may differ from explicit execution.
///
/// # Input
/// ## count
/// Assumed number of repetitions, factor to multiply the cost with
operation BeginRepeatEstimates(count : Int) : Unit {
    body ... {
        BeginRepeatEstimatesInternal(count);
    }
    adjoint self;
}

internal operation BeginRepeatEstimatesInternal(count : Int) : Unit {
    body intrinsic;
}

/// # Summary
/// Companion operation to `BeginRepeatEstimates`.
operation EndRepeatEstimates() : Unit {
    body ... {
        EndRepeatEstimatesInternal();
    }
    adjoint self;
}

internal operation EndRepeatEstimatesInternal() : Unit {
    body intrinsic;
}

/// # Summary
/// Instructs the resource estimator to assume that the resources from the
/// call of this operation until a call to `Adjoint RepeatEstimates` are
/// accounted for `count` times, without the need to execute the code that many
/// times.
/// See `BeginRepeatEstimates` for the assumptions about automatic memory placement.
///
/// # Input
/// ## count
/// Assumed number of repetitions, factor to multiply the cost with
operation RepeatEstimates(count : Int) : Unit is Adj {
    body ... {
        BeginRepeatEstimates(count);
    }
    adjoint ... {
        EndRepeatEstimates();
    }
}

/// # Summary
/// Instructs the resource estimator to assume a memory/compute architecture,
/// in which computation can only happen on compute qubits.  The estimator will
/// automatically move qubits from and back into the memory such that never
/// more than `computeCapacity` qubits are used to compute at any time.
///
/// When using "Manual" strategy:
/// - Qubits must be moved between memory and compute using
///   [Std.Memory.Load](xref:Qdk.Std.Memory.Load) and
///   [Std.Memory.Store](xref:Qdk.Std.Memory.Store).
/// - All qubits are initially allocated as Compute qubits.
/// - Capacity is ignored.
/// - Applying a gate to or measuring a memory qubit will result in a runtime error.
///
/// # Input
/// ## computeCapacity
/// The maximum number of compute qubits which can be used to perform
/// operations.
/// ## strategy
/// The strategy applied when evicting qubits from the compute qubits in case
/// of maximum capacity: 0 = LRU (least recently used), 1 = LFU (least
/// frequently used), 2 = Manual.
operation EnableMemoryComputeArchitecture(computeCapacity : Int, strategy : Int) : Unit {
    body intrinsic;
}

/// # Summary
/// The LRU (least recently used) strategy that can be used as input to
/// `EnableMemoryComputeArchitecture`.
function LeastRecentlyUsed() : Int {
    return 0;
}

/// # Summary
/// The LFU (least frequently used) strategy that can be used as input to
/// `EnableMemoryComputeArchitecture`.
function LeastFrequentlyUsed() : Int {
    return 1;
}

/// # Summary
/// Enables manual memory/compute mode for resource estimation.
///
/// This is a convenience wrapper over
/// `EnableMemoryComputeArchitecture(0, 2)` where strategy `2` is Manual.
/// In this mode, users explicitly move qubits between memory and compute
/// with [Std.Memory.Load](xref:Qdk.Std.Memory.Load) and
/// [Std.Memory.Store](xref:Qdk.Std.Memory.Store). Call this operation if you
/// want `Load`/`Store` annotations to affect reported resource estimates.
operation EnableManualMemoryComputeArchitecture() : Unit {
    EnableMemoryComputeArchitecture(0, 2);
}

/// # Summary
/// Returns `true` when running on the resource estimator target; otherwise `false`.
function IsResourceEstimating() : Bool {
    body intrinsic;
}

export
    SingleVariant,
    BeginEstimateCaching,
    BeginEstimateCachingWithArguments,
    BeginApproximateEstimateCachingWithArguments,
    EndEstimateCaching,
    AuxQubitCount,
    TCount,
    RotationCount,
    RotationDepth,
    CczCount,
    MeasurementCount,
    PSSPCLayout,
    AccountForEstimates,
    BeginRepeatEstimates,
    EndRepeatEstimates,
    RepeatEstimates,
    EnableMemoryComputeArchitecture,
    EnableManualMemoryComputeArchitecture,
    LeastRecentlyUsed,
    LeastFrequentlyUsed,
    IsResourceEstimating;
