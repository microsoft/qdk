"""``run_qir(qodec=...)``: run a program on a qodec with the Rust qodec runtime."""

from __future__ import annotations

from typing import cast, Literal, TypeAlias

from pyqir import Module
from qodec import Layer, Qodec

from ..._adaptive_pass import AdaptiveProgram
from ..._types import QirInputData
from .. import NoiseConfig
from .._simulation import OutputRecordingPass, preprocess_simulation_input
from .bundle import inline_bundle
from .bytecode import compile
from .decoding import prepare_syndrome_decoder
from .protocols import CircuitDecoderFactory, DecoderFactory, PrepareDecoder

ShotFailurePolicy: TypeAlias = Literal["discard", "raise", "retry"]
Simulator: TypeAlias = Literal["stabilizer", "cpu", "gpu", "clifford"]


def run_qir_with_qodec(
    qir: QirInputData | str | bytes,
    qodec: Qodec,
    noise: NoiseConfig | None,
    shots: int | None = 1,
    seed: int | None = None,
    *,
    decoder: PrepareDecoder | None = None,
    type: Simulator | None = None,
    on_shot_failure: ShotFailurePolicy = "discard",
    max_retries: int = 3,
) -> list[object]:
    if type == "gpu":
        raise NotImplementedError("Qodec execution does not support GPU simulation")
    if type not in (None, "cpu", "clifford", "stabilizer"):
        raise ValueError(f"Invalid simulator type: {type}")
    module, shots, noise, seed = preprocess_simulation_input(qir, shots, noise, seed)
    _validate_shot_policy(on_shot_failure, max_retries)
    qodec, decoders = _prepare(qodec, decoder)
    circuit = next(
        (
            factory
            for _, factory in decoders or ()
            if isinstance(factory, CircuitDecoderFactory)
        ),
        None,
    )
    if circuit is not None:
        return _run_whole_circuit(
            module, qodec, circuit, shots, noise, seed, type, on_shot_failure
        )
    return _run_natively(
        module, qodec, decoders, shots, noise, seed, type, on_shot_failure, max_retries
    )


def _validate_shot_policy(on_shot_failure: ShotFailurePolicy, max_retries: int) -> None:
    if on_shot_failure not in ("raise", "discard", "retry"):
        raise ValueError("on_shot_failure must be 'raise', 'discard', or 'retry'")
    if type(max_retries) is not int or max_retries < 0:
        raise ValueError("max_retries must be a non-negative integer")


PreparedDecoders: TypeAlias = "list[tuple[Layer, DecoderFactory]] | None"


def _prepare(
    qodec: Qodec, decoder: PrepareDecoder | None
) -> tuple[Qodec, PreparedDecoders]:
    """The validated qodec and the decoder factory of each encoded layer, top
    first, or ``None`` for the Rust frame decoder.

    The frame decoder runs in Rust. Every other decoder that prepares a
    session factory, the default syndrome decoder included, runs in Python
    sessions that the Rust runtime drives. A whole-circuit decoder (deq)
    decodes a circuit the Rust runtime records (see `_run_whole_circuit`).
    """
    from copy import deepcopy

    from .frame_runtime import prepare_frame_decoder

    if not isinstance(qodec, Qodec):
        raise TypeError("qodec must be a qodec.Qodec")
    qodec = deepcopy(qodec)
    qodec.validate()
    if not qodec.layers:
        raise ValueError("A Qodec must contain a physical instruction set")
    if decoder is prepare_frame_decoder:
        return qodec, None
    prepare = prepare_syndrome_decoder if decoder is None else decoder
    if len(qodec.layers) > 1 and not callable(prepare):
        raise TypeError("decoder must be a callable that prepares a layer")
    return qodec, [(layer, prepare(layer)) for layer in qodec.layers[:-1]]


def _compile(
    module: Module, qodec: Qodec
) -> tuple[AdaptiveProgram, list[tuple[str, list[str], bool]]]:
    """The program of ``module`` that calls ``qodec``'s top instructions, and
    its call sites as the Rust runtime takes them."""
    program = compile(module, dict(qodec.layers[0].instruction_set.instructions))
    sites: list[tuple[str, list[str], bool]] = [
        (site.mnemonic, list(site.arguments), not site.selected_flags)
        for site in program.instruction_calls
    ]
    return program, sites


def _run_natively(
    module: Module,
    qodec: Qodec,
    decoders: PreparedDecoders,
    shots: int,
    noise: NoiseConfig | None,
    seed: int | None,
    type: Simulator | None,
    on_shot_failure: ShotFailurePolicy,
    max_retries: int,
) -> list[object]:
    from ..._native import run_qodec_adaptive

    recorder = OutputRecordingPass()
    recorder.run(module)
    program, sites = _compile(module, qodec)
    records = run_qodec_adaptive(
        program.as_dict(),
        sites,
        inline_bundle(qodec),
        shots,
        noise,
        seed,
        "full_state" if type == "cpu" else "stabilizer",
        on_shot_failure,
        max_retries,
        decoders,
    )
    return [recorder.process_output(shot_records) for shot_records in records]


_DEQ_SCOPE = (
    "deq requires one encoded layer, the stabilizer backend, and "
    "measurement-independent Clifford execution without loss"
)


def _run_whole_circuit(
    module: Module,
    qodec: Qodec,
    decoder: CircuitDecoderFactory,
    shots: int,
    noise: NoiseConfig | None,
    seed: int,
    type: Simulator | None,
    on_shot_failure: ShotFailurePolicy,
) -> list[object]:
    """Run ``module`` with a decoder that decodes a whole circuit at once.

    The Rust runtime records the program's run as one fixed physical
    circuit, with the gadget invocation behind each of its measurements and
    results. The decoder samples that circuit for every shot and decodes it.
    """
    from ..._native import trace_qodec_adaptive
    from .circuit_trace import (
        CircuitTrace,
        _CircuitCall,
        _Discard,
        _Readout,
        gate_name,
    )
    from .selection import prepare_selection

    if on_shot_failure == "retry":
        raise NotImplementedError("deq does not support the retry policy")
    if shots == 0:
        return []
    if (
        len(qodec.layers) != 2
        or type == "cpu"
        or (noise is not None and noise.mresetz.loss > 0)
    ):
        raise NotImplementedError(_DEQ_SCOPE)
    recorder = OutputRecordingPass()
    recorder.run(module)
    program, sites = _compile(module, qodec)
    try:
        traced = trace_qodec_adaptive(
            program.as_dict(),
            sites,
            inline_bundle(qodec),
            noise,
            qodec.layers[0],
        )
    except NotImplementedError as error:
        raise NotImplementedError(f"{_DEQ_SCOPE}: {error}") from error
    instructions = tuple(tuple(instruction) for instruction in traced["instructions"])
    noiseless = frozenset(traced["noiseless"])
    if noise is not None and any(
        _has_loss(getattr(noise, name), len(targets))
        for position, (opcode, *targets) in enumerate(instructions)
        if position not in noiseless and (name := gate_name(opcode)) is not None
    ):
        raise NotImplementedError(_DEQ_SCOPE)
    events: list[_CircuitCall | _Discard] = []
    for event in traced["events"]:
        if event[0] == "call":
            _, invocation, start, width = event
            selection = prepare_selection(
                invocation.gadget.implements.flags, invocation.call.select
            )
            events.append(_CircuitCall(invocation, start, width, selection))
        else:
            events.append(_Discard(tuple(event[1])))
    trace = CircuitTrace(
        instructions,
        traced["num_qubits"],
        traced["num_measurements"],
        tuple(events),
        tuple((call, readout) for call, readout in traced["sources"]),
        tuple(
            value if source is None else _Readout(source)
            for value, source in zip(traced["records"], traced["output_sources"])
        ),
        noiseless=noiseless,
    )
    batch = decoder.prepare_circuit(trace, noise)
    records = batch.run(shots, noise, seed=seed, on_shot_failure=on_shot_failure)
    return [recorder.process_output(cast(list[object], shot)) for shot in records]


def _has_loss(table: object, width: int) -> bool:
    """Whether a gate's noise table loses a qubit."""
    from itertools import product

    return any(
        getattr(table, "".join(fault))
        for fault in product("IXYZL", repeat=width)
        if "L" in fault
    )
