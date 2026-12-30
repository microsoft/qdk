// Copyright (c) Microsoft Corporation.
// Licensed under the MIT License.

//! The unit tests' global allocator. It exists so that the cleanup tests
//! can see what the system allocator hides: when host memory is given
//! back. Those tests check that host memory a live workspace may still
//! point into is never deallocated. The fake libraries track only device
//! memory, so a [`DeallocationWatch`] reports whether the block holding an
//! address was deallocated, without reading it. The allocator is the
//! system's, recording each deallocation's address range before passing it
//! on.

use std::alloc::{GlobalAlloc, Layout, System};
use std::sync::atomic::{AtomicUsize, Ordering};

/// How many deallocation watches may be live at once, across the tests
/// running in parallel.
const WATCHES: usize = 16;

/// Each watch's state: [`FREE`], the address it watches, or
/// [`DEALLOCATED`]. One atomic per watch, so a deallocation marks a watch
/// only while it still holds the address that deallocation saw.
static WATCHED: [AtomicUsize; WATCHES] = [const { AtomicUsize::new(FREE) }; WATCHES];

/// A watch no test holds.
const FREE: usize = 0;

/// A watch whose block was deallocated: an address no block holds.
const DEALLOCATED: usize = usize::MAX;

/// Reports whether the block holding an address is deallocated while the
/// watch lives. A block never deallocated cannot be reused, so another
/// test's memory never trips a watch of a block still live.
pub(super) struct DeallocationWatch {
    /// The index in [`WATCHED`].
    index: usize,
}

impl DeallocationWatch {
    /// Watches the block holding `address`, which must be live: a
    /// deallocation already under way when the watch starts may go
    /// unseen.
    pub(super) fn new(address: usize) -> Self {
        assert!(
            address != FREE && address != DEALLOCATED,
            "a block's address"
        );
        let index = (0..WATCHES)
            .find(|&index| {
                WATCHED[index]
                    .compare_exchange(FREE, address, Ordering::SeqCst, Ordering::SeqCst)
                    .is_ok()
            })
            .expect("a free deallocation watch");
        Self { index }
    }

    /// Whether the block holding the address was deallocated since the
    /// watch began.
    pub(super) fn deallocated(&self) -> bool {
        WATCHED[self.index].load(Ordering::SeqCst) == DEALLOCATED
    }
}

impl Drop for DeallocationWatch {
    fn drop(&mut self) {
        WATCHED[self.index].store(FREE, Ordering::SeqCst);
    }
}

/// Records that the block at `pointer`, of `size` bytes, is deallocated,
/// for each watch whose address it holds.
fn record_deallocation(pointer: *mut u8, size: usize) {
    let start = pointer.addr();
    for watched in &WATCHED {
        let address = watched.load(Ordering::SeqCst);
        if address != FREE && address != DEALLOCATED && (start..start + size).contains(&address) {
            // Fails, as it should, if the watch was dropped and reused since
            // the load.
            let _ =
                watched.compare_exchange(address, DEALLOCATED, Ordering::SeqCst, Ordering::SeqCst);
        }
    }
}

struct TestAllocator;

#[global_allocator]
static ALLOCATOR: TestAllocator = TestAllocator;

// SAFETY: every call is the system allocator's, with the caller's layout
// and pointer; `dealloc` only records the address range before it.
unsafe impl GlobalAlloc for TestAllocator {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        // SAFETY: the caller's layout.
        unsafe { System.alloc(layout) }
    }

    unsafe fn alloc_zeroed(&self, layout: Layout) -> *mut u8 {
        // SAFETY: the caller's layout.
        unsafe { System.alloc_zeroed(layout) }
    }

    unsafe fn dealloc(&self, pointer: *mut u8, layout: Layout) {
        record_deallocation(pointer, layout.size());
        // SAFETY: the system allocator returned `pointer` for this layout.
        unsafe { System.dealloc(pointer, layout) }
    }
}
