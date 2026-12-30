// Copyright (c) Microsoft Corporation.
// Licensed under the MIT License.

//! The unit tests' global allocator. It exists so that tests can see what
//! the system allocator hides: where host memory starts, and when it is
//! given back. Two kinds of tests need it:
//!
//! - The scratch tests (`scratch/tests.rs`) need host memory that starts
//!   badly aligned. It starts every allocation of alignment 1 (byte
//!   buffers, strings) one byte past a 256-byte boundary, unless it is too
//!   large to shift. That is the worst start for the CUDA algebra's host
//!   workspace (`scratch.rs`): what a host slot lends must begin on a
//!   256-byte boundary, so a buffer starting one byte past one skips 255
//!   bytes: all the bytes the slot holds beyond what it lends. The system
//!   allocator often starts large buffers on a boundary, where a slot
//!   without them would still pass. Under this allocator it never does, so
//!   the scratch tests catch it on every host.
//! - The cleanup tests need to see that host memory a live workspace may
//!   still point into is never deallocated. The fake libraries track only
//!   device memory, so a [`DeallocationWatch`] reports whether the block
//!   holding an address was deallocated, without reading it.
//!
//! It is safe for the whole test binary. Every allocation is still one the
//! system allocator made, aligned at least as its layout asks. Only
//! allocations of alignment 1, whose start no layout constrains, are moved.

use std::alloc::{GlobalAlloc, Layout, System};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

/// Where an allocation of alignment 1 starts in the block holding it: one
/// byte past the block's start, which lies on a [`BOUNDARY`].
const SHIFT: usize = 1;

/// The boundary an allocation of alignment 1 starts [`SHIFT`] bytes past.
pub(super) const BOUNDARY: usize = 256;

/// How many deallocation watches may be live at once, across the tests
/// running in parallel.
const WATCHES: usize = 16;

/// Each watch's address: 0 while the watch is free, [`CLAIMED`] while it
/// is being set up.
static WATCHED: [AtomicUsize; WATCHES] = [const { AtomicUsize::new(0) }; WATCHES];

/// Whether the block holding each watch's address was deallocated.
static DEALLOCATED: [AtomicBool; WATCHES] = [const { AtomicBool::new(false) }; WATCHES];

/// The address of a watch being set up, which no block holds.
const CLAIMED: usize = usize::MAX;

/// Reports whether the block holding an address is deallocated while the
/// watch lives. A block never deallocated cannot be reused, so another
/// test's memory never trips a watch of a block still live.
pub(super) struct DeallocationWatch {
    /// The index in [`WATCHED`] and [`DEALLOCATED`].
    index: usize,
}

impl DeallocationWatch {
    /// Watches the block holding `address`.
    pub(super) fn new(address: usize) -> Self {
        let index = (0..WATCHES)
            .find(|&index| {
                WATCHED[index]
                    .compare_exchange(0, CLAIMED, Ordering::SeqCst, Ordering::SeqCst)
                    .is_ok()
            })
            .expect("a free deallocation watch");
        DEALLOCATED[index].store(false, Ordering::SeqCst);
        WATCHED[index].store(address, Ordering::SeqCst);
        Self { index }
    }

    /// Whether the block holding the address was deallocated since the
    /// watch began.
    pub(super) fn deallocated(&self) -> bool {
        DEALLOCATED[self.index].load(Ordering::SeqCst)
    }
}

impl Drop for DeallocationWatch {
    fn drop(&mut self) {
        WATCHED[self.index].store(0, Ordering::SeqCst);
    }
}

/// Records that the block at `pointer`, of `size` bytes, is deallocated,
/// for each watch whose address it holds.
fn record_deallocation(pointer: *mut u8, size: usize) {
    let start = pointer.addr();
    for (watched, deallocated) in WATCHED.iter().zip(&DEALLOCATED) {
        let address = watched.load(Ordering::SeqCst);
        if address != 0 && address != CLAIMED && (start..start + size).contains(&address) {
            deallocated.store(true, Ordering::SeqCst);
        }
    }
}

struct TestAllocator;

#[global_allocator]
static ALLOCATOR: TestAllocator = TestAllocator;

/// The block that holds an allocation of `layout`, of alignment 1,
/// [`SHIFT`] bytes past its start, or `None` for another alignment or a
/// size too large to shift (beyond `isize::MAX` once rounded to a
/// [`BOUNDARY`]): such a layout is allocated as asked.
fn shifted_block(layout: Layout) -> Option<Layout> {
    if layout.align() != 1 {
        return None;
    }
    let size = layout.size().checked_add(SHIFT)?;
    Layout::from_size_align(size, BOUNDARY).ok()
}

// SAFETY: every pointer returned is either the system allocator's, for the
// layout asked, or `SHIFT` bytes into a block the system allocator made
// `SHIFT` bytes larger, for a layout of alignment 1 only; `dealloc` sees
// the same layout as the allocation (`GlobalAlloc`'s contract) and so
// undoes the same shift. The default `realloc` goes through `alloc` and
// `dealloc`.
unsafe impl GlobalAlloc for TestAllocator {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        match shifted_block(layout) {
            // SAFETY: a valid layout, larger than the caller's.
            Some(block) => past_shift(unsafe { System.alloc(block) }),
            // SAFETY: the caller's layout.
            None => unsafe { System.alloc(layout) },
        }
    }

    unsafe fn alloc_zeroed(&self, layout: Layout) -> *mut u8 {
        match shifted_block(layout) {
            // SAFETY: a valid layout, larger than the caller's.
            Some(block) => past_shift(unsafe { System.alloc_zeroed(block) }),
            // SAFETY: the caller's layout.
            None => unsafe { System.alloc_zeroed(layout) },
        }
    }

    unsafe fn dealloc(&self, pointer: *mut u8, layout: Layout) {
        record_deallocation(pointer, layout.size());
        match shifted_block(layout) {
            // SAFETY: `alloc` returned `pointer` `SHIFT` bytes into a block
            // of this layout.
            Some(block) => unsafe { System.dealloc(pointer.sub(SHIFT), block) },
            // SAFETY: `alloc` returned the system allocator's pointer for
            // this layout.
            None => unsafe { System.dealloc(pointer, layout) },
        }
    }
}

/// The buffer in a shifted block, [`SHIFT`] bytes past its start; a null
/// pointer (no block) stays null.
fn past_shift(block: *mut u8) -> *mut u8 {
    if block.is_null() {
        block
    } else {
        block.wrapping_add(SHIFT)
    }
}
