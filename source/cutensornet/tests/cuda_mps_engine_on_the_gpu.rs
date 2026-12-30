// Copyright (c) Microsoft Corporation.
// Licensed under the MIT License.

//! The CUDA algebra and the CUDA MPS engine on a GPU: the algebra meets
//! `SiteAlgebra`'s contract (`canonical_mps`'s conformance kit) and keeps a
//! pair's rank at a cutoff of 0, a very tall pair's included, and the
//! engine runs `canonical_mps`'s circuits against the exact reference, and
//! a capped circuit whose reads agree with the engine on the CPU.
//!
//! It needs a CUDA device, the CUDA Runtime 12.9 and cuTensorNet 2.13, so
//! it is ignored in CI. Run it with `--ignored` on such a host. The algebra
//! opens on the real libraries only on Linux on x86-64, the platform they
//! were audited on.

#![cfg(all(target_os = "linux", target_arch = "x86_64"))]

use canonical_mps::{
    CanonicalMpsState, CpuAlgebra, CpuMpsEngine, engine_conformance,
    site_algebra::{CenterSide, GateSplitCall, SiteAlgebra, conformance},
};
use num_complex::Complex64;
use qdk_cutensornet::{CudaAlgebra, CudaMpsEngine, discover};
use tensornet::{MpsEngine, MpsShape};

fn algebra() -> CudaAlgebra {
    let availability = discover().expect("the audited libraries are installed");
    CudaAlgebra::new(&availability).expect("an algebra opens on device 0")
}

/// The engine at a cutoff of 0, as the capped circuit compares it with the
/// CPU engine.
fn engine() -> CudaMpsEngine {
    CudaMpsEngine::new(algebra()).with_cutoff(0.0)
}

/// `canonical_mps`'s conformance kit passes on cuTensorNet's gate splits
/// and QRs.
#[test]
#[ignore = "requires a CUDA device, the CUDA Runtime 12.9 and cuTensorNet 2.13"]
fn the_cuda_algebra_conforms() {
    let failures = conformance::check(&algebra());
    assert!(failures.is_empty(), "{failures:#?}");
}

/// A long circuit, untruncated, reads as the exact reference does
/// (`canonical_mps::engine_conformance`).
#[test]
#[ignore = "requires a CUDA device, the CUDA Runtime 12.9 and cuTensorNet 2.13"]
fn an_untruncated_circuit_agrees_with_the_exact_reference() {
    engine_conformance::assert_untruncated_circuit_agrees_with_exact_reference(algebra());
}

/// A truncating circuit stays within its truncation bound of the exact
/// reference (`canonical_mps::engine_conformance`).
#[test]
#[ignore = "requires a CUDA device, the CUDA Runtime 12.9 and cuTensorNet 2.13"]
fn a_truncated_circuit_stays_within_its_truncation_bound() {
    engine_conformance::assert_truncated_circuit_stays_within_its_truncation_bound(algebra());
}

/// cuTensorNet's SVD gives values of rounding's size where `θ`'s exact
/// ones are zero, and a cutoff of 0 drops none of them. The algebra asks
/// it to drop values below `θ`'s numerical-rank threshold too, so a split
/// at a cutoff of 0 keeps `θ`'s rank, not the most it may keep, and drops
/// no more than the contract's rounding allowance (1e-20 of the squares,
/// `canonical_mps`'s conformance kit's). The rows are normalized pairs
/// `[l, m, 2]` under the identity gate, whose `θ` has known singular values
/// ([`pair_of_spectrum`]):
/// - rank-deficient, at `l` = 2, below the most the split may keep (4):
///   `[1]` (rank 1) and `[0.8, 0.6]` (rank 2);
/// - very tall, at `l` = 2¹⁸: `[1, t, t, t]`, `t` = 3·2⁻³⁵, of rank 4.
///   `max(2l, 2r)·ε` is 2⁻³³ there, so without the threshold's cap the
///   split would keep 1 value and lose `3t²` ≈ 2.3e-20 of the squares,
///   above the allowance; the cap keeps all 4.
///
/// The loss is read from the known spectrum and the bond kept, since
/// `1 - retained_fraction` cannot resolve a share of 1e-20.
#[test]
#[ignore = "requires a CUDA device, the CUDA Runtime 12.9 and cuTensorNet 2.13"]
fn a_split_at_a_cutoff_of_0_keeps_the_pairs_rank() {
    const ROUNDING_ALLOWANCE: f64 = 1e-20;
    let t = 3.0 * 2.0_f64.powi(-35);
    let algebra = algebra();
    for (left_extent, spectrum) in [
        (2, &[1.0][..]),
        (2, &[0.8, 0.6]),
        (1 << 18, &[1.0, t, t, t]),
    ] {
        let rank = spectrum.len();
        let (a, b) = pair_of_spectrum(left_extent, 2, spectrum);
        let left = algebra.upload(&a).expect("upload");
        let right = algebra.upload(&b).expect("upload");
        let mut identity = [real(0.0); 16];
        for diagonal in [0, 5, 10, 15] {
            identity[diagonal] = real(1.0);
        }
        let split = algebra
            .gate_split(&GateSplitCall {
                left: &left,
                right: &right,
                left_extent,
                bond: rank,
                right_extent: 2,
                gate: identity,
                max_extent: usize::MAX,
                cutoff: 0.0,
                center: CenterSide::Left,
            })
            .expect("the split runs");
        let total: f64 = spectrum.iter().map(|value| value * value).sum();
        let lost: f64 = spectrum[split.bond.min(rank)..]
            .iter()
            .map(|value| value * value)
            .sum();
        assert_eq!(split.bond, rank, "{left_extent}, {spectrum:?}");
        assert!(
            lost <= ROUNDING_ALLOWANCE * total,
            "{left_extent}, {spectrum:?}: lost {lost:e}"
        );
    }
}

/// A pseudo-random circuit on 6 sites at a bond of 3, which truncates at
/// most splits, with projections on the way, reads as on the engine on
/// the CPU: every P(One), and the retained weight, agree within `1e-9`.
/// The cap drops the same values in both, those beyond the bond of 3;
/// each engine also drops its own values of rounding's size. The
/// truncating circuit above checks its truncation bound; this one checks
/// that the capped circuit reads on the GPU as on the CPU.
#[test]
#[ignore = "requires a CUDA device, the CUDA Runtime 12.9 and cuTensorNet 2.13"]
fn a_capped_circuit_reads_as_on_the_cpu_engine() {
    let sites = 6;
    let engine = engine();
    let cpu = CpuMpsEngine::new(CpuAlgebra).with_cutoff(0.0);
    let chain = MpsShape::qubit_chain(sites, 3).expect("a chain of qubits");
    let mut state = engine.prepare(&chain).expect("prepare");
    let mut cpu_state = cpu.prepare(&chain).expect("prepare");
    let mut next = xorshift(0x2545_F491_4F6C_DD1D);
    let agree = |state: &CanonicalMpsState<CudaAlgebra>,
                 cpu_state: &CanonicalMpsState<CpuAlgebra>| {
        for site in 0..sites {
            let p = engine.probability_of_one(state, site).expect("P(One)");
            let q = cpu.probability_of_one(cpu_state, site).expect("P(One)");
            assert!((p - q).abs() < 1e-9, "site {site}: {p} vs {q}");
        }
        let w = engine.retained_weight(state).expect("weight");
        let v = cpu.retained_weight(cpu_state).expect("weight");
        assert!((w - v).abs() < 1e-9, "retained weight: {w} vs {v}");
    };
    for step in 0..40 {
        let x = f64::from(u32::try_from(step).expect("small"));
        let a = next(sites);
        let b = (a + 1 + next(sites - 1)) % sites;
        let gate = if step % 4 == 0 {
            cnot()
        } else {
            entangler(0.4 + 0.07 * x)
        };
        let turn = ry(0.3 + 0.02 * x);
        for (on, gate) in [(&[a, b][..], &gate), (&[b], &turn)] {
            engine.apply(&mut state, on, gate).expect("apply");
            cpu.apply(&mut cpu_state, on, gate).expect("apply");
        }
        if step % 10 == 9 {
            agree(&state, &cpu_state);
            let site = next(sites);
            let one = cpu.probability_of_one(&cpu_state, site).expect("P(One)") > 0.5;
            engine.project(&mut state, site, one).expect("project");
            cpu.project(&mut cpu_state, site, one).expect("project");
        }
    }
    agree(&state, &cpu_state);
    let weight = cpu.retained_weight(&cpu_state).expect("weight");
    assert!(
        weight < 1.0 - 1e-6,
        "precondition: the cap truncates ({weight})"
    );
}

fn real(re: f64) -> Complex64 {
    Complex64::new(re, 0.0)
}

/// A pair `[left, 2, bond]` and `[bond, 2, right]`, `bond` the
/// spectrum's length (at most `2·left` and `2·right`), whose product `θ`
/// has `spectrum` for its singular values. Read as a `2·left × bond`
/// matrix, A's columns are the first `bond` unit vectors; read as a
/// `bond × 2·right` matrix, B holds the spectrum on its diagonal. A
/// spectrum whose squares sum to 1 makes a normalized state.
fn pair_of_spectrum(
    left: usize,
    right: usize,
    spectrum: &[f64],
) -> (Vec<Complex64>, Vec<Complex64>) {
    let bond = spectrum.len();
    let mut site_a = vec![real(0.0); left * 2 * bond];
    let mut site_b = vec![real(0.0); bond * 2 * right];
    for (index, &value) in spectrum.iter().enumerate() {
        site_a[index + 2 * left * index] = real(1.0);
        site_b[index + bond * index] = real(value);
    }
    (site_a, site_b)
}

fn ry(theta: f64) -> Vec<Complex64> {
    let (s, k) = (theta / 2.0).sin_cos();
    vec![real(k), real(-s), real(s), real(k)]
}

fn cnot() -> Vec<Complex64> {
    let mut m = vec![real(0.0); 16];
    for (row, col) in [(0, 0), (1, 1), (2, 3), (3, 2)] {
        m[4 * row + col] = real(1.0);
    }
    m
}

/// A complex entangling gate: a partial iSWAP on |01⟩, |10⟩ and a phase on
/// |11⟩.
fn entangler(theta: f64) -> Vec<Complex64> {
    let mut m = vec![real(0.0); 16];
    let (s, k) = (theta / 2.0).sin_cos();
    m[0] = real(1.0);
    m[4 + 1] = real(k);
    m[4 + 2] = Complex64::new(0.0, -s);
    m[8 + 1] = Complex64::new(0.0, -s);
    m[8 + 2] = real(k);
    m[15] = Complex64::from_polar(1.0, theta);
    m
}

/// A xorshift generator from `seed`: each call gives a number below its
/// argument, the same sequence on every run.
fn xorshift(mut seed: u64) -> impl FnMut(usize) -> usize {
    move |below| {
        seed ^= seed << 13;
        seed ^= seed >> 7;
        seed ^= seed << 17;
        usize::try_from(seed % u64::try_from(below).expect("small")).expect("small")
    }
}
