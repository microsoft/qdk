# The design of `tensornet`

Why the crate is shaped as it is. Each rule is stated in the rustdoc of the
item that keeps it, which this page cites; the [README](../README.md) gives an
overview.

## The shape of a chain

A chain of $n$ sites has a physical dimension $d_k$ at each site (the extent
of the site's own axis, drawn vertically) and a bond $\chi_k$ between sites
$k$ and $k+1$ (drawn horizontally). Under each site is the order in which
`MpsShape::new` lists its extents:

$$
\begin{array}{ccccccc}
\text{site } 0 & \overset{\chi_0}{\text{———}} & \text{site } 1 & \overset{\chi_1}{\text{———}} & \cdots & \overset{\chi_{n-2}}{\text{———}} & \text{site } n-1 \\
\big\vert & & \big\vert & & & & \big\vert \\
d_0 & & d_1 & & & & d_{n-1} \\[1ex]
[d_0, \chi_0] & & [\chi_0, d_1, \chi_1] & & & & [\chi_{n-2}, d_{n-1}] \\
\text{rank } 2 & & \text{rank } 3 & & & & \text{rank } 2
\end{array}
$$

A lone site is $[d_0]$, of rank 1.

A chain that holds a state $\lvert\psi\rangle$ exactly needs, at cut $k$, a
bond of at least the Schmidt rank there,

$$\chi_k^{\text{exact}} = \operatorname{rank}\Psi^{(k)}, \qquad \Psi^{(k)}_{(b_0 \ldots b_k),\,(b_{k+1} \ldots b_{n-1})} = \psi_{b_0 \ldots b_{n-1}},$$

where $\psi_{b_0 \ldots b_{n-1}} = \langle b_0 \ldots b_{n-1} \vert \psi \rangle$
are the state's amplitudes, one index per site. That rank is at most the
dimension of the smaller side,
$\min\big(\prod_{j \le k} d_j,\ \prod_{j > k} d_j\big)$.
`MpsShape::qubit_chain` caps each bond by that bound, so a capacity asks for
no more than any state needs, and a capacity at the bound never forces a
truncation, though an engine's cutoff may still drop Schmidt values.
`MpsShape::new` accepts a larger bond all the same, because a shape is a
description of a chain, which need not be minimal.

### Capacity and realized chain

A method that runs an MPS uses `MpsShape` twice per state, before and after
the engine does its work:

```mermaid
flowchart LR
  req["the method's max bond dimension χ"] --> cap["capacity: MpsShape::qubit_chain"]
  cap -- "prepare" --> engine["engine: applies gates, truncates"]
  engine -- "shape" --> realized["realized chain"]
  realized -- "fits_within(capacity)" --> fit["the engine kept its bound"]
  realized -- "largest_bond_dimension" --> cost["the bond reached, for the cost"]
```

- **Before:** the capacity is what the method asks for. An engine that
  allocates up front sizes its site buffers from `element_counts`, plus the
  transit bonds its routing needs, which the capacity does not bound.
- **After:** the realized chain is what `MpsEngine::shape` reports: the
  bonds the engine holds now, read back as the same type. So one
  comparison, `MpsShape::fits_within`, tells an engine that kept its bound
  from one that did not, or from a state that outgrew a capacity the
  reference does not truncate to.

## Why a chain is a description of its own

A general tensor network can express a chain's topology (a line of nodes
sharing one index each), but a general network type alone would not enforce
the invariants that make it a matrix product state: the sites form a line,
neighbours agree on the bond between them, and the two ends carry no outer
bond. `MpsShape` enforces them. Conversely, a chain cannot express an
arbitrary topology. So a general network, if described here, is a peer of
`MpsShape`, not its supertype, and neither loses its invariants.

The _sweep_ that builds a chain is a strategy, and stays with the engine
that performs it. The _chain_ is a shape, the one callers reason about: the
bonds an engine holds, which the run pays for, and whether they fit the
capacity asked for.

## Extents, but never strides

A site is a list of extents, and deliberately nothing else. Strides (the
offsets that walk a tensor laid out in a flat buffer) belong to a buffer,
not to a state. `MpsShape` carries no elements, so it has no buffer to lay
out.

Keeping the shape apart from a buffer's layout lets one type describe both
a capacity a caller requests and a shape an engine produced: two values of
one type, related by `fits_within`, not two types that hold the same
numbers.

## Refusals are the contract's, failures the engine's

An engine's error type is its own, because each engine fails in its own ways
(a device error, a limit of its own). A call whose arguments break the
contract is a bug in the caller, and every engine must say the same about
it; otherwise a program that runs on one engine fails differently on
another. So the refusals are the crate's (`Refusal`), made in one place
(`checks`, one function per method that can refuse a call), and an engine's
error holds one and displays as it (`MpsEngineError`). Which refusal a call
with several faults gets is unspecified, so no caller relies on it, except
where [`checks`](../src/engine/checks.rs) states an order: for `apply`,
`sample`, `conditional_probability_of_one` and `expectation`.

A refusal leaves the state unchanged, since the caller may go on. A failure
leaves it unspecified (`MpsEngine` states both), and the caller drops the
state. Asking an engine to undo a failed call halfway would cost every engine.

A state whose ⟨ψ|ψ⟩ is zero or not finite has no normalized form, and every
read of the normalized state refuses it (`MpsEngine` lists them), so
implementers have one rule. A NaN answer would surprise a caller later: a
method compares a uniform draw with P(One), draws Zero against a NaN, and
fails only at its next projection, or never if it only displays the
probability. ITensor stops too: its `expect` on an MPS of zero norm, its
`sample` on one that is not normalized.

An expectation is refused, not returned as an infinity, when its observable's
coefficients are too large for `f64`. Their moduli must sum to a finite
`f64`, which bounds the exact value, so the check needs no state; a plain sum of
terms whose value is 0 can otherwise overflow. Near `f64::MAX`, rounding may
still carry a partial sum past the range, so each engine also checks the
value it computes (`checks::computed_expectation`), and there one order of the
terms or one engine may be refused where another answers.

A conditional read may also refuse a condition whose probability, in the
engine's own state and given the conditions before it, is positive but below
the smallest normal `f64`, or answer it. An engine that conditions step by
step, by projections as the trait's default does, sees each step's
probability only as an `f64`, which may round to 0, so such a refusal may
depend on the order of the conditions. Answering in every order would take
each engine a range wider than `f64`, as the reference's scaled sums give, so
the contract allows the refusal; an engine that must answer computes the read
itself, as the reference does.

Rounding gives a second such refusal. A condition's amplitudes, given the
conditions before it, may be below rounding relative to the state's. An engine
that rewrites the state's representation without changing the state, as moving
an MPS's canonical centre does, may round those amplitudes to zero, and then
refuses the condition. Whether it does may depend on the order of the
conditions. An MPS also loses such amplitudes when a gate's split rounds them
away, so in general keeping them during reads would still not let the engine
answer.

## What every library offers, and what one needs

`MpsEngine` was checked against the MPS libraries a simulation method may
sit on: quimb, ITensor, TeNPy, Qiskit Aer's MPS, cuTensorNet, tensor4all.
What every one offers, in terms they share, belongs in the trait; what one
library needs belongs in its engine. So:

- `MpsEngine::sample` takes any `u64` seed. A library with a narrower range
  (cuTensorNet's sampler takes $1..=2^{31}-1$) has a need of its own: an
  engine on it maps the seed into that range itself.
- `MpsEngine::retained_weight` names the weight, not how it is held. A
  library may keep it as the norm of a state it never renormalizes
  (cuTensorNet), or apart from a state it renormalizes (TeNPy; ITensor when
  asked).
- `MpsEngine::apply`'s layout is the textbook convention, so a method writes
  its gates as printed; cuTensorNet's happens to match.
- `MpsEngine::project` computes the probability it divides by. A library
  that takes it from its caller to save a contraction (cuTensorNet's state
  API) keeps that saving inside its engine, as the method's rustdoc says.
- `MpsEngine::fork` copies the chain where the library can copy a state.
  Where it cannot (cuTensorNet's state API), an engine on that API would
  initialize a new state from the tensors it holds
  (`cutensornetStateInitializeMPS`).

## What the retained weight bounds

`MpsEngine::retained_weight` reports $w$, the product of the fractions of
the squared norm each truncation kept. When each truncation is an orthogonal
projection (a truncated singular value decomposition at a canonical cut),
what $w$ bounds depends on how many truncations there were, with gates only
after them. Write $\psi$ for the exact state,
$\tilde\psi$ for the state the truncations leave before any renormalizing,
whose squared norm is $w$, and $\varepsilon_t$ for the fraction of the
squared norm truncation $t$ discarded, so that
$w = \prod_t (1 - \varepsilon_t)$.

- After one truncation, the fidelity of the normalized state the reads use
  is $F = \vert\langle\psi\vert\tilde\psi\rangle\vert^2 / w = w$, so the
  total variation distance of any readout is at most $\sqrt{1 - w}$.
- After several, $F \approx w$ is an estimate (Zhou, Stoudenmire and
  Waintal, 2020), not a bound;
  $\lVert\psi - \tilde\psi\rVert \le \sum_t \sqrt{\varepsilon_t}$ is.

## The reference's arithmetic

`ExactReference` does its own arithmetic, with no linear-algebra library
beneath it, so it runs wherever the crate builds. The module doc of
`src/engine/reference.rs` states its rules: its reads divide by
$\langle\psi\vert\psi\rangle$, and its sums of squared amplitudes are scaled
when small. A read that did not divide would show the drift the unitarity
tolerance allows as P(One) $> 1$; a plain sum of small squares keeps fewer
bits.

Its bonds count singular values found by the one-sided Jacobi method
(`src/engine/reference/singular_values.rs`). Without it, the bonds would come
from a cheaper decomposition such as elimination, whose pivots are not
singular values, so they would count a wrong rank on ill-conditioned states.

## What is deliberately not here

- **General networks and their contraction.** No indices, networks,
  contraction queries or plans. No simulation method in the QDK contracts a
  general network yet; the types arrive with the first one that does.

- **Reads for a debugger.** The amplitude of a basis state, the reduced
  density matrix of a few sites, and the Schmidt values at a cut (or the
  entanglement entropy they give). No simulation method needs them, so
  the trait leaves them out until a case does, such as a debugger that
  shows a state.

- **A shared algorithm.** `MpsShape` is a description, and `MpsEngine`
  states what an engine answers, not how it builds or truncates a chain.
  Engines differ too widely there for a shared implementation to be
  discovered rather than invented. Sampling is the exception: each engine
  chooses how it samples, and one that draws its values from its
  conditional probabilities may reuse `sampling`.

- **Truncation settings.** Libraries express approximation in incompatible
  ways (a max bond dimension and a discarded weight; an SVD algorithm with
  absolute and relative cutoffs plus a gauge option; none at all). A shared
  abstraction here would be invented rather than discovered, so each engine
  takes its own options. The capacity's bonds are the one bound every engine
  that truncates keeps.

- **Routing options.** An engine that moves sites to bring a gate's sites
  together chooses how; the trait has no parameter for it, and no answer
  shows it.

- **Vendor scalar types.** Extents are ordinary `usize` values, not
  cuTensorNet's `int32_t` and `int64_t`. The narrowing, and the overflow
  check that goes with it, belongs at the boundary with that library, where
  it is a constraint.
