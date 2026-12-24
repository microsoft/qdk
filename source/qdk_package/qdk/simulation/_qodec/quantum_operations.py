from dataclasses import dataclass


@dataclass(frozen=True)
class LogicalSlot:
    block: int | str
    index: int
    block_type: str


@dataclass(frozen=True)
class Operation:
    """A primitive physical operation.

    ``noiseless`` marks gates that only implement an action, such as the
    basis change around a non-Z measurement. They model no physical gate, so
    they sample no noise.
    """

    name: str
    targets: tuple[int | LogicalSlot, ...]
    angle: float | str | None = None
    noiseless: bool = False
