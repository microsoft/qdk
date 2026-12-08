// Copyright (c) Microsoft Corporation.
// Licensed under the MIT License.

//! Calls whose allocation fails fail with the error their contract names,
//! never by aborting: each allocation of the call is denied in turn. A
//! sample of [`sample_by_conditionals`] fails with [`TooManyValues`];
//! every call of the reference gives its unfailed answer or fails for
//! memory ([`ReferenceError::OutOfMemory`], or `TooManyValues` for a
//! sample whose shared sampler's allocation failed), the reference's
//! memory promise, and the calls it says allocate nothing make none; and
//! [`MpsShape::qubit_chain`] fails with [`MpsShapeError::OutOfMemory`].
//!
//! It exists so that the fallible reservations are checked where they
//! fail. No input makes a small allocation fail, so without it a
//! reservation made infallible again (a `push` with no `try_reserve`
//! before it, a `vec!`, a `clone`) would pass every other test, and a
//! call whose allocation fails would abort the process instead of failing.
//!
//! The case that needs it: a caller asking an engine for more shots, or a
//! larger state, than the allocator can give gets an error it can handle
//! (fewer shots, another engine), not an aborted program.
//!
//! The rest of the file: [`DenyingAllocator`], the system's allocator
//! that counts or denies the allocations of the thread that asks it to,
//! and [`counting_allocations`] and [`denying_allocation`], which run a
//! call under it; [`Answer`], any reference call's answer.
//!
//! How Rust shapes it:
//!
//! - `#[global_allocator]`: Rust offers no other way to make an
//!   allocation fail, and a binary has one global allocator. So the test
//!   has a binary of its own, which holds it alone, so that no other test
//!   runs under that allocator; the library and everything it ships use
//!   the system's allocator.
//! - A thread-local [`Mode`]: libtest runs the test on a thread of its
//!   own, beside threads that allocate too (its output). Only the test's
//!   thread counts or denies, so the others' allocations are untouched.
//! - `try_with`: a thread allocates while its thread-locals are torn
//!   down, when they can no longer be read. Such an allocation goes to
//!   the system's allocator, uncounted.

use std::alloc::{GlobalAlloc, Layout, System};
use std::cell::Cell;
use std::ptr;

use num_complex::Complex64;
use tensornet::reference::{ExactReference, ReferenceError, ReferenceState};
use tensornet::sampling::{TooManyValues, sample_by_conditionals};
use tensornet::{MpsEngine, MpsEngineError, MpsShape, MpsShapeError, Pauli, PauliSum, PauliTerm};

/// Sixteen shots of eight sites, each P(One) ½, from seed 7, fail with
/// `TooManyValues { shots: 16, sites: 8 }` whichever allocation fails.
///
/// The sampler keeps the 16 × 8 = 128 values, a shot's 8 earlier values,
/// and a tree of the prefixes drawn. The first shot alone adds 8 nodes to
/// the tree, more than the 4 that a vector of small elements first
/// reserves with today's `std`, so the tree also grows during the draw,
/// after probabilities were asked. The test counts the allocations of an
/// unfailed sample, then denies each in turn. It assumes nothing about
/// their number or kind, only that the same call makes them again.
#[test]
fn every_failed_allocation_of_a_sample_is_too_many_values() {
    let (sample, allocations) = counting_allocations(fair_sample);
    sample.expect("the unfailed sample fits in memory");
    assert!(allocations > 0, "the unfailed sample allocates");
    for denied in 0..allocations {
        let (sample, denied_bytes) = denying_allocation(denied, fair_sample);
        assert!(
            denied_bytes.is_some(),
            "allocation {denied} of {allocations} is made"
        );
        assert_eq!(
            sample,
            Err(TooManyValues {
                shots: 16,
                sites: 8
            }),
            "allocation {denied} of {allocations} denied"
        );
    }
}

/// The sample the test fails: its probability call allocates nothing.
fn fair_sample() -> Result<Vec<bool>, TooManyValues> {
    sample_by_conditionals(&[0, 1, 2, 3, 4, 5, 6, 7], 16, 7, |_, _| Ok(0.5))
}

/// Every call of the reference, whichever of its allocations fails, gives
/// the unfailed call's answer and state, or fails for memory: with
/// [`ReferenceError::OutOfMemory`] naming the bytes of the allocation
/// denied, or, for a sample whose shared sampler's allocation failed, with
/// [`ReferenceError::TooManyValues`]. Either failure is no refusal, and
/// no other call fails with `TooManyValues`. A failed allocation never
/// aborts the process. The calls that the reference's doc says allocate
/// nothing make no allocation.
///
/// The rows, [`reference_calls`], are each public call of the engine,
/// each way it allocates included, with the allocations the doc lists
/// ([`Allocations`]): a two-site gate besides a one-site
/// one; a condition and a sample of 17 sites, more than the repeated-site
/// check compares pairwise, with zero shots (the check's set alone), two
/// shots, and site 0 named twice (whose refusal the pairwise fallback
/// finds too). The states are |0000⟩ + |1111⟩ (normalized), whose every
/// cut has rank 2, so that `shape` sweeps, and |0…0⟩ of 18 sites; each
/// call runs on its own copy, made before any allocation is counted.
#[test]
fn a_reference_call_allocates_and_fails_for_memory_only_as_its_doc_lists() {
    for (call, input, allocates, run) in reference_calls() {
        let mut state = input.clone();
        let (answer, allocations) = counting_allocations(|| run(&mut state));
        if allocates == Allocations::Nothing {
            assert_eq!(allocations, 0, "{call} allocates nothing");
        }
        let unfailed = (answer, state);
        for denied in 0..allocations {
            let mut state = input.clone();
            let (answer, denied_bytes) = denying_allocation(denied, || run(&mut state));
            let bytes = denied_bytes
                .unwrap_or_else(|| panic!("{call}: allocation {denied} of {allocations} is made"));
            let context = format!("{call}, allocation {denied} of {allocations} denied");
            match answer {
                Err(error @ ReferenceError::OutOfMemory { bytes: named }) => {
                    assert_eq!(named, bytes, "{context}: the bytes named");
                    assert_eq!(error.refusal(), None, "{context}: {error}");
                }
                Err(error @ ReferenceError::TooManyValues(_))
                    if allocates == Allocations::Samples =>
                {
                    assert_eq!(error.refusal(), None, "{context}: {error}");
                }
                answer => assert!((answer, state) == unfailed, "{context}"),
            }
        }
    }
}

/// [`MpsShape::qubit_chain`] fails with [`MpsShapeError::OutOfMemory`],
/// naming its sites, whichever of its allocations fails: a site's extents,
/// while it checks them or builds the chain, or the list of sites.
#[test]
fn a_qubit_chain_the_memory_cannot_hold_is_out_of_memory() {
    let chain = || MpsShape::qubit_chain(4, 2);
    let (unfailed, allocations) = counting_allocations(chain);
    unfailed.expect("the unfailed chain fits in memory");
    assert!(allocations > 0, "the chain allocates");
    for denied in 0..allocations {
        let (outcome, denied_bytes) = denying_allocation(denied, chain);
        assert!(denied_bytes.is_some(), "allocation {denied} is made");
        assert_eq!(
            outcome,
            Err(MpsShapeError::OutOfMemory { sites: 4 }),
            "allocation {denied} of {allocations} denied"
        );
    }
}

/// The reference the calls run on.
const ENGINE: ExactReference = ExactReference;

/// Each public call of the reference, named, with the state it runs on
/// and the allocations `ReferenceError::OutOfMemory`'s doc says it makes:
/// those on the cat state, then those on 18 sites.
fn reference_calls() -> Vec<Row> {
    let mut calls = calls_on_the_cat_state();
    calls.extend(calls_on_18_sites());
    calls
}

/// Each public call on the cat state. Its arguments are built here,
/// before any allocation is counted, and moved into its call.
fn calls_on_the_cat_state() -> Vec<Row> {
    let capacity = MpsShape::qubit_chain(4, 2).expect("a chain of 4 qubits");
    let cat = cat_state(&capacity);
    let observable = observable_on_the_cat_state();
    let (x_gate, cx_gate) = (gate(&X), gate(&CX));
    let row = |name, allocations, call: Call| (name, cat.clone(), allocations, call);
    vec![
        row(
            "prepare",
            Allocations::Reserves,
            Box::new(move |_| ENGINE.prepare(&capacity).map(Answer::State)),
        ),
        row(
            "apply, one site",
            Allocations::Nothing,
            Box::new(move |state| ENGINE.apply(state, &[0], &x_gate).map(|()| Answer::Nothing)),
        ),
        row(
            "apply, two sites",
            Allocations::Nothing,
            Box::new(move |state| {
                ENGINE
                    .apply(state, &[2, 1], &cx_gate)
                    .map(|()| Answer::Nothing)
            }),
        ),
        row(
            "probability_of_one",
            Allocations::Nothing,
            Box::new(|state| ENGINE.probability_of_one(state, 1).map(Answer::Number)),
        ),
        row(
            "conditional_probability_of_one",
            Allocations::Nothing,
            Box::new(|state| {
                ENGINE
                    .conditional_probability_of_one(state, 3, &[(0, true), (1, true)])
                    .map(Answer::Number)
            }),
        ),
        row(
            "project",
            Allocations::Nothing,
            Box::new(|state| ENGINE.project(state, 2, true).map(Answer::Number)),
        ),
        row(
            "fork",
            Allocations::Reserves,
            Box::new(|state| ENGINE.fork(state).map(Answer::State)),
        ),
        row(
            "expectation",
            Allocations::Nothing,
            Box::new(move |state| ENGINE.expectation(state, &observable).map(Answer::Complex)),
        ),
        row(
            "shape",
            Allocations::Reserves,
            Box::new(|state| ENGINE.shape(state).map(Answer::Shape)),
        ),
        row(
            "retained_weight",
            Allocations::Nothing,
            Box::new(|state| ENGINE.retained_weight(state).map(Answer::Number)),
        ),
    ]
}

/// The calls on |0…0⟩ of 18 sites: a condition and a sample of 17 sites,
/// more than the repeated-site check compares pairwise. Their lists of
/// sites are arrays, copied into the call without an allocation.
fn calls_on_18_sites() -> Vec<Row> {
    let capacity = MpsShape::qubit_chain(18, 1).expect("a chain of 18 qubits");
    let wide = ENGINE.prepare(&capacity).expect("18 sites fit");
    let all_zero: [(usize, bool); 17] = std::array::from_fn(|site| (site, false));
    let distinct: [usize; 17] = std::array::from_fn(|site| site);
    let repeated: [usize; 18] = std::array::from_fn(|i| i % 17);
    let row = |name, allocations, call: Call| (name, wide.clone(), allocations, call);
    vec![
        row(
            "conditional_probability_of_one, 17 conditions",
            Allocations::Reserves,
            Box::new(move |state| {
                ENGINE
                    .conditional_probability_of_one(state, 17, &all_zero)
                    .map(Answer::Number)
            }),
        ),
        row(
            "sample, 17 sites, zero shots",
            Allocations::Samples,
            Box::new(move |state| ENGINE.sample(state, &distinct, 0, 7).map(Answer::Values)),
        ),
        row(
            "sample, 17 sites, two shots",
            Allocations::Samples,
            Box::new(move |state| ENGINE.sample(state, &distinct, 2, 7).map(Answer::Values)),
        ),
        row(
            "sample, site 0 twice",
            Allocations::Samples,
            Box::new(move |state| ENGINE.sample(state, &repeated, 2, 7).map(Answer::Values)),
        ),
    ]
}

/// |0000⟩ + |1111⟩, normalized, prepared on `capacity`: every cut has
/// rank 2, so that `shape` sweeps.
fn cat_state(capacity: &MpsShape) -> ReferenceState {
    let mut cat = ENGINE.prepare(capacity).expect("4 sites fit");
    ENGINE
        .apply(&mut cat, &[0], &gate(&HADAMARD))
        .expect("a Hadamard is unitary");
    for site in 1..4 {
        ENGINE
            .apply(&mut cat, &[site - 1, site], &gate(&CX))
            .expect("CX is unitary");
    }
    cat
}

/// A sum of Pauli terms spanning the cat state.
fn observable_on_the_cat_state() -> PauliSum {
    let (x, z) = (Pauli::X, Pauli::Z);
    let term = |factors: &[(usize, Pauli)]| {
        PauliTerm::new(Complex64::new(0.5, 0.0), factors.to_vec()).expect("distinct sites")
    };
    PauliSum::new(
        Complex64::new(1.0, 0.0),
        vec![
            term(&[(0, z), (1, z)]),
            term(&[(0, x), (1, x), (2, x), (3, x)]),
        ],
    )
    .expect("finite coefficients")
}

/// A row of the table: the call's name, its state, its allocations and
/// the call.
type Row = (&'static str, ReferenceState, Allocations, Call);

/// The allocations of a reference call, as `ReferenceError::OutOfMemory`'s
/// doc lists them.
#[derive(Clone, Copy, PartialEq)]
enum Allocations {
    /// None at all.
    Nothing,
    /// Reservations whose failure fails the call with `OutOfMemory`, or
    /// that give way to a path that allocates nothing.
    Reserves,
    /// As `Reserves`, and the shared sampler's, whose failure fails the
    /// call with `TooManyValues`.
    Samples,
}

/// A call of the reference on its own copy of a state, its answer
/// wrapped so that every call's compares alike.
type Call = Box<dyn Fn(&mut ReferenceState) -> Result<Answer, ReferenceError>>;

/// The answer of any reference call. Wrapping moves the answer, so it
/// allocates nothing a denial could reach.
#[derive(Debug, PartialEq)]
enum Answer {
    Nothing,
    Number(f64),
    Complex(Complex64),
    State(ReferenceState),
    Values(Vec<bool>),
    Shape(MpsShape),
}

const HADAMARD: [f64; 4] = [
    std::f64::consts::FRAC_1_SQRT_2,
    std::f64::consts::FRAC_1_SQRT_2,
    std::f64::consts::FRAC_1_SQRT_2,
    -std::f64::consts::FRAC_1_SQRT_2,
];
const X: [f64; 4] = [0.0, 1.0, 1.0, 0.0];
/// Controlled by the gate's first site, the most significant bit.
const CX: [f64; 16] = [
    1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 1.0, 0.0,
];

/// A real gate's matrix, row-major.
fn gate(entries: &[f64]) -> Vec<Complex64> {
    entries.iter().map(|&re| Complex64::new(re, 0.0)).collect()
}

/// What the allocator does with an allocation of this thread.
#[derive(Clone, Copy)]
enum Mode {
    /// Passes it to the system's allocator, uncounted.
    Pass,
    /// Passes it on, and counts it: the allocations so far.
    Count(usize),
    /// Passes on this many more, then denies the next and becomes
    /// `Denied`.
    DenyAfter(usize),
    /// Has denied an allocation of this many bytes, and passes the rest
    /// on, uncounted.
    Denied(usize),
}

thread_local! {
    /// What the allocator does with this thread's allocations.
    static MODE: Cell<Mode> = const { Cell::new(Mode::Pass) };
}

/// What `run` returns, and the allocations it made on this thread.
fn counting_allocations<T>(run: impl FnOnce() -> T) -> (T, usize) {
    MODE.with(|mode| mode.set(Mode::Count(0)));
    let output = run();
    match MODE.with(|mode| mode.replace(Mode::Pass)) {
        Mode::Count(count) => (output, count),
        _ => unreachable!("only the allocator changes a count, to a count"),
    }
}

/// What `run` returns when its allocation `denied` (from 0) fails, and
/// the size of that allocation in bytes, or `None` when `run` did not
/// make it.
fn denying_allocation<T>(denied: usize, run: impl FnOnce() -> T) -> (T, Option<usize>) {
    MODE.with(|mode| mode.set(Mode::DenyAfter(denied)));
    let output = run();
    let denied_bytes = match MODE.with(|mode| mode.replace(Mode::Pass)) {
        Mode::Denied(bytes) => Some(bytes),
        _ => None,
    };
    (output, denied_bytes)
}

/// The system's allocator, denying the allocation that this thread's
/// [`Mode`] names.
struct DenyingAllocator;

impl DenyingAllocator {
    /// Whether to deny this allocation, of `bytes`, moving this thread's
    /// [`Mode`] on.
    fn denies(bytes: usize) -> bool {
        MODE.try_with(|mode| match mode.get() {
            Mode::Pass | Mode::Denied(_) => false,
            Mode::Count(count) => {
                mode.set(Mode::Count(count + 1));
                false
            }
            Mode::DenyAfter(0) => {
                mode.set(Mode::Denied(bytes));
                true
            }
            Mode::DenyAfter(left) => {
                mode.set(Mode::DenyAfter(left - 1));
                false
            }
        })
        .unwrap_or(false)
    }
}

// SAFETY: each method either returns null, which `GlobalAlloc` allows for
// a failed allocation, or delegates to `System` with the caller's
// arguments, so it keeps `GlobalAlloc`'s contract as `System` does. A
// denied `realloc` leaves the old block allocated, as a failed `realloc`
// must.
unsafe impl GlobalAlloc for DenyingAllocator {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        if Self::denies(layout.size()) {
            return ptr::null_mut();
        }
        // SAFETY: the caller keeps `alloc`'s contract, which `System`'s shares.
        unsafe { System.alloc(layout) }
    }

    unsafe fn alloc_zeroed(&self, layout: Layout) -> *mut u8 {
        if Self::denies(layout.size()) {
            return ptr::null_mut();
        }
        // SAFETY: as for `alloc`.
        unsafe { System.alloc_zeroed(layout) }
    }

    unsafe fn dealloc(&self, pointer: *mut u8, layout: Layout) {
        // SAFETY: every block was allocated by `System`, since this
        // allocator only denies or delegates.
        unsafe { System.dealloc(pointer, layout) }
    }

    unsafe fn realloc(&self, pointer: *mut u8, layout: Layout, size: usize) -> *mut u8 {
        if Self::denies(size) {
            return ptr::null_mut();
        }
        // SAFETY: as for `dealloc`, and the caller keeps `realloc`'s
        // contract, which `System`'s shares.
        unsafe { System.realloc(pointer, layout, size) }
    }
}

#[global_allocator]
static ALLOCATOR: DenyingAllocator = DenyingAllocator;
