// Copyright (c) Microsoft Corporation.
// Licensed under the MIT License.

#![cfg(not(target_family = "wasm"))]

allocator::assign_global!();

#[test]
fn global_allocations_use_mimalloc() {
    let allocation = Vec::<u8>::with_capacity(4096);
    assert!(
        unsafe { mimalloc::sys::mi_any_heap_contains(allocation.as_ptr().cast()) },
        "assign_global!() should use mimalloc"
    );
}

#[test]
fn global_allocations_survive_the_allocating_threads_exit() {
    let allocations = std::thread::spawn(|| {
        (0..256_u16)
            .map(|value| vec![value; 4096])
            .collect::<Vec<_>>()
    })
    .join()
    .expect("allocating thread should finish");

    for (value, mut allocation) in (0..256_u16).zip(allocations) {
        assert!(allocation.iter().all(|&element| element == value));
        allocation.resize(8192, value);
        assert!(allocation.iter().all(|&element| element == value));
    }
}
