# Copyright (c) Microsoft Corporation.
# Licensed under the MIT License.

from dataclasses import dataclass
from typing import Generator

from ..._instruction import ISATransform, constraint, LOGICAL
from ..._qre import ISA, ISARequirements, generic_function
from ..._architecture import ISAContext
from ...instruction_ids import LATTICE_SURGERY, MEMORY
from ...property_keys import DISTANCE


@dataclass
class OneCatLine(ISATransform):
    """
    This class models a simple quantum memory using a single line of data
    qubits with a single line of cat-state.

    Attributes:
        crossing_prefactor: float
            The prefactor for logical error rate (Default is 0.05)
        error_correction_threshold: float
            The error correction threshold (Default is 0.0051)

    References:

    - Linnea Grans-Samuelsson, Ryan V. Mishmash, David Aasen, Christina Knapp,
      Bela Bauer, Brad Lackey, Marcus P. da Silva, Parsa Bonderson: Improved
      Pairwise Measurement-Based Surface Code,
      [arXiv:2310.12981](https://arxiv.org/abs/2310.12981)
    """

    # NOTE: The crossing_prefactor is relative to that of the underlying surface
    # code.
    crossing_prefactor: float = 0.0051

    # NOTE: The threshold is relative to that of the underlying surface code.
    error_correction_threshold: float = 0.05

    @staticmethod
    def required_isa() -> ISARequirements:
        # We require a lattice surgery instruction that also provides the code
        # distance as a property. This is necessary to compute the time
        # and error rate formulas for the provided memory instruction.
        return ISARequirements(
            constraint(LATTICE_SURGERY, LOGICAL, arity=None, distance=True),
        )

    def provided_isa(
        self, impl_isa: ISA, ctx: ISAContext
    ) -> Generator[ISA, None, None]:
        lattice_surgery = impl_isa[LATTICE_SURGERY]
        distance = lattice_surgery.get_property(DISTANCE)
        assert distance is not None

        def space(arity: int) -> int:
            return lattice_surgery.expect_space(2 * arity)

        space_fn = generic_function(space)

        def time(arity: int) -> int:
            s = lattice_surgery.expect_time(1)
            return 3 * s

        time_fn = generic_function(time)

        def error_rate(arity: int) -> float:
            # logical error rate on a single surface code patch
            p = lattice_surgery.expect_error_rate(1)
            return 3 * 2 * arity * p

        error_rate_fn = generic_function(error_rate)

        yield ctx.make_isa(
            ctx.add_instruction(
                MEMORY,
                arity=None,
                encoding=LOGICAL,
                space=space_fn,
                time=time_fn,
                error_rate=error_rate_fn,
                transform=self,
                source=[lattice_surgery],
                distance=distance,
            )
        )
