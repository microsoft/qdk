"""Remap ISA action operators onto a program's concrete qubits."""

from __future__ import annotations

import math
from typing import Mapping, TypeVar

from paulimer import DensePauli

from .pauli import Pauli, identity, parse_term, relabel

_PauliKey = TypeVar("_PauliKey", bound=str)
_QUARTER_TURN_TOLERANCE = 1e-9


def remap_pauli(
    pauli_str: str,
    qubit_map: Mapping[int, int],
    *,
    arguments: Mapping[str, object] | None = None,
) -> Pauli:
    """The Pauli ``pauli_str`` names, each term placed through ``qubit_map``."""
    value = pauli_str if arguments is None else arguments.get(pauli_str, pauli_str)
    if not isinstance(value, str):
        raise TypeError(f"Pauli parameter {pauli_str!r} must be a string")
    operator = Pauli(value)
    placement = {qubit: qubit_map[qubit] for qubit in operator.support}
    return relabel(operator, placement)


def build_clifford_images(
    generators: Mapping[_PauliKey, str],
    qubit_map: dict[int, int],
    local_map: dict[int, int],
    qubit_count: int,
) -> list[DensePauli]:
    placement = {index: local_map[qubit] for index, qubit in qubit_map.items()}
    images: dict[tuple[str, int], DensePauli] = {}
    for lhs, rhs in generators.items():
        lhs_basis, lhs_index = parse_term(lhs.strip())
        if lhs_basis not in ("X", "Z"):
            raise NotImplementedError(
                f"Clifford key {lhs!r} is not an X or Z generator."
            )
        key = (lhs_basis, placement[lhs_index])
        image = DensePauli.from_sparse(remap_pauli(rhs.strip(), placement), qubit_count)
        if key in images and images[key] != image:
            raise ValueError(f"Clifford generator {lhs!r} has conflicting images.")
        images[key] = image

    result = []
    for qubit in range(qubit_count):
        for basis in ("X", "Z"):
            result.append(
                images.get(
                    (basis, qubit),
                    DensePauli.from_sparse(Pauli({qubit: basis}), qubit_count),
                )
            )
    for first, first_image in enumerate(result):
        for second in range(first + 1, len(result)):
            second_image = result[second]
            should_commute = first // 2 != second // 2
            if first_image.commutes_with(second_image) != should_commute:
                first_label = f"{'X' if first % 2 == 0 else 'Z'}_{first // 2}"
                second_label = f"{'X' if second % 2 == 0 else 'Z'}_{second // 2}"
                expected = "commute" if should_commute else "anticommute"
                raise ValueError(
                    f"Images of {first_label} and {second_label} must {expected}: "
                    f"{first_label} -> {first_image}, {second_label} -> {second_image}. "
                    "Unlisted generators have identity images."
                )
    return result


def quarter_turns_of(angle: float) -> int | None:
    """``k mod 4`` if ``angle`` is ``k·π/2``, a Clifford angle, else ``None``."""
    if not math.isfinite(angle):
        return None
    quarter_turns = round(angle / (math.pi / 2))
    if abs(angle - quarter_turns * math.pi / 2) > _QUARTER_TURN_TOLERANCE:
        return None
    return quarter_turns % 4


def build_rotation_images(
    axis: str,
    quarter_turns: int,
    qubit_map: dict[int, int],
    local_map: dict[int, int],
    qubit_count: int,
    *,
    arguments: Mapping[str, object] | None = None,
) -> list[DensePauli]:
    """Generator images of the rotation ``exp(-i·k·π/4·P)`` about ``axis``.

    Conjugation sends each generator ``Q`` that anticommutes with ``P`` to
    ``cos(θ)·Q - i·sin(θ)·P·Q``, so ``θ = π/2`` about ``Z`` maps ``X`` to ``+Y``.
    """
    placement = {index: local_map[qubit] for index, qubit in qubit_map.items()}
    pauli = remap_pauli(axis, placement, arguments=arguments)
    anticommuting_factor = {
        0: identity(1),
        1: pauli * identity(-1j),
        2: identity(-1),
        3: pauli * identity(1j),
    }[quarter_turns % 4]
    result = []
    for qubit in range(qubit_count):
        for basis in ("X", "Z"):
            generator = Pauli({qubit: basis})
            image = (
                generator
                if generator.commutes_with(pauli)
                else anticommuting_factor * generator
            )
            result.append(DensePauli.from_sparse(image, qubit_count))
    return result
