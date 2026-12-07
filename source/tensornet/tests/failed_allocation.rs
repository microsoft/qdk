// Copyright (c) Microsoft Corporation.
// Licensed under the MIT License.

//! Calls whose memory runs out fail with the error their contract names,
//! never by aborting: each allocation of the call is denied in turn. A
//! sample of [`sample_by_conditionals`] fails with [`TooManyValues`]; the
//! reference's sample of more sites than the repeated-site check compares
//! pairwise gives its unfailed result or `TooManyValues`; and the
//! reference's `prepare` and `fork` fail with
//! [`ReferenceError::OutOfMemory`].
//!
//! It exists so that the fallible reservations are checked where they
//! fail. No input makes a small allocation fail, so without it a
//! reservation made infallible again (a `push` with no `try_reserve`
//! before it, a `vec!`, a `clone`) would pass every other test, and a
//! call that outgrows memory would abort the process instead of failing.
//!
//! The case that needs it: a caller asking an engine for more shots, or a
//! larger state, than memory holds gets an error it can handle (fewer
//! shots, another engine), not an aborted program.
//!
//! The rest of the file: [`DenyingAllocator`], the system's allocator
//! that counts or denies the allocations of the thread that asks it to,
//! and [`counting_allocations`] and [`denying_allocation`], which run a
//! call under it.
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

use tensornet::reference::{ExactReference, ReferenceError, ReferenceState};
use tensornet::sampling::{TooManyValues, sample_by_conditionals};
use tensornet::{MpsEngine, MpsShape, Refusal};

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
        let (sample, reached) = denying_allocation(denied, fair_sample);
        assert!(reached, "allocation {denied} of {allocations} is made");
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

/// A reference sample of 17 sites or more, more than the repeated-site
/// check compares pairwise, gives its unfailed result, or
/// [`ReferenceError::TooManyValues`], whichever allocation fails: never
/// an aborted process, and never a repeated site let through. The rows:
///
/// - 17 distinct sites, zero shots: the sampler allocates nothing, so the
///   only allocation is the check's set, and every denial gives the
///   unfailed, empty sample: the check falls back to comparing pairs;
/// - the same, two shots: a denial in the sampler is its `TooManyValues`;
/// - 18 sites naming site 0 twice, two shots: every denial gives the
///   unfailed refusal of site 0, which the fallback finds too.
///
/// The state is |0…0⟩ of 17 sites, prepared before any allocation is
/// counted.
#[test]
fn a_sample_of_many_sites_fails_only_as_too_many_values() {
    let engine = ExactReference::new();
    let capacity = MpsShape::qubit_chain(17, 1).expect("a chain of 17 qubits");
    let state = engine
        .prepare(&capacity)
        .expect("17 sites fit the reference");
    let distinct: Vec<usize> = (0..17).collect();
    let repeated: Vec<usize> = (0..17).chain([0]).collect();
    let rows = [
        ("distinct, zero shots", &distinct, 0, None),
        ("distinct, two shots", &distinct, 2, None),
        (
            "site 0 twice",
            &repeated,
            2,
            Some(Refusal::RepeatedSite { site: 0 }),
        ),
    ];
    for (scenario, sites, shots, refusal) in rows {
        let sample = || engine.sample(&state, sites, shots, 7);
        let (unfailed, allocations) = counting_allocations(sample);
        assert!(allocations > 0, "{scenario}: the sample allocates");
        if let Some(refusal) = refusal {
            assert_eq!(unfailed, Err(refusal.into()), "{scenario}");
        }
        let drawn = matches!(&unfailed, Ok(values) if !values.is_empty());
        for denied in 0..allocations {
            let (outcome, reached) = denying_allocation(denied, sample);
            assert!(reached, "{scenario}: allocation {denied} is made");
            let as_unfailed = outcome == unfailed;
            let too_many = matches!(outcome, Err(ReferenceError::TooManyValues(_)));
            assert!(
                as_unfailed || (drawn && too_many),
                "{scenario}, allocation {denied} of {allocations} denied: {outcome:?}"
            );
        }
    }
}

/// The reference's [`prepare`](MpsEngine::prepare) and
/// [`fork`](MpsEngine::fork) fail with [`ReferenceError::OutOfMemory`],
/// naming the bytes of the reservation that failed, whichever of their
/// allocations fails: a state of 4 sites holds two vectors of 2⁴ parts,
/// 16 × 8 = 128 bytes each.
#[test]
fn a_state_the_memory_cannot_hold_is_out_of_memory() {
    type Call<'a> = Box<dyn Fn() -> Result<ReferenceState, ReferenceError> + 'a>;
    let engine = ExactReference::new();
    let capacity = MpsShape::qubit_chain(4, 1).expect("a chain of 4 qubits");
    let state = engine
        .prepare(&capacity)
        .expect("4 sites fit the reference");
    let calls: [(&str, Call); 2] = [
        ("prepare", Box::new(|| engine.prepare(&capacity))),
        ("fork", Box::new(|| engine.fork(&state))),
    ];
    for (call, run) in calls {
        let (unfailed, allocations) = counting_allocations(&run);
        unfailed.expect("the unfailed call fits in memory");
        assert!(allocations > 0, "{call} allocates");
        for denied in 0..allocations {
            let (outcome, reached) = denying_allocation(denied, &run);
            assert!(reached, "{call}: allocation {denied} is made");
            assert_eq!(
                outcome.err(),
                Some(ReferenceError::OutOfMemory { bytes: 128 }),
                "{call}: allocation {denied} of {allocations} denied"
            );
        }
    }
}

/// What the allocator does with an allocation of this thread.
#[derive(Clone, Copy)]
enum Mode {
    /// Passes it to the system's allocator, uncounted.
    Pass,
    /// Passes it on, and counts it: the allocations so far.
    Count(usize),
    /// Passes on this many more, then denies the next and returns to
    /// `Pass`.
    DenyAfter(usize),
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
/// whether `run` made that allocation.
fn denying_allocation<T>(denied: usize, run: impl FnOnce() -> T) -> (T, bool) {
    MODE.with(|mode| mode.set(Mode::DenyAfter(denied)));
    let output = run();
    let reached = matches!(MODE.with(|mode| mode.replace(Mode::Pass)), Mode::Pass);
    (output, reached)
}

/// The system's allocator, denying the allocation that this thread's
/// [`Mode`] names.
struct DenyingAllocator;

impl DenyingAllocator {
    /// Whether to deny this allocation, moving this thread's [`Mode`] on.
    fn denies() -> bool {
        MODE.try_with(|mode| match mode.get() {
            Mode::Pass => false,
            Mode::Count(count) => {
                mode.set(Mode::Count(count + 1));
                false
            }
            Mode::DenyAfter(0) => {
                mode.set(Mode::Pass);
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
        if Self::denies() {
            return ptr::null_mut();
        }
        // SAFETY: the caller keeps `alloc`'s contract, which `System`'s shares.
        unsafe { System.alloc(layout) }
    }

    unsafe fn alloc_zeroed(&self, layout: Layout) -> *mut u8 {
        if Self::denies() {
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
        if Self::denies() {
            return ptr::null_mut();
        }
        // SAFETY: as for `dealloc`, and the caller keeps `realloc`'s
        // contract, which `System`'s shares.
        unsafe { System.realloc(pointer, layout, size) }
    }
}

#[global_allocator]
static ALLOCATOR: DenyingAllocator = DenyingAllocator;
