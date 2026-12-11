# Copyright (c) Microsoft Corporation.
# Licensed under the MIT License.

from __future__ import annotations

import copy
import hashlib
import logging
from dataclasses import dataclass, field
from itertools import combinations_with_replacement
from math import ceil
from pathlib import Path
from typing import Callable, Generator, Iterable, Optional, Sequence

from ..._qre import (
    ISA,
    InstructionFrontier,
    ISARequirements,
    Instruction,
    _binom_ppf,
    _ProvenanceGraph,
)
from ..._instruction import (
    LOGICAL,
    PHYSICAL,
    ISAQuery,
    ISATransform,
    constraint,
)
from ..._architecture import ISAContext
from ...instruction_ids import CNOT, LATTICE_SURGERY, T, MEAS_ZZ
from ..qec import SurfaceCode

logger = logging.getLogger(__name__)


@dataclass(frozen=True)
class RoundBasedFactory(ISATransform):
    """
    A magic state factory that produces T gate instructions using round-based
    distillation pipelines.

    This factory explores combinations of distillation units (such as "15-to-1
    RM prep" and "15-to-1 space efficient") to find optimal configurations that
    minimize time and space while achieving target error rates.  It supports
    both physical-level distillation (when the input T gate is physically
    encoded) and logical-level distillation (using lattice surgery via surface
    codes).

    An explicit source can supply logical T states, for example
    ``RoundBasedFactory.q(source=GSJ24Factory.q())`` distills cultivated states.
    Source ISAs are used as returned; physical T inputs still require a CNOT
    or MEAS_ZZ in the same ISA for physical distillation units.

    In order to account for the success probability of distillation rounds, the
    factory models the pipeline using a failure probability requirement
    (defaulting to 1%) that each round must meet.  The number of distillation
    units per round is adjusted to meet this requirement, which in turn affects
    the overall space requirements.

    Space requirements are calculated using a user-provided function that
    aggregates per-round space (e.g., sum or max).  The ``sum`` function models
    the case in which qubits are not reused across rounds, while the ``max``
    function models the case in which qubits are reused across rounds.

    For the enumeration of logical-level distillation units, the factory relies
    on a user-provided :class:`~qdk.qre.ISAQuery` (defaulting to ``SurfaceCode.q()``) to explore
    different surface code configurations and their corresponding lattice
    surgery instructions.  These need to be provided by the user and cannot
    automatically be derived from the provided implementation ISA, as they can
    only contain a subset of the required instructions.  The user needs to
    ensure that the provided query matches the architecture for which this
    factory is being used.

    Results are cached to disk for efficiency.

    Attributes:
        code_query: ISAQuery
            Query to enumerate QEC codes for logical distillation units.
            Defaults to SurfaceCode.q().
        physical_qubit_calculation: Callable[[Iterable], int]
            Function to calculate total physical qubits from per-round space
            requirements, e.g., sum or max.  Defaults to sum.
        cache_dir: Path
            Directory for caching computed factory configurations. Defaults to
            ~/.cache/re3/round_based.
        use_cache: bool
            Whether to use cached results.  Defaults to True.

    References:

    - Sergei Bravyi, Alexei Kitaev: Universal Quantum Computation with ideal
      Clifford gates and noisy ancillas,
      [arXiv:quant-ph/0403025](https://arxiv.org/abs/quant-ph/0403025)
    - Michael E. Beverland, Prakash Murali, Matthias Troyer, Krysta M. Svore,
      Torsten Hoefler, Vadym Kliuchnikov, Guang Hao Low, Mathias Soeken, Aarthi
      Sundaram, Alexander Vaschillo: Assessing requirements to scale to
      practical quantum advantage,
      [arXiv:2211.07629](https://arxiv.org/pdf/2211.07629)
    """

    code_query: ISAQuery = field(default_factory=lambda: SurfaceCode.q())
    physical_qubit_calculation: Callable[[Iterable], int] = field(default=sum)
    # optional: make cache directory configurable
    cache_dir: Path = field(
        default=Path.home() / ".cache" / "re3" / "round_based", repr=False
    )
    use_cache: bool = field(default=True, repr=False)

    @staticmethod
    def required_isa() -> ISARequirements:
        # NOTE: A T gate is required, but a CNOT is only required to explore
        # physical units.
        return ISARequirements(
            constraint(T),
        )

    @classmethod
    def accepts_isa(cls, impl_isa: ISA) -> bool:
        return super().accepts_isa(impl_isa) or impl_isa.satisfies(
            ISARequirements(constraint(T, encoding=LOGICAL))
        )

    def provided_isa(
        self, impl_isa: ISA, ctx: ISAContext
    ) -> Generator[ISA, None, None]:
        t_gate_error = impl_isa[T].expect_error_rate()

        units: list[_DistillationUnit] = []
        initial_unit = []

        # Physical units?
        if impl_isa[T].encoding == PHYSICAL:
            clifford_gate = impl_isa.get(CNOT) or impl_isa.get(MEAS_ZZ)
            if clifford_gate is None:
                raise ValueError(
                    "CNOT or MEAS_ZZ instruction is required for physical units"
                )

            gate_time = clifford_gate.expect_time()
            clifford_error = clifford_gate.expect_error_rate()
            units.extend(self._physical_units(gate_time, clifford_error))
        else:
            initial_unit.append(
                _DistillationUnit(
                    1,
                    impl_isa[T].expect_time(),
                    impl_isa[T].expect_space(),
                    [1, 0],
                    [0],
                )
            )

        # create a fresh inner context of the given one
        inner_ctx = copy.copy(ctx)
        inner_ctx._provenance = _ProvenanceGraph()
        for code_isa in self.code_query.enumerate(inner_ctx):
            units.extend(self._logical_units(code_isa[LATTICE_SURGERY]))

        # Realized units capture architecture and bound-query dependencies that
        # are absent when the source ISA contains only a logical T instruction.
        cache_path = self._cache_path(impl_isa, units)
        if self.use_cache and cache_path.exists():
            cached_states = InstructionFrontier.load(str(cache_path))
            for state in cached_states:
                yield ctx.make_isa(
                    ctx.add_instruction(state, transform=self, source=[impl_isa[T]])
                )
            return

        optimal_states = InstructionFrontier()

        for r in range(1, 4 - len(initial_unit)):
            for k in combinations_with_replacement(units, r):
                pipeline = _Pipeline.try_create(
                    initial_unit + list(k),
                    t_gate_error,
                    physical_qubit_calculation=self.physical_qubit_calculation,
                )
                if pipeline is not None:
                    state = self._state_from_pipeline(pipeline)
                    optimal_states.insert(state)
            logger.debug(f"Optimal states after {r} rounds: {len(optimal_states)}")

        if self.use_cache:
            optimal_states.dump(str(cache_path))

        for state in optimal_states:
            yield ctx.make_isa(
                ctx.add_instruction(state, transform=self, source=[impl_isa[T]])
            )

    def _physical_units(
        self, gate_time: int, clifford_error: float
    ) -> list[_DistillationUnit]:
        """Return physical distillation units for the given gate parameters."""
        return [
            _DistillationUnit(
                num_input_states=15,
                time=24 * gate_time,
                space=31,
                error_rate_coeffs=[35, 0.0, 0.0, 7.1 * clifford_error],
                failure_probability_coeffs=[15, 356 * clifford_error],
                name="15-to-1 RM prep",
            ),
            _DistillationUnit(
                num_input_states=15,
                time=45 * gate_time,
                space=12,
                error_rate_coeffs=[35, 0.0, 0.0, 7.1 * clifford_error],
                failure_probability_coeffs=[15, 356 * clifford_error],
                name="15-to-1 space efficient",
            ),
        ]

    def _logical_units(
        self, lattice_surgery_instruction: Instruction
    ) -> list[_DistillationUnit]:
        """Return logical distillation units derived from a lattice surgery instruction."""
        logical_cycle_time = lattice_surgery_instruction.expect_time(1)
        logical_error = lattice_surgery_instruction.expect_error_rate(1)

        return [
            _DistillationUnit(
                num_input_states=15,
                time=11 * logical_cycle_time,
                space=lattice_surgery_instruction.expect_space(31),
                error_rate_coeffs=[35, 0.0, 0.0, 7.1 * logical_error],
                failure_probability_coeffs=[15, 356 * logical_error],
                name="15-to-1 RM prep",
            ),
            _DistillationUnit(
                num_input_states=15,
                time=13 * logical_cycle_time,
                space=lattice_surgery_instruction.expect_space(20),
                error_rate_coeffs=[35, 0.0, 0.0, 7.1 * logical_error],
                failure_probability_coeffs=[15, 356 * logical_error],
                name="15-to-1 space efficient",
            ),
        ]

    def _state_from_pipeline(self, pipeline: _Pipeline) -> Instruction:
        """Create a T-gate instruction from a distillation pipeline."""
        return Instruction.fixed_arity(
            T,
            int(LOGICAL),
            1,
            pipeline.time,
            pipeline.space,
            None,
            pipeline.error_rate,
        )

    def _cache_key(self, impl_isa: ISA, units: list[_DistillationUnit]) -> str:
        """Key the pipeline cache by its source and realized distillation units."""
        parts = [
            f"factory={type(self).__qualname__}",
            f"code_query={repr(self.code_query)}",
            f"physical_qubit_calculation={self.physical_qubit_calculation.__name__}",
            f"units={units!r}",
        ]

        # Include full instruction details, sorted by id for determinism
        for instr in sorted(impl_isa, key=lambda i: i.id):
            parts.append(
                f"id={instr.id}|encoding={instr.encoding}|arity={instr.arity}"
                f"|time={instr.time()}|space={instr.space()}"
                f"|error_rate={instr.error_rate()}"
            )

        data = "\n".join(parts).encode("utf-8")
        return hashlib.sha256(data).hexdigest()

    def _cache_path(self, impl_isa: ISA, units: list[_DistillationUnit]) -> Path:
        """Return the cache file path for the given implementation ISA."""
        self.cache_dir.mkdir(parents=True, exist_ok=True)
        return self.cache_dir / f"{self._cache_key(impl_isa, units)}.json"


class _Pipeline:
    """A multi-round distillation pipeline."""

    def __init__(
        self,
        units: Sequence[_DistillationUnit],
        initial_input_error_rate: float,
        *,
        failure_probability_requirement: float = 0.01,
        physical_qubit_calculation: Callable[[Iterable], int] = sum,
    ):
        self.failure_probability_requirement = failure_probability_requirement
        self.rounds: list["_DistillationRound"] = []
        self.output_error_rate: float = initial_input_error_rate
        self.physical_qubit_calculation = physical_qubit_calculation

        self._add_rounds(units)

    @classmethod
    def try_create(
        cls,
        units: Sequence[_DistillationUnit],
        initial_input_error_rate: float,
        *,
        failure_probability_requirement: float = 0.01,
        physical_qubit_calculation: Callable[[Iterable], int] = sum,
    ) -> Optional[_Pipeline]:
        """Create a pipeline if the configuration is feasible.

        Returns:
            Optional[_Pipeline]: The pipeline, or None if the required
                number of units per round is infeasible.
        """
        pipeline = cls(
            units,
            initial_input_error_rate,
            failure_probability_requirement=failure_probability_requirement,
            physical_qubit_calculation=physical_qubit_calculation,
        )
        if not pipeline._compute_units_per_round():
            return None
        return pipeline

    def _compute_units_per_round(self) -> bool:
        """Adjust the number of units per round to meet output requirements."""
        if len(self.rounds) > 0:
            states_needed_next = self.rounds[-1].unit.num_output_states

            for dist_round in reversed(self.rounds):
                if not dist_round.adjust_num_units_to(states_needed_next):
                    return False
                states_needed_next = dist_round.num_input_states

        return True

    def _add_rounds(self, units: Sequence[_DistillationUnit]):
        """Append distillation rounds from the given units."""
        per_round_failure_prob_req = self.failure_probability_requirement / len(units)

        for unit in units:
            self.rounds.append(
                _DistillationRound(
                    unit,
                    per_round_failure_prob_req,
                    self.output_error_rate,
                )
            )
            self.output_error_rate = unit.error_rate(self.output_error_rate)

    @property
    def space(self) -> int:
        """Total physical-qubit space of the pipeline."""
        return self.physical_qubit_calculation(round.space for round in self.rounds)

    @property
    def time(self) -> int:
        """Total time of the pipeline in nanoseconds."""
        return sum(round.unit.time for round in self.rounds)

    @property
    def error_rate(self) -> float:
        """Output error rate of the pipeline."""
        return self.output_error_rate

    @property
    def num_output_states(self) -> int:
        """Number of output magic states produced by the pipeline."""
        return self.rounds[-1].compute_num_output_states()


@dataclass(slots=True)
class _DistillationUnit:
    """A single distillation unit with fixed input/output characteristics."""

    num_input_states: int
    time: int
    space: int
    error_rate_coeffs: Sequence[float]
    failure_probability_coeffs: Sequence[float]
    name: Optional[str] = None
    num_output_states: int = 1

    def error_rate(self, input_error_rate: float) -> float:
        """Compute the output error rate for a given input error rate."""
        result = 0.0
        for c in self.error_rate_coeffs:
            result = result * input_error_rate + c
        return result

    def failure_probability(self, input_error_rate: float) -> float:
        """Compute the failure probability for a given input error rate."""
        result = 0.0
        for c in self.failure_probability_coeffs:
            result = result * input_error_rate + c
        return result


@dataclass(slots=True)
class _DistillationRound:
    """A single round in a distillation pipeline."""

    unit: _DistillationUnit
    failure_probability_requirement: float
    input_error_rate: float
    num_units: int = 1
    failure_probability: float = field(init=False)

    def __post_init__(self):
        self.failure_probability = self.unit.failure_probability(self.input_error_rate)

    def adjust_num_units_to(self, output_states_needed_next: int) -> bool:
        """Adjust the number of units to produce at least the required output states."""
        if self.failure_probability == 0.0:
            self.num_units = output_states_needed_next
            return True

        # Binary search to find the minimal number of units needed
        self.num_units = ceil(output_states_needed_next / self.max_num_output_states)

        while True:
            num_output_states = self.compute_num_output_states()
            if num_output_states < output_states_needed_next:
                self.num_units *= 2

                # Distillation round requires unreasonably high number of units
                if self.num_units >= 1_000_000_000_000_000:
                    return False
            else:
                break

        upper = self.num_units
        lower = self.num_units // 2
        while lower < upper:
            self.num_units = (lower + upper) // 2
            num_output_states = self.compute_num_output_states()
            if num_output_states >= output_states_needed_next:
                upper = self.num_units
            else:
                lower = self.num_units + 1
        self.num_units = upper

        return True

    @property
    def space(self) -> int:
        """Total physical-qubit space for this round."""
        return self.num_units * self.unit.space

    @property
    def num_input_states(self) -> int:
        """Total number of input states consumed by this round."""
        return self.num_units * self.unit.num_input_states

    @property
    def max_num_output_states(self) -> int:
        """Maximum number of output states this round can produce."""
        return self.num_units * self.unit.num_output_states

    def compute_num_output_states(self) -> int:
        """Compute the expected number of output states accounting for failure probability."""
        failure_prob = self.failure_probability

        if failure_prob <= 1e-8:
            return self.num_units * self.unit.num_output_states

        # A replacement for SciPy's binom.ppf that is faster
        k = _binom_ppf(
            self.failure_probability_requirement,
            self.num_units,
            1.0 - failure_prob,
        )

        return int(k) * self.unit.num_output_states
