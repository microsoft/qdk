from . import (
    FIXTURES,
    decode_gadget,
    invocation_for,
    nested_repetition_qodec,
    physical_qodec,
)
from contextlib import closing
from unittest.mock import Mock

import qdk
import qdk.openqasm
import qdk.simulation._simulation as simulation
import qodec
import pytest

from ec_tests.testing.optional import requires_stim


def qasm(source):
    """The adaptive QIR of OpenQASM ``source``."""
    return qdk.openqasm.compile(
        'include "stdgates.inc";' + source, target_profile=qdk.TargetProfile.Adaptive
    )


@pytest.fixture
def prepare_code_decoder():
    from qdk.simulation import decoders

    return decoders.prepare_syndrome_decoder


@requires_stim
@pytest.mark.parametrize("policy", ["raise", "discard", "retry"])
@pytest.mark.parametrize("failure_kind", ["loss", "parity"])
@pytest.mark.parametrize("simulator_type", ["cpu", "clifford"])
def test_qir_shot_failure_policy_handles_encoded_decoding_failures(
    policy, failure_kind, simulator_type
):
    from qdk.simulation._qodec.protocols import ExecutionUnresolved
    from qdk.simulation._qodec.readout_equations import InconsistentParity

    codec = qodec.Qodec.load(str(FIXTURES / "repetition3.qodec.yaml"))
    noise = simulation.NoiseConfig()
    if failure_kind == "loss":
        noise.x.loss = 1
        error_type = ExecutionUnresolved
    else:
        gadget = codec.layers[0].gadgets["__quantum__qis__m__body"]
        gadget.checks = [*gadget.checks, ["circuit.readouts[0]"]]
        error_type = InconsistentParity
    qir = qdk.openqasm.compile(
        'include "stdgates.inc"; qubit target; x target; bit result = measure target;',
        target_profile=qdk.TargetProfile.Adaptive,
    )

    def run():
        return simulation.run_qir(
            qir,
            qodec=codec,
            noise=noise,
            shots=2,
            seed=7,
            type=simulator_type,
            on_shot_failure=policy,
            max_retries=1,
        )

    if policy == "discard":
        assert run() == []
    else:
        with pytest.raises(error_type) as raised:
            run()
        if policy == "retry":
            assert any(
                "2 attempts" in str(note)
                for note in getattr(raised.value, "__notes__", raised.value.args)
            )


@pytest.mark.parametrize("policy", ["discard", "retry"])
def test_shot_policy_does_not_retry_preparation_failures(monkeypatch, policy):
    from qdk.simulation._qodec import _run
    from qdk.simulation._qodec.readout_equations import InconsistentParity

    failure = InconsistentParity("invalid prepared equations")
    compile_program = Mock(side_effect=failure)
    monkeypatch.setattr(_run, "compile", compile_program)
    run_shots = Mock()
    monkeypatch.setattr("qdk._native.run_qodec_adaptive", run_shots)
    qir = """
        define void @main() #0 { ret void }
        attributes #0 = { "entry_point" "qir_profiles"="adaptive_profile" "required_num_qubits"="0" "required_num_results"="0" }
    """
    with pytest.raises(InconsistentParity) as raised:
        simulation.run_qir(qir, shots=2, qodec=physical_qodec(), on_shot_failure=policy)
    assert raised.value is failure
    assert compile_program.call_count == 1
    run_shots.assert_not_called()


def test_invocation_contract_preserves_regrouping_and_qodec_arguments():
    from qodec.gadgets import Circuit, Encoding
    from qodec.instructions import Block, BlockOperand, InstructionCall, Parameter

    from qdk.simulation._qodec.protocols import BlockReference, Invocation

    physical = (
        qodec.Qodec.load(str(FIXTURES / "repetition3.qodec.yaml"))
        .layers[-1]
        .instruction_set
    )
    pair = qodec.Code("pair", [], ["X_0", "X_1"], ["Z_0", "Z_1"])
    single = qodec.Code("single", [], ["X_0"], ["Z_0"])
    instruction = qodec.Instruction(
        "split",
        inputs=[BlockOperand("pair")],
        outputs=[BlockOperand("single"), BlockOperand("single")],
        flags=["reject"],
        parameters=[
            Parameter("theta", "number"),
            Parameter("correction", "bit"),
            Parameter("operator", "pauli"),
            Parameter("names", "string"),
        ],
    )
    gadget = qodec.Gadget(
        instruction,
        Circuit(physical, "[]", format="yaml"),
        inputs=[Encoding(pair, support=["0", "1"])],
        outputs=[Encoding(single, support=["0"]), Encoding(single, support=["1"])],
        readouts=[[]],
        frames={"out[0].z[0]": []},
    )
    source = qodec.InstructionSet(
        "regroup",
        blocks=[Block("pair", 2), Block("single", 1)],
        instructions=[instruction],
    )
    qodec.Qodec(
        [
            qodec.Layer(
                source, codes={"pair": pair, "single": single}, gadgets=[gadget]
            ),
            qodec.Layer(physical),
        ]
    ).validate()
    call = InstructionCall(
        "split",
        operands=["data", "other"],
        arguments={
            "theta": 0.25,
            "correction": True,
            "operator": "-X_0 Z_1",
            "names": ["a", "b"],
        },
        select=[{"reject": 0}],
    )
    incoming = BlockReference("data", 1, "pair")
    outgoing = (
        BlockReference("data", 2, "single"),
        BlockReference("other", 1, "single"),
    )
    invocation = Invocation(3, gadget, call, (incoming,), outgoing)

    assert invocation.inputs == (incoming,)
    assert invocation.outputs == outgoing
    assert invocation.call.arguments == call.arguments
    assert invocation.call.select == [{"reject": 0}]
    assert invocation.gadget.frames == gadget.frames
    assert outgoing[0] != incoming


def test_decoder_contract_supports_correction_replies_and_distinct_flags():
    from typing_extensions import assert_type

    from qdk.simulation._qodec.protocols import (
        BlockReference,
        Correction,
        Corrections,
        Decoded,
        DecoderSession,
        Invocation,
        Readouts,
    )
    from qdk.simulation._qodec.quantum_operations import Operation

    survivor = BlockReference("other", 2, "repetition3")
    observed = []

    class Decoder:
        def decode(
            self, invocation: Invocation, readouts: Readouts
        ) -> Corrections[Decoded]:
            reply = yield Correction((survivor,), Operation("measure", (1,)))
            observed.append(reply)
            yield Correction((survivor,), Operation("rz", (0,), 0.25))
            return Decoded(outcomes=(None,), flags=(True,))

        def close(self) -> None:
            pass

    decoder: DecoderSession = Decoder()
    gadget = (
        qodec.Qodec.load(str(FIXTURES / "repetition3.qodec.yaml"))
        .layers[0]
        .gadgets["__quantum__qis__m__body"]
    )
    requests = decoder.decode(invocation_for(gadget), (None, False, False))
    with closing(requests):
        assert next(requests) == Correction((survivor,), Operation("measure", (1,)))
        assert observed == []
        assert requests.send((False,)) == Correction(
            (survivor,), Operation("rz", (0,), 0.25)
        )
        assert observed == [(False,)]
        with pytest.raises(StopIteration) as completed:
            requests.send(())
    decoded = completed.value.value
    assert decoded.outcomes == (None,)
    assert decoded.flags == (True,)
    assert decoded.readouts == (None, True)
    assert_type(requests, Corrections[Decoded])


def test_syndrome_decoder_preparation_returns_a_session_factory(prepare_code_decoder):
    layer = qodec.Qodec.load(str(FIXTURES / "repetition3.qodec.yaml")).layers[0]
    create_decoder = prepare_code_decoder(layer)
    first = create_decoder(7)
    second = create_decoder(8)
    try:
        assert first is not second
        gadget = layer.gadgets["__quantum__qis__m__body"]
        assert decode_gadget(first, gadget, (True, False, False)).readouts == (False,)
        assert decode_gadget(second, gadget, (False, True, True)).readouts == (True,)
    finally:
        first.close()
        second.close()


@pytest.mark.parametrize(
    "expression, width, characters, phase",
    [
        ("X_0 Z_2", 5, "XIZII", 1),
        ("-Y_0", 3, "YII", -1),
        ("I_4", 0, "IIIII", 1),
        ("", 2, "II", 1),
        ("iX_0", 1, "X", 1j),
        ("X_2", 1, "IIX", 1),
    ],
)
def test_pauli_uses_paulimer_with_explicit_width_and_phase(
    expression, width, characters, phase
):
    from paulimer import DensePauli

    from qdk.simulation._qodec.clifford_semantics import pauli

    operator = pauli(expression, width)

    assert isinstance(operator, DensePauli)
    assert operator.characters == characters
    assert operator.phase == phase
    assert operator.size == len(characters)


def test_paulimer_pauli_algebra_preserves_phases_and_commutation():
    from qdk.simulation._qodec.clifford_semantics import pauli

    product = pauli("X_0", 2) * pauli("Y_0", 2)

    assert product == pauli("iZ_0", 2)
    assert not pauli("X_0", 2).commutes_with(pauli("Z_0", 2))
    assert pauli("X_0", 2).commutes_with(pauli("Z_1", 2))
    assert pauli("Z_0 Z_1", 3).support == [0, 1]


def test_clifford_images_use_paulimer_and_preserve_generator_order():
    from paulimer import CliffordUnitary, DensePauli

    from qdk.simulation._qodec.clifford_semantics import clifford_tableau

    clifford = clifford_tableau({"X_0": "X_0 X_1", "Z_1": "Z_0 Z_1"}, 2)

    assert isinstance(clifford, CliffordUnitary)
    assert clifford.image_x(0) == DensePauli("XX")
    assert clifford.image_z(0) == DensePauli("ZI")
    assert clifford.image_x(1) == DensePauli("IX")
    assert clifford.image_z(1) == DensePauli("ZZ")


@pytest.mark.parametrize(
    "generators",
    [
        {"X_0": "Z_0"},
        {"X_0": "iX_0"},
        {"X_0": "X_1"},
    ],
)
def test_invalid_clifford_images_raise_python_errors(generators):
    from qdk.simulation._qodec.clifford_semantics import clifford_tableau

    with pytest.raises(ValueError):
        clifford_tableau(generators, 1)


@pytest.mark.parametrize("logical", [False, True])
@pytest.mark.parametrize("fault", [None, 0, 1, 2])
def test_syndrome_decoder_corrects_single_data_faults(
    logical, fault, prepare_code_decoder
):
    codec = qodec.Qodec.load(str(FIXTURES / "repetition3.qodec.yaml"))
    layer = codec.layers[0]
    readouts = [logical] * 3
    if fault is not None:
        readouts[fault] = not readouts[fault]

    corrections = []
    with closing(prepare_code_decoder(layer)(7)) as decoder:
        decoded = decode_gadget(
            decoder,
            layer.gadgets["__quantum__qis__m__body"],
            tuple(readouts),
            corrections,
        )

    assert decoded.readouts == (logical,)
    assert corrections == []


def test_decoder_reuses_boundary_operators_without_parsing(monkeypatch):
    from qdk.simulation._qodec import decoding
    from qdk.simulation._qodec.decoding import prepare_syndrome_decoder

    layer = qodec.Qodec.load(str(FIXTURES / "repetition3.qodec.yaml")).layers[0]
    decoder_factory = prepare_syndrome_decoder(layer)
    monkeypatch.setattr(
        decoding,
        "pauli",
        Mock(side_effect=AssertionError("Boundary Paulis must be prepared")),
    )
    for seed in (7, 8):
        session = decoder_factory(seed)
        try:
            for logical in (False, True):
                for fault in (0, 1, 2):
                    readouts = [logical] * 3
                    readouts[fault] = not readouts[fault]
                    assert decode_gadget(
                        session,
                        layer.gadgets["__quantum__qis__m__body"],
                        tuple(readouts),
                    ).readouts == (logical,)
        finally:
            session.close()


def test_returned_correction_cannot_mutate_shared_decoder_state():
    from paulimer import DensePauli

    from qdk.simulation._qodec.decoding import SyndromeSession, prepare_syndrome_decoder

    layer = qodec.Qodec.load(str(FIXTURES / "repetition3.qodec.yaml")).layers[0]
    decoder_factory = prepare_syndrome_decoder(layer)
    first = decoder_factory(7)
    second = decoder_factory(8)
    try:
        assert isinstance(first, SyndromeSession)
        initial = []
        decode_gadget(first, layer.gadgets["idle"], (True, False), initial)
        code = first.model.gadgets["idle"][0][("out", 0)]
        correction = code.correct((True, False))
        expected = correction.copy()
        correction *= DensePauli.z(2, 3)

        for session in (first, second):
            repeated = []
            decode_gadget(session, layer.gadgets["idle"], (True, False), repeated)
            assert repeated == initial
            assert code.correct((True, False)) == expected
            assert decode_gadget(
                session, layer.gadgets["__quantum__qis__m__body"], (True, False, False)
            ).readouts == (False,)
    finally:
        first.close()
        second.close()


def test_erased_readouts_remain_explicitly_unavailable():
    from qdk.simulation._qodec.decoding import prepare_syndrome_decoder

    layer = qodec.Qodec.load(str(FIXTURES / "repetition3.qodec.yaml")).layers[0]
    session = prepare_syndrome_decoder(layer)(7)

    try:
        assert decode_gadget(
            session, layer.gadgets["__quantum__qis__m__body"], (None, False, False)
        ).readouts == (None,)
    finally:
        session.close()


def test_partial_syndromes_do_not_invent_unobserved_boundary_signs(
    prepare_code_decoder,
):
    from qdk.simulation._qodec.decoding import SyndromeSession

    layer = qodec.Qodec.load(str(FIXTURES / "repetition3.qodec.yaml")).layers[0]
    gadget = layer.gadgets["idle"]
    gadget.checks = gadget.checks[:-1]
    session = prepare_code_decoder(layer)(7)
    assert isinstance(session, SyndromeSession)
    try:
        assert decode_gadget(session, gadget, (True, False)).readouts == ()
        boundary = session.boundaries[invocation_for(gadget).outputs[0]]
        assert boundary[("stabilizers", 0)] is False
        assert ("stabilizers", 1) not in boundary
    finally:
        session.close()


@pytest.mark.parametrize(
    "options",
    [
        {"on_shot_failure": "ignore"},
        {"max_retries": -1},
        {"max_retries": 0.5},
        {"max_retries": True},
    ],
)
def test_shot_policy_rejects_invalid_configuration(options):
    with pytest.raises(ValueError, match="on_shot_failure|max_retries"):
        simulation.run_qir(
            qasm("qubit target; bit readout = measure target;"),
            qodec=physical_qodec(),
            **options,
        )


def test_empty_qodec_is_rejected():
    with pytest.raises(ValueError, match="physical instruction set"):
        simulation.run_qir(
            qasm("qubit target; bit readout = measure target;"),
            qodec=qodec.Qodec([]),
        )


@pytest.mark.parametrize("simulator_type", ["cpu", "clifford"])
def test_encoded_execution_does_not_require_stim(simulator_type):
    from pathlib import Path
    import subprocess
    import sys
    from textwrap import dedent

    code = dedent("""
        import sys
        sys.modules["stim"] = None

        import qdk
        import qdk.openqasm
        import qodec
        from qdk.simulation import run_qir

        codec = qodec.Qodec.load(sys.argv[2])
        circuits = {
            "prepare_z": "[{R: [0]}, {R: [1]}, {R: [2]}]",
            "__quantum__qis__m__body": "[{M: [0]}, {M: [1]}, {M: [2]}]",
            "idle": "[{R: [3]}, {R: [4]}, {CX: [0, 3]}, {CX: [1, 3]}, {CX: [1, 4]}, {CX: [2, 4]}, {M: [3]}, {M: [4]}]",
        }
        for name, source in circuits.items():
            circuit = codec.layers[0].gadgets[name].circuit
            circuit.format = "yaml"
            circuit.source = source

        qir = qdk.openqasm.compile(
            'include "stdgates.inc"; qubit[2] qs; bit[2] rs; '
            'x qs[0]; rs[0] = measure qs[0]; '
            'if (rs[0]) { x qs[1]; } rs[1] = measure qs[1];',
            target_profile=qdk.TargetProfile.Adaptive,
        )
        assert run_qir(qir, shots=3, seed=7, type=sys.argv[1], qodec=codec) == [[qdk.Result.One, qdk.Result.One]] * 3
        assert sys.modules["stim"] is None
    """)
    result = subprocess.run(
        [
            sys.executable,
            "-c",
            code,
            simulator_type,
            str(FIXTURES / "repetition3.qodec.yaml"),
        ],
        cwd=Path(__file__).parent,
        capture_output=True,
        text=True,
        timeout=60,
    )
    assert result.returncode == 0, result.stdout + result.stderr


@requires_stim
def test_instructions_without_gadgets_run_only_as_logical_paulis():
    from qodec.actions import Clifford, Pauli

    from qdk.simulation._qodec.decoding import prepare_syndrome_decoder

    def without_gadget(name, action):
        codec = qodec.Qodec.load(str(FIXTURES / "repetition3.qodec.yaml"))
        layer = codec.layers[0]
        declarations = layer.instruction_set.instructions
        operands = declarations["idle"].inputs
        declarations[name] = qodec.Instruction(
            name, inputs=operands, outputs=operands, action=[action]
        )
        layer.instruction_set.instructions = declarations
        gadgets = layer.gadgets
        gadgets.pop(name, None)
        layer.gadgets = gadgets
        return codec

    sessions = []

    def prepare_decoder(layer):
        create = prepare_syndrome_decoder(layer)

        def create_session(seed):
            session = create(seed)
            sessions.append(session)
            return session

        return create_session

    # Without an X gadget, the code's logical X is a frame update below.
    codec = without_gadget("__quantum__qis__x__body", Pauli("X_0"))
    assert (
        simulation.run_qir(
            qasm("qubit target; x target; bit readout = measure target;"),
            qodec=codec,
            decoder=prepare_decoder,
            shots=2,
            seed=7,
        )
        == [qdk.Result.One] * 2
    )
    assert len(sessions) == 2 and all(session.closed for session in sessions)

    sessions.clear()
    codec = without_gadget(
        "__quantum__qis__h__body", Clifford({"X_0": "Z_0", "Z_0": "X_0"})
    )
    with pytest.raises(
        ValueError, match="no gadget implements `__quantum__qis__h__body`"
    ):
        simulation.run_qir(
            qasm("qubit target; h target; bit readout = measure target;"),
            qodec=codec,
            decoder=prepare_decoder,
            seed=7,
        )
    assert all(session.closed for session in sessions)


@requires_stim
@pytest.mark.parametrize("unrelated", ["x_preparation", "conditional_action"])
def test_instructions_without_a_lowering_fail_every_run(unrelated):
    """Every instruction must be lowerable, whether a program calls it or not."""
    from qodec.actions import Condition, Pauli, Stabilize
    from qodec.instructions import Parameter

    codec = qodec.Qodec.load(str(FIXTURES / "repetition3.qodec.yaml"))
    layer = codec.layers[0]
    declarations = layer.instruction_set.instructions
    operands = declarations["prepare_z"].outputs
    declarations["unrelated"] = (
        qodec.Instruction("unrelated", outputs=operands, action=[Stabilize(["X_0"])])
        if unrelated == "x_preparation"
        else qodec.Instruction(
            "unrelated",
            inputs=operands,
            outputs=operands,
            parameters=[Parameter("correction", "bit")],
            action=[Pauli("X_0", condition=Condition(["correction"]))],
        )
    )
    layer.instruction_set.instructions = declarations
    codec.validate()

    with pytest.raises(ValueError, match="no gadget implements `unrelated`"):
        simulation.run_qir(
            qasm("qubit target; bit readout = measure target;"), qodec=codec, seed=7
        )


@requires_stim
def test_decoder_hooks_track_lifetimes_and_correct_other_live_blocks():
    from qdk import TargetProfile, qsharp
    from qdk.simulation.decoders import Correction, prepare_syndrome_decoder
    from qdk.simulation._qodec.quantum_operations import Operation

    codec = qodec.Qodec.load(str(FIXTURES / "repetition3.qodec.yaml"))
    create = prepare_syndrome_decoder(codec.layers[0])
    events = []
    invocations = []
    discarded = []
    live = {}

    class Decoder:
        def __init__(self, seed):
            self.inner = create(seed)

        def before(self, invocation):
            events.append(("before", invocation.call.mnemonic))
            if invocation.call.mnemonic == "idle":
                # A correction can address any live block: a logical X on b.
                yield Correction((live[0], live[1]), Operation("x", (3, 4, 5)))

        def decode(self, invocation, readouts):
            events.append(("decode", invocation.call.mnemonic))
            invocations.append(invocation)
            live.update((block.label, block) for block in invocation.outputs)
            decoded = yield from self.inner.decode(invocation, readouts)
            if invocation.call.mnemonic == "idle":
                yield Correction((live[0],), Operation("x", (0, 1, 2)))
            return decoded

        def discarded(self, blocks):
            discarded.extend(blocks)

        def close(self):
            self.inner.close()

    qsharp.init(target_profile=TargetProfile.Adaptive)
    qsharp.eval("operation idle(q : Qubit) : Unit { body intrinsic; }")
    qir = qsharp.compile(
        "{ use (a, b) = (Qubit(), Qubit()); X(a); Z(b); idle(a); [M(a), M(b)] }"
    )

    assert simulation.run_qir(
        qir, qodec=codec, decoder=lambda layer: Decoder, seed=7
    ) == [[qdk.Result.Zero, qdk.Result.One]]
    assert events == [
        (hook, invocation.call.mnemonic)
        for invocation in invocations
        for hook in ("before", "decode")
    ]
    idle = next(
        invocation for invocation in invocations if invocation.call.mnemonic == "idle"
    )
    assert idle.outputs[0].label == idle.inputs[0].label
    assert idle.outputs[0].generation == idle.inputs[0].generation + 1
    measured = [
        invocation.inputs[0]
        for invocation in invocations
        if invocation.call.mnemonic == "__quantum__qis__m__body"
    ]
    assert [block.label for block in measured] == [0, 1]
    assert discarded[-2:] == measured


@requires_stim
def test_non_pauli_corrections_run_as_gates():
    from qdk import TargetProfile, qsharp
    from qdk.simulation.decoders import Correction, prepare_syndrome_decoder
    from qdk.simulation._qodec.quantum_operations import Operation

    codec = qodec.Qodec.load(str(FIXTURES / "repetition3.qodec.yaml"))
    create = prepare_syndrome_decoder(codec.layers[0])
    live = {}

    class Decoder:
        def __init__(self, seed):
            self.inner = create(seed)

        def decode(self, invocation, readouts):
            live.update((block.label, block) for block in invocation.outputs)
            decoded = yield from self.inner.decode(invocation, readouts)
            if invocation.call.mnemonic == "__quantum__qis__z__body":
                # A transversal CX from a to b.
                for qubit in range(3):
                    yield Correction(
                        (live[0], live[1]), Operation("cx", (qubit, qubit + 3))
                    )
            return decoded

        def close(self):
            self.inner.close()

    qsharp.init(target_profile=TargetProfile.Adaptive)
    qir = qsharp.compile(
        "{ use (a, b) = (Qubit(), Qubit()); X(a); Z(b); [M(a), M(b)] }"
    )

    assert simulation.run_qir(
        qir, qodec=codec, decoder=lambda layer: Decoder, seed=7
    ) == [[qdk.Result.One, qdk.Result.One]]


@requires_stim
@pytest.mark.parametrize(
    "failure, message",
    [
        ("stale", "not live"),
        ("out_of_range", "out of range"),
    ],
)
def test_failed_corrections_are_closed_without_acknowledgement(failure, message):
    from dataclasses import replace

    from qdk.simulation.decoders import Correction, Decoded
    from qdk.simulation._qodec.quantum_operations import Operation

    acknowledged = []
    closed = []

    class Decoder:
        def decode(self, invocation, readouts):
            reference = invocation.outputs[0]
            if failure == "stale":
                reference = replace(reference, generation=reference.generation - 1)
            target = 3 if failure == "out_of_range" else 0
            try:
                reply = yield Correction((reference,), Operation("x", (target,)))
                acknowledged.append(reply)
                return Decoded(())
            finally:
                closed.append(True)

        def close(self):
            pass

    with pytest.raises(ValueError, match=message):
        simulation.run_qir(
            qasm("qubit target; bit readout = measure target;"),
            qodec=qodec.Qodec.load(str(FIXTURES / "repetition3.qodec.yaml")),
            decoder=lambda layer: lambda seed: Decoder(),
            seed=7,
            on_shot_failure="raise",
        )
    assert acknowledged == []
    assert closed == [True]


@requires_stim
@pytest.mark.parametrize("simulator_type", ["cpu", "clifford"])
def test_seeded_noise_replays_with_independent_shots(simulator_type):
    program = qasm("qubit[1] qs; x qs[0]; bit[1] rs = measure qs;")
    codec = qodec.Qodec.load(str(FIXTURES / "repetition3.qodec.yaml"))
    noise = simulation.NoiseConfig()
    noise.x.x = 0.25

    def run(seed):
        return simulation.run_qir(
            program,
            shots=40,
            seed=seed,
            noise=noise,
            type=simulator_type,
            qodec=codec,
        )

    first = run(7)

    assert first == run(7)
    assert first != run(8)
    assert [qdk.Result.Zero] in first
    assert [qdk.Result.One] in first


@requires_stim
def test_nested_layers_replay_decoder_seeds_in_execution_order():
    from qdk.simulation._qodec.decoding import prepare_syndrome_decoder

    codec = nested_repetition_qodec()
    prepared_layers = []
    started = []

    def prepare_decoder(layer):
        layer_index = len(prepared_layers)
        prepared_layers.append(layer)
        create_decoder = prepare_syndrome_decoder(layer)

        def create_session(seed):
            started.append((layer_index, seed))
            return create_decoder(seed)

        return create_session

    runs = []
    for seed in (7, 7, 8):
        prepared_layers.clear()
        started.clear()
        assert (
            simulation.run_qir(
                qasm("qubit[1] qs; x qs[0]; bit[1] rs = measure qs;"),
                qodec=codec,
                decoder=prepare_decoder,
                shots=2,
                seed=seed,
            )
            == [[qdk.Result.One]] * 2
        )
        assert prepared_layers == codec.layers[:-1]
        assert sorted(index for index, _ in started) == [0, 0, 1, 1]
        runs.append(started.copy())

    assert runs[0] == runs[1]
    assert runs[0] != runs[2]
    assert len({seed for _, seed in runs[0]}) == 4


@requires_stim
def test_decoding_reduces_logical_errors_under_the_same_noise():
    from qdk.simulation.decoders import Decoded

    class RawReadoutSession:
        def decode(self, invocation, readouts):
            yield from ()
            return Decoded(
                tuple(readouts[: invocation.gadget.implements.observe_count])
            )

        def close(self):
            pass

    program = qasm("qubit[1] qs; x qs[0]; bit[1] rs = measure qs;")
    codec = qodec.Qodec.load(str(FIXTURES / "repetition3.qodec.yaml"))
    noise = simulation.NoiseConfig()
    noise.x.x = 0.1

    def logical_errors(**options):
        return simulation.run_qir(
            program, shots=1000, seed=7, noise=noise, qodec=codec, **options
        ).count([qdk.Result.Zero])

    # About 28 logical errors with decoding, and 100 without.
    corrected = logical_errors()
    uncorrected = logical_errors(decoder=lambda layer: lambda seed: RawReadoutSession())
    assert corrected < 60 < uncorrected


@requires_stim
def test_adaptive_branch_uses_decoded_not_raw_measurement():
    from qodec.gadgets import Circuit

    codec = qodec.Qodec.load(str(FIXTURES / "repetition3.qodec.yaml"))
    logical, physical = codec.layers
    # Every preparation leaves an X fault on the qubit the raw readout uses.
    logical.gadgets["prepare_z"].circuit = Circuit(
        physical.instruction_set, "R 0 1 2\nX 0", format="stim"
    )

    results = simulation.run_qir(
        qasm("""
            qubit[2] qs;
            bit[2] rs;
            rs[0] = measure qs[0];
            if (rs[0]) { x qs[1]; }
            rs[1] = measure qs[1];
        """),
        qodec=codec,
        seed=7,
    )

    assert results == [[qdk.Result.Zero, qdk.Result.Zero]]


@requires_stim
def test_nondestructive_measurement_does_not_trigger_repreparation():
    from qdk.simulation._qodec.decoding import prepare_syndrome_decoder

    codec = qodec.Qodec.load(str(FIXTURES / "repetition3.qodec.yaml"))
    logical, physical = codec.layers
    declarations = physical.instruction_set.instructions
    measurement = declarations["M"]
    declarations["M"] = qodec.Instruction(
        "M",
        inputs=measurement.inputs,
        outputs=measurement.inputs,
        action=measurement.action,
    )
    physical.instruction_set.instructions = declarations
    gadget = logical.gadgets["__quantum__qis__m__body"]
    instruction = qodec.Instruction(
        "__quantum__qis__m__body",
        inputs=gadget.implements.inputs,
        outputs=gadget.implements.inputs,
        action=gadget.implements.action,
    )
    declarations = logical.instruction_set.instructions
    declarations["__quantum__qis__m__body"] = instruction
    logical.instruction_set.instructions = declarations
    gadget.implements = instruction
    gadget.outputs = gadget.inputs
    codec.validate()
    create = prepare_syndrome_decoder(logical)
    executions = []

    class Decoder:
        def __init__(self, seed):
            self.inner = create(seed)

        def decode(self, invocation, readouts):
            executions.append(invocation.call.mnemonic)
            return (yield from self.inner.decode(invocation, readouts))

        def close(self):
            self.inner.close()

    assert simulation.run_qir(
        qasm(
            "qubit data; bit first = measure data; x data; bit second = measure data;"
        ),
        qodec=codec,
        decoder=lambda layer: Decoder,
        seed=7,
    ) == [(qdk.Result.Zero, qdk.Result.One)]
    assert executions == [
        "prepare_z",
        "__quantum__qis__m__body",
        "__quantum__qis__x__body",
        "__quantum__qis__m__body",
    ]


@requires_stim
def test_repeated_measurements_execute_fresh_gadgets():
    noise = simulation.NoiseConfig()
    noise.mresetz.x = 1

    results = simulation.run_qir(
        qasm("""
            qubit[1] qs;
            bit[2] rs;
            rs[0] = measure qs[0];
            rs[1] = measure qs[0];
        """),
        qodec=qodec.Qodec.load(str(FIXTURES / "repetition3.qodec.yaml")),
        noise=noise,
        seed=7,
    )

    assert results == [[qdk.Result.One, qdk.Result.Zero]]
