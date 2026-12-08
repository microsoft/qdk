// Copyright (c) Microsoft Corporation.
// Licensed under the MIT License.

//! A fork the memory cannot hold fails with an error, never by aborting:
//! each allocation of the fork is denied in turn, alone and inside a
//! sample. The chain's own lists fail with
//! [`CanonicalMpsError::OutOfMemory`], a site tensor's copy with the CPU
//! algebra's [`CpuAlgebraError::OutOfMemory`], each naming the bytes
//! denied.
//!
//! It exists so that the fallible reservations are checked where they
//! fail. No input makes a small allocation fail, so without it a copy
//! made infallible again (a `clone`, a `to_vec`, a `collect`) would pass
//! every other test, and a fork whose allocation fails would abort the
//! process instead of failing.
//!
//! The case that needs it: a simulator that forks a large state, or
//! samples it, when memory is nearly full gets an error it can handle
//! (fewer shots, another engine), not an aborted program.
//!
//! The rest of the file: [`ghz_on_three_sites`], the state forked;
//! [`DenyingAllocator`], the system's allocator that counts or denies the
//! allocations of the thread that asks it to, and [`counting_allocations`]
//! and [`denying_allocation`], which run a call under it.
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

use canonical_mps::{
    CanonicalMpsError, CanonicalMpsState, CpuAlgebra, CpuAlgebraError, CpuMpsEngine,
};
use num_complex::Complex64;
use tensornet::{MpsEngine, MpsEngineError, MpsShape};

/// A fork of the GHZ state on three sites fails with the bytes it could
/// not hold, whichever of its allocations fails: the chain's list of
/// sites, a site tensor's copy, the sites' pending gates, or the
/// capacity's bonds. Either failure is no refusal.
///
/// The test counts the allocations of an unfailed fork, then denies each
/// in turn. It assumes nothing about their number or kind, only that the
/// same call makes them again.
#[test]
fn every_failed_allocation_of_a_fork_is_out_of_memory() {
    let engine = CpuMpsEngine::new(CpuAlgebra);
    let state = ghz_on_three_sites(&engine);
    let (fork, allocations) = counting_allocations(|| engine.fork(&state));
    assert!(fork.is_ok(), "the unfailed fork fits in memory");
    assert!(allocations > 0, "the unfailed fork allocates");
    for denied in 0..allocations {
        let (fork, denied_bytes) = denying_allocation(denied, || engine.fork(&state));
        let context = format!("allocation {denied} of {allocations} denied");
        let bytes = denied_bytes.unwrap_or_else(|| panic!("{context}: it is made"));
        let Err(error) = fork else {
            panic!("{context}: the fork succeeded");
        };
        assert_eq!(bytes_not_held(&error), Some(bytes), "{context}: {error}");
        assert_eq!(error.refusal(), None, "{context}: {error}");
    }
}

/// A sample of two sites of the GHZ state, four shots from seed 7, fails
/// rather than aborts when an allocation before or in its first fork
/// fails. Its sampler's own allocations, before the fork, fail with
/// `TooManyValues { shots: 4, sites: 2 }`, and the fork's with the bytes
/// it could not hold, as [`every_failed_allocation_of_a_fork_is_out_of_memory`]
/// says.
///
/// The fork, made for the second site's conditional probability, copies
/// the state as a fork of it does alone, so it makes as many
/// allocations. The test denies the sample's allocations in turn, until
/// it has denied that many of the fork's. The projection on the fork
/// comes next, and its allocations abort, as `sample`'s doc says.
#[test]
fn a_sample_whose_first_fork_cannot_be_held_fails() {
    let engine = CpuMpsEngine::new(CpuAlgebra);
    let state = ghz_on_three_sites(&engine);
    let sample = || engine.sample(&state, &[0, 1], 4, 7);
    let (unfailed, _) = counting_allocations(sample);
    unfailed.expect("the unfailed sample fits in memory");
    let (_, fork_allocations) = counting_allocations(|| engine.fork(&state));
    let mut forks_denied = 0;
    let mut denied = 0;
    while forks_denied < fork_allocations {
        let (outcome, denied_bytes) = denying_allocation(denied, sample);
        let context = format!("allocation {denied} denied");
        let bytes = denied_bytes.unwrap_or_else(|| panic!("{context}: it is made"));
        let error = outcome.expect_err(&context);
        if let Some(named) = bytes_not_held(&error) {
            assert_eq!(named, bytes, "{context}: the bytes named");
            forks_denied += 1;
        } else {
            assert_eq!(forks_denied, 0, "{context}: after the fork's: {error}");
            assert_eq!(
                error,
                CanonicalMpsError::TooManyValues { shots: 4, sites: 2 },
                "{context}"
            );
        }
        assert_eq!(error.refusal(), None, "{context}: {error}");
        denied += 1;
    }
}

/// (|000⟩ + |111⟩)/√2, its gates applied and its centre on site 0, so that
/// a read of site 0 moves nothing, and a fork applies no window.
fn ghz_on_three_sites(engine: &CpuMpsEngine) -> CanonicalMpsState<CpuAlgebra> {
    let c = |re: f64| Complex64::new(re, 0.0);
    let h = std::f64::consts::FRAC_1_SQRT_2;
    let hadamard = [c(h), c(h), c(h), c(-h)];
    let mut cx = [c(0.0); 16];
    for (row, col) in [(0, 0), (1, 1), (2, 3), (3, 2)] {
        cx[4 * row + col] = c(1.0);
    }
    let capacity = MpsShape::qubit_chain(3, 2).expect("three sites");
    let mut state = engine.prepare(&capacity).expect("a chain of qubits");
    engine
        .apply(&mut state, &[0], &hadamard)
        .expect("a one-site gate");
    engine.apply(&mut state, &[0, 1], &cx).expect("neighbours");
    engine.apply(&mut state, &[1, 2], &cx).expect("neighbours");
    engine
        .probability_of_one(&state, 0)
        .expect("a read that applies the gates and moves the centre");
    state
}

/// The bytes a failure for memory names: the chain's own reservation, or
/// the CPU algebra's copy of a site tensor. `None` for any other error.
fn bytes_not_held(error: &CanonicalMpsError<CpuAlgebraError>) -> Option<usize> {
    match *error {
        CanonicalMpsError::OutOfMemory { bytes }
        | CanonicalMpsError::Algebra(CpuAlgebraError::OutOfMemory { bytes }) => Some(bytes),
        _ => None,
    }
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
