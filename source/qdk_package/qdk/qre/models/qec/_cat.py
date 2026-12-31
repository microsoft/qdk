# Copyright (c) Microsoft Corporation.
# Licensed under the MIT License.

from typing import Generator

from ..._instruction import ISATransform, constraint, LOGICAL
from ..._qre import ISA, ISARequirements, generic_function
from ..._architecture import ISAContext
from ...instruction_ids import LATTICE_SURGERY, MEMORY
from ...property_keys import DISTANCE


class OneCatLine(ISATransform):
    """Model a row of data patches paired with a row of cat-state ancillas.

    Configure the underlying code on the source, for example
    ``OneCatLine.q(source=ThreeAux.q(distance=7, single_rail=False))``.
    The memory inherits the code distance and uses the source's logical
    lattice-surgery costs for both rows: storing ``n`` qubits requires
    the space of ``2 * n`` patches.

    The model assumes a memory round lasts three single-patch surgery steps.
    If the error per patch per step is ``p``, the union-bound contribution
    per round is ``6 * n * p``. QRE charges a full round for a partial final
    round without extending the algorithm runtime.

    For the underlying ``ThreeAux`` patch model, see Grans-Samuelsson et al.,
    [Improved Pairwise Measurement-Based Surface Code](https://arxiv.org/abs/2310.12981).
    """

    @staticmethod
    def required_isa() -> ISARequirements:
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
