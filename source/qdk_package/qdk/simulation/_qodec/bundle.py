"""Qodecs as the Rust qodec runtime reads them."""

from __future__ import annotations

import json
from copy import deepcopy

from qodec import Layer, Qodec


def inline_bundle(qodec: Qodec, *, copy: bool = True) -> str:
    """``qodec`` as a single-file bundle whose circuits are inline YAML.

    The Rust runtime reads only inline YAML circuits, so every circuit is
    rewritten as the calls its source parses to, in the object form of the
    inline format. JSON is YAML, and serializes the calls' values exactly.
    When ``copy`` is true (the default), ``qodec`` is left as it is.
    """
    from qodec.gadgets import Circuit

    if copy:
        qodec = deepcopy(qodec)
    for layer in qodec.layers:
        for gadget in layer.gadgets.values():
            circuit = gadget.circuit
            if circuit is None:
                continue
            calls = circuit.calls() if callable(circuit.calls) else circuit.calls
            source = []
            for call in calls:
                body: dict[str, object] = {"operands": list(call.operands)}
                if call.arguments:
                    body["arguments"] = dict(call.arguments)
                if call.select:
                    body["select"] = [dict(pattern) for pattern in call.select]
                source.append({call.mnemonic: body})
            gadget.circuit = Circuit(
                circuit.instruction_set, json.dumps(source), format="yaml"
            )
    return qodec.dumps()


def layer_bundle(layer: Layer) -> str:
    """The bundle of a qodec of ``layer`` and the physical instruction set its
    gadgets target."""
    physical = next(
        gadget.circuit.instruction_set
        for gadget in layer.gadgets.values()
        if gadget.circuit is not None
    )
    return inline_bundle(Qodec([deepcopy(layer), Layer(physical)]), copy=False)
