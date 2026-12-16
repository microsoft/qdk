"""A program's physical circuit, for decoders that decode a whole circuit.

The Rust qodec runtime records the circuit once (see ``_run_whole_circuit``):
its physical instructions, the gadget invocation behind each of its
measurements, and the program results they report. Every shot samples the
same circuit natively. Noiseless gates run as exact rotations, so they sample
no noise. Reset noise follows the runtime: ``mresetz`` is sampled after every
preparation and measurement, and discarding a qubit resets it without noise.
"""

from __future__ import annotations

from collections.abc import Sequence
from dataclasses import dataclass
from itertools import product
from math import pi
from typing import TypeAlias, Union, cast

from qdk import Result

from ..._native import (
    NoiseConfig,
    NoiseTable,
    QirInstruction,
    QirInstructionId,
    run_clifford,
)
from .protocols import BlockReference, Invocation
from .selection import Selection

OutputRecordValue: TypeAlias = Union[Result, bool, int, float]

_GATES = {
    "x": QirInstructionId.X,
    "y": QirInstructionId.Y,
    "z": QirInstructionId.Z,
    "h": QirInstructionId.H,
    "s": QirInstructionId.S,
    "s_adj": QirInstructionId.SAdj,
    "sx": QirInstructionId.SX,
    "sx_adj": QirInstructionId.SXAdj,
    "cx": QirInstructionId.CX,
    "cy": QirInstructionId.CY,
    "cz": QirInstructionId.CZ,
    "swap": QirInstructionId.SWAP,
    "mov": QirInstructionId.Move,
}

_TABLE_WIDTHS = {
    name: 2 if name in ("cx", "cy", "cz", "swap") else 1 for name in _GATES
}

# The native simulator samples noise per instruction kind, so noiseless gates run
# as rotations by multiples of pi/2, which the stabilizer simulator applies as
# exact Cliffords. Recorded physical gates never use rotations and `_native_noise`
# leaves the rotation tables empty. Each entry equals its gate up to a global
# phase, as (rotation, angle, operand indices) in application order.
_Rotations = tuple[tuple[QirInstructionId, float, tuple[int, ...]], ...]
_NOISELESS_GATES: dict[str, _Rotations] = {
    "x": ((QirInstructionId.RX, pi, (0,)),),
    "y": ((QirInstructionId.RY, pi, (0,)),),
    "z": ((QirInstructionId.RZ, pi, (0,)),),
    "h": ((QirInstructionId.RZ, pi, (0,)), (QirInstructionId.RY, pi / 2, (0,))),
    "s": ((QirInstructionId.RZ, pi / 2, (0,)),),
    "s_adj": ((QirInstructionId.RZ, -pi / 2, (0,)),),
    "cz": (
        (QirInstructionId.RZ, pi / 2, (0,)),
        (QirInstructionId.RZ, pi / 2, (1,)),
        (QirInstructionId.RZZ, -pi / 2, (0, 1)),
    ),
}


def _on_target(gate: str) -> _Rotations:
    """A single-qubit noiseless gate applied to a two-qubit gate's target."""
    return tuple(
        (rotation, angle, (1,)) for rotation, angle, _ in _NOISELESS_GATES[gate]
    )


# CX = H_t CZ H_t and CY = S_t CX S_t^dagger.
_NOISELESS_GATES["cx"] = (*_on_target("h"), *_NOISELESS_GATES["cz"], *_on_target("h"))
_NOISELESS_GATES["cy"] = (
    *_on_target("s_adj"),
    *_NOISELESS_GATES["cx"],
    *_on_target("s"),
)


def gate_name(opcode: object) -> str | None:
    """The noise table of a recorded gate, by its QIR instruction."""
    return next((name for name, gate in _GATES.items() if gate == opcode), None)


def _native_instructions(
    instructions: Sequence[tuple[object, ...]], noiseless: frozenset[int]
) -> list[QirInstruction]:
    """The recorded instructions, with noiseless gates as exact rotations."""
    if not noiseless:
        return cast(list[QirInstruction], list(instructions))
    native: list[tuple[object, ...]] = []
    for position, instruction in enumerate(instructions):
        if position not in noiseless:
            native.append(instruction)
            continue
        opcode, *targets = instruction
        name = gate_name(opcode)
        if name not in _NOISELESS_GATES:
            raise ValueError(f"A noiseless {name!r} has no exact rotation")
        native.extend(
            (rotation, angle, *(targets[index] for index in operands))
            for rotation, angle, operands in _NOISELESS_GATES[name]
        )
    return cast(list[QirInstruction], native)


def _native_noise(noise: NoiseConfig | None) -> NoiseConfig | None:
    """Give the native simulator the runtime's measurement noise.

    The runtime samples ``mresetz`` after every measurement and reset and never
    reads ``mz``, while native ``MZ`` samples ``mz``. Copy the tables of the
    operations a circuit can record, with ``mresetz`` in place of ``mz``.
    """
    if noise is None:
        return None
    native = NoiseConfig()
    for name, width in _TABLE_WIDTHS.items():
        _copy_table(getattr(noise, name), getattr(native, name), width)
    _copy_table(noise.mresetz, native.mresetz, 1)
    _copy_table(noise.mresetz, native.mz, 1)
    return native


def _copy_table(source: NoiseTable, destination: NoiseTable, width: int) -> None:
    if source.is_noiseless():
        return
    for characters in product("IXYZL", repeat=width):
        fault = "".join(characters)
        if fault != "I" * width:
            probability = getattr(source, fault)
            if probability:
                setattr(destination, fault, probability)


@dataclass(frozen=True)
class _Readout:
    index: int


@dataclass(frozen=True)
class _CircuitCall:
    invocation: Invocation
    start: int
    width: int
    selection: Selection


@dataclass(frozen=True)
class _Discard:
    blocks: tuple[BlockReference, ...]


@dataclass(frozen=True)
class CircuitTrace:
    """One lowering's physical instructions, connected gadgets, and result map."""

    instructions: tuple[tuple[object, ...], ...]
    num_qubits: int
    num_measurements: int
    events: tuple[_CircuitCall | _Discard, ...]
    sources: tuple[tuple[int, int], ...]
    outputs: tuple[OutputRecordValue | _Readout, ...]
    noiseless: frozenset[int] = frozenset()

    def sample(
        self, shots: int, noise: NoiseConfig | None, *, seed: int
    ) -> list[list[Result]]:
        """Sample the physical records of ``shots`` shots."""
        return cast(
            list[list[Result]],
            run_clifford(
                _native_instructions(self.instructions, self.noiseless),
                self.num_qubits,
                self.num_measurements,
                shots,
                _native_noise(noise),
                seed,
            ),
        )
