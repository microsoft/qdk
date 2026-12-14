import math

import pytest
import qodec
import qdk.openqasm
from qdk import Result
from qdk.simulation import NoiseConfig, run_qir
from qdk.simulation.decoders import Decoded, prepare_syndrome_decoder

from . import (
    FIXTURES,
    decode_gadget,
    invocation_for,
    repetition_code_with_x_circuit,
)
from ec_tests.testing.optional import requires_stim

_MEASURE = "__quantum__qis__m__body"

_FIVE_X = """
    include "stdgates.inc";
    qubit[5] data;
    for int target in [0:4] { x data[target]; }
    bit[5] readout = measure data;
"""


def _repetition_code():
    return qodec.Qodec.load(str(FIXTURES / "repetition3.qodec.yaml"))


def _qasm(source):
    return qdk.openqasm.compile(source, target_profile=qdk.TargetProfile.Adaptive)


def _run(source, codec=None, **options):
    """Run an OpenQASM ``source`` on ``codec``, the repetition fixture by default."""
    return run_qir(
        _qasm(source),
        qodec=_repetition_code() if codec is None else codec,
        **options,
    )


@pytest.fixture(params=["syndrome", "deq"])
def record_decoder(request):
    if request.param == "syndrome":
        return prepare_syndrome_decoder
    pytest.importorskip("deq")
    pytest.importorskip("deq_runtime")
    from qdk.simulation.decoders import prepare_deq_decoder

    return prepare_deq_decoder


@requires_stim
def test_seeded_noisy_shots_are_reproducible_and_rarely_fail():
    noise = NoiseConfig()
    noise.x.x = 0.01
    first = _run(_FIVE_X, shots=1000, noise=noise, seed=7)
    assert first == _run(_FIVE_X, shots=1000, noise=noise, seed=7)
    assert len(first) == 1000
    assert all(len(shot) == 5 for shot in first)
    assert sum(any(bit == Result.Zero for bit in shot) for shot in first) < 20


@requires_stim
@pytest.mark.parametrize(
    "control,target", [(False, False), (False, True), (True, False), (True, True)]
)
@pytest.mark.parametrize(
    "fault",
    [
        "II",
        "IX",
        "IY",
        "IZ",
        "XI",
        "XX",
        "XY",
        "XZ",
        "YI",
        "YX",
        "YY",
        "YZ",
        "ZI",
        "ZX",
        "ZY",
        "ZZ",
    ],
)
def test_logical_cnot_applies_correlated_noise(control, target, fault):
    from qodec.actions import Clifford
    from qodec.gadgets import Circuit, Encoding
    from qodec.instructions import BlockOperand

    codec = _repetition_code()
    layer, physical = codec.layers
    operand = BlockOperand("repetition3")
    declaration = qodec.Instruction(
        "__quantum__qis__cx__body",
        inputs=[operand, operand],
        outputs=[operand, operand],
        action=[Clifford({"X_0": "X_0 X_1", "Z_1": "Z_0 Z_1"})],
    )
    declarations = layer.instruction_set.instructions
    declarations[declaration.mnemonic] = declaration
    layer.instruction_set.instructions = declarations
    code = layer.codes["repetition3"]
    encodings = [
        Encoding(code, support=[str(index) for index in range(start, start + 3)])
        for start in (0, 3)
    ]
    gadgets = layer.gadgets
    gadgets[declaration.mnemonic] = qodec.Gadget(
        declaration,
        Circuit(physical.instruction_set, "CX 0 3 1 4 2 5", format="stim"),
        inputs=encodings,
        outputs=encodings,
    )
    layer.gadgets = gadgets
    noise = NoiseConfig()
    if fault != "II":
        noise.cx.set_pauli_noise(fault, 1.0)
    gates = ("x data[0];" if control else "") + ("x data[1];" if target else "")
    results = _run(
        f"""
        include "stdgates.inc"; qubit[2] data;
        {gates} cx data[0], data[1];
        bit[2] readout = measure data;
        """,
        codec,
        shots=2,
        noise=noise,
        seed=7,
        on_shot_failure="raise",
    )
    # Each physical CX faults after it acts, so a block's X or Y fault is a
    # logical X that flips its readout.
    flips = [pauli in "XY" for pauli in fault]
    expected = [control ^ flips[0], control ^ target ^ flips[1]]
    assert results == [[Result.One if bit else Result.Zero for bit in expected]] * 2


def _reset_noise(fault, probability=1.0):
    noise = NoiseConfig()
    if fault is not None:
        setattr(noise.mresetz, fault, probability)
    return noise


_RESET_PROGRAM = """{
    use q = Qubit();
    X(q);
    let first = MResetZ(q);
    X(q);
    [first, MResetZ(q)]
}"""


@requires_stim
@pytest.mark.parametrize("fault", [None, "x", "y", "z"])
@pytest.mark.parametrize("program", ["measure", "reset"])
@pytest.mark.parametrize("syndrome_measuring_x", [False, True])
def test_reset_noise_follows_each_preparation(fault, program, syndrome_measuring_x):
    from qdk import TargetProfile, qsharp

    codec = (
        repetition_code_with_x_circuit("X 0 1 2\nR 3\nCX 0 3\nM 3")
        if syndrome_measuring_x
        else _repetition_code()
    )
    if program == "measure":
        qir = _qasm(
            'include "stdgates.inc"; qubit data; x data; bit readout = measure data;'
        )
    else:
        qsharp.init(target_profile=TargetProfile.Adaptive)
        qir = qsharp.compile(_RESET_PROGRAM)
    results = run_qir(
        qir,
        shots=3,
        noise=_reset_noise(fault),
        seed=7,
        qodec=codec,
        on_shot_failure="raise",
    )
    # An X or Y fault on every reset of a code block prepares logical |1>.
    readout = Result.Zero if fault in ("x", "y") else Result.One
    expected = readout if program == "measure" else [readout, readout]
    assert results == [expected] * 3


@requires_stim
@pytest.mark.parametrize("fault", ["x", "y", "z"])
def test_discarded_qubits_are_reset_without_reset_noise(fault):
    # The X gadget reuses its discarded ancilla without preparing it, so a
    # noisy reset on discard would flip two data qubits.
    codec = repetition_code_with_x_circuit("X 0 1 2\nCX 3 0 3 1\nM 3")
    results = _run(
        'include "stdgates.inc"; qubit data; x data; x data; bit readout = measure data;',
        codec,
        shots=3,
        noise=_reset_noise(fault),
        seed=7,
        on_shot_failure="raise",
    )
    assert results == [Result.One if fault in ("x", "y") else Result.Zero] * 3


@requires_stim
@pytest.mark.parametrize("table", ["mresetz", "mz"])
def test_measurement_noise_samples_mresetz_after_measurements(table):
    # mresetz flips the prepared data, and the ancilla after its measurement,
    # which the CXs spread to two data qubits; a decoder corrects the third.
    # mz is never sampled.
    codec = repetition_code_with_x_circuit(
        "X 0 1 2\nM 3\nCX 3 0 3 1", non_destructive_measurement=True
    )
    noise = NoiseConfig()
    getattr(noise, table).x = 1.0
    results = _run(
        'include "stdgates.inc"; qubit data; x data; bit readout = measure data;',
        codec,
        shots=3,
        noise=noise,
        seed=7,
        on_shot_failure="raise",
    )
    assert results == [Result.One] * 3


def test_native_noise_maps_measurement_noise_without_mutating_the_config():
    from qdk.simulation._qodec.circuit_trace import _native_noise

    noise = NoiseConfig()
    noise.mresetz.x = 0.1
    noise.mz.z = 0.2
    noise.cx.set_pauli_noise("XZ", 0.3)
    native = _native_noise(noise)
    assert native is not None and native is not noise
    assert (native.mz.x, native.mz.z) == (0.1, 0.0)
    assert (native.mresetz.x, native.cx.xz) == (0.1, 0.3)
    assert (noise.mz.x, noise.mz.z) == (0.0, 0.2)
    assert _native_noise(None) is None


def _assert_logical_failure_rate(failures, shots, probability):
    # A repetition-3 readout fails when a majority of its code qubits flip.
    expected_rate = 3 * probability**2 - 2 * probability**3
    deviation = math.sqrt(shots * expected_rate * (1 - expected_rate))
    assert abs(failures - shots * expected_rate) < 5 * deviation


@requires_stim
def test_reset_noise_has_the_expected_logical_failure_rate():
    probability = 0.2
    shots = 10_000
    results = _run(
        'include "stdgates.inc"; qubit data; bit readout = measure data;',
        shots=shots,
        noise=_reset_noise("x", probability),
        seed=17,
    )
    assert len(results) == shots
    failures = sum(shot == Result.One for shot in results)
    _assert_logical_failure_rate(failures, shots, probability)


@requires_stim
def test_gate_noise_has_the_expected_logical_failure_rate():
    probability = 0.2
    shots = 10_000
    noise = NoiseConfig()
    noise.x.x = probability
    results = _run(
        'include "stdgates.inc"; qubit data; x data; bit readout = measure data;',
        shots=shots,
        noise=noise,
        seed=17,
    )
    assert len(results) == shots
    failures = sum(shot == Result.Zero for shot in results)
    _assert_logical_failure_rate(failures, shots, probability)


def _inverted(readouts):
    if isinstance(readouts, Exception):
        return readouts
    return tuple(None if bit is None else not bit for bit in readouts)


@requires_stim
def test_custom_decoder_hooks_run_before_each_invocation_of_each_shot():
    hooks = []
    seeds = []
    sessions = []
    closed = []

    class Session:
        def __init__(self, inner):
            self.inner = inner

        def before(self, invocation):
            hooks.append(invocation.call.mnemonic)
            yield from ()

        def decode(self, invocation, readouts):
            decoded = yield from self.inner.decode(invocation, readouts)
            return Decoded(_inverted(decoded.outcomes), decoded.flags)

        def close(self):
            self.inner.close()
            closed.append(self)

    class Factory:
        def __init__(self, layer):
            self.inner = prepare_syndrome_decoder(layer)

        def __call__(self, seed):
            seeds.append(seed)
            session = Session(self.inner(seed))
            sessions.append(session)
            return session

        def prepare_batch(self):
            return Session(self.inner.prepare_batch())

    results = _run(
        'include "stdgates.inc"; qubit data; x data; bit readout = measure data;',
        shots=8,
        seed=19,
        decoder=Factory,
    )
    assert results == [Result.Zero] * 8
    # A session that needs its hooks can't share decodings between shots.
    assert hooks == ["prepare_z", "__quantum__qis__x__body", _MEASURE] * 8
    assert len(set(seeds)) == 8
    assert len(sessions) == 8
    assert {id(session) for session in sessions} <= {id(session) for session in closed}


@requires_stim
@pytest.mark.parametrize("table", [True, False])
def test_batch_decoder_factories_share_decodings_between_shots(table):
    from qdk.simulation.decoders import ReadoutTable

    prepared = []
    sessions = []
    shot_sessions = []
    closed = []

    class InvertedReadouts:
        def __init__(self, inner):
            self.inner = inner

        def decode_batch(self, readouts, seeds):
            return [_inverted(row) for row in self.inner.decode_batch(readouts, seeds)]

    class Session:
        def __init__(self, inner):
            self.inner = inner
            sessions.append(self)

        def decode(self, invocation, readouts):
            decoded = yield from self.inner.decode(invocation, readouts)
            return Decoded(_inverted(decoded.outcomes), decoded.flags)

        def prepare_readouts(self, invocation, count):
            prepared.append(invocation.call.mnemonic)
            readouts = self.inner.prepare_readouts(invocation, count)
            if readouts is None:
                return None
            if table:
                return ReadoutTable(tuple(_inverted(row) for row in readouts.values))
            return InvertedReadouts(readouts)

        def close(self):
            self.inner.close()
            closed.append(self)

    class Factory:
        def __init__(self, layer):
            self.inner = prepare_syndrome_decoder(layer)

        def __call__(self, seed):
            session = Session(self.inner(seed))
            shot_sessions.append(session)
            return session

        def prepare_batch(self):
            return Session(self.inner.prepare_batch())

    results = _run(
        'include "stdgates.inc"; qubit data; x data; bit readout = measure data;',
        shots=20,
        seed=19,
        decoder=Factory,
    )
    assert results == [Result.Zero] * 20
    assert prepared == [_MEASURE]
    # Only a readout table decodes terminal records without a shot's session.
    assert len(shot_sessions) == (0 if table else 20)
    assert {id(session) for session in closed} == {id(session) for session in sessions}


@requires_stim
def test_frame_decoder_readout_table_matches_its_sessions():
    from contextlib import closing

    from qdk.simulation.decoders import ReadoutTable, prepare_frame_decoder
    from qdk.simulation._qodec.readout_equations import InconsistentParity

    layer = _repetition_code().layers[0]
    rows = [
        tuple(bool(pattern & (1 << index)) for index in range(3))
        for pattern in range(8)
    ]
    expected = []
    for row in rows:
        with closing(prepare_frame_decoder(layer)(7)) as session:
            decode_gadget(session, layer.gadgets["prepare_z"], ())
            try:
                expected.append(
                    decode_gadget(session, layer.gadgets[_MEASURE], row).readouts
                )
            except InconsistentParity as error:
                expected.append(error)
    with closing(prepare_frame_decoder(layer).prepare_batch()) as session:
        decode_gadget(session, layer.gadgets["prepare_z"], ())
        prepared = session.prepare_readouts(invocation_for(layer.gadgets[_MEASURE]), 3)
    assert isinstance(prepared, ReadoutTable)
    actual = prepared.decode_batch(rows, [7] * 8)
    assert [(type(value), str(value)) for value in actual] == [
        (type(value), str(value)) for value in expected
    ]

    # Wrapped, the frame decoder runs in Python sessions rather than in Rust.
    def in_python(layer):
        return prepare_frame_decoder(layer)

    source = 'include "stdgates.inc"; qubit data; bit readout = measure data;'
    assert _run(source, shots=5, seed=7, decoder=in_python) == [Result.Zero] * 5
    noisy = dict(shots=200, seed=7, noise=_reset_noise("x", 0.2))
    results = _run(source, decoder=in_python, **noisy)
    assert set(results) == {Result.Zero, Result.One}
    assert results == _run(source, decoder=prepare_frame_decoder, **noisy)


def _scripted_measurements(outcomes, sessions):
    """A decoder whose measurement decodings are the next of ``outcomes``,
    raising those that are exceptions, with one session per shot."""

    def prepare(layer):
        create = prepare_syndrome_decoder(layer)

        class Session:
            def __init__(self, seed):
                self.inner = create(seed)
                sessions.append(self)

            def decode(self, invocation, readouts):
                decoded = yield from self.inner.decode(invocation, readouts)
                if invocation.gadget.implements.mnemonic != _MEASURE:
                    return decoded
                outcome = next(outcomes)
                if isinstance(outcome, Exception):
                    raise outcome
                return Decoded(outcome, decoded.flags)

            def close(self):
                self.inner.close()

        return Session

    return prepare


@requires_stim
@pytest.mark.parametrize("policy", ["raise", "discard", "retry"])
@pytest.mark.parametrize(
    "failure_name",
    ["ExecutionRejected", "ExecutionUnresolved", "InconsistentParity"],
)
def test_decoder_failures_follow_the_shot_failure_policy_in_order(policy, failure_name):
    from qdk.simulation._qodec import protocols, readout_equations

    failure_type = {
        "ExecutionRejected": protocols.ExecutionRejected,
        "ExecutionUnresolved": protocols.ExecutionUnresolved,
        "InconsistentParity": readout_equations.InconsistentParity,
    }[failure_name]
    outcomes = iter([(True,), failure_type("failed second shot"), (False,), (True,)])
    sessions = []

    def run():
        return _run(
            'include "stdgates.inc"; qubit data; bit readout = measure data;',
            shots=3,
            seed=7,
            decoder=_scripted_measurements(outcomes, sessions),
            on_shot_failure=policy,
        )

    if policy == "raise":
        with pytest.raises(failure_type, match="failed second shot"):
            run()
        assert len(sessions) == 2
    elif policy == "discard":
        assert run() == [Result.One, Result.Zero]
        assert len(sessions) == 3
    else:
        assert run() == [Result.One, Result.Zero, Result.One]
        assert len(sessions) == 4


@requires_stim
@pytest.mark.parametrize("outcomes", [(), (False, False)])
def test_decoder_outputs_must_match_the_instruction(outcomes):
    from itertools import repeat

    with pytest.raises(ValueError, match="wrong number of readouts"):
        _run(
            'include "stdgates.inc"; qubit data; bit readout = measure data;',
            shots=3,
            seed=7,
            decoder=_scripted_measurements(repeat(outcomes), []),
        )


@requires_stim
@pytest.mark.parametrize(
    "entry,message", [((), "too short"), ((False, False), "wrong number of readouts")]
)
def test_readout_table_entries_must_match_the_instruction(entry, message):
    from qdk.simulation.decoders import ReadoutTable

    class Session:
        def __init__(self, inner):
            self.inner = inner

        def decode(self, invocation, readouts):
            return (yield from self.inner.decode(invocation, readouts))

        def prepare_readouts(self, invocation, count):
            return ReadoutTable((entry,) * (1 << count))

        def close(self):
            self.inner.close()

    class Factory:
        def __init__(self, layer):
            self.inner = prepare_syndrome_decoder(layer)

        def __call__(self, seed):
            return self.inner(seed)

        def prepare_batch(self):
            return Session(self.inner.prepare_batch())

    with pytest.raises(ValueError, match=message):
        _run(
            'include "stdgates.inc"; qubit data; bit readout = measure data;',
            shots=3,
            seed=7,
            decoder=Factory,
        )


@requires_stim
def test_unknown_decoder_outcomes_leave_the_shot_unresolved():
    from itertools import repeat

    from qdk.simulation.decoders import ExecutionUnresolved

    source = 'include "stdgates.inc"; qubit data; bit readout = measure data;'
    with pytest.raises(ExecutionUnresolved):
        _run(
            source,
            shots=3,
            seed=7,
            decoder=_scripted_measurements(repeat((None,)), []),
            on_shot_failure="raise",
        )
    assert (
        _run(
            source,
            shots=3,
            seed=7,
            decoder=_scripted_measurements(repeat((None,)), []),
        )
        == []
    )


@pytest.mark.parametrize(
    "decoder_name",
    ["syndrome", pytest.param("frame", marks=requires_stim)],
)
def test_prepared_decoder_rejects_unknown_or_mismatched_inputs(decoder_name):
    from contextlib import closing

    from qdk.simulation import decoders

    layer = _repetition_code().layers[0]
    factory = getattr(decoders, f"prepare_{decoder_name}_decoder")(layer)
    with closing(factory.prepare_batch()) as session:
        decode_gadget(session, layer.gadgets["prepare_z"], ())
        prepared = session.prepare_readouts(invocation_for(layer.gadgets[_MEASURE]), 3)
    assert prepared is not None
    result = prepared.decode_batch([(None, False, False)], [7])
    assert len(result) == 1
    assert isinstance(result[0], decoders.ExecutionUnresolved)
    with pytest.raises(ValueError, match="seed"):
        prepared.decode_batch([(False,) * 3], [])
    with pytest.raises(ValueError, match="width|Width"):
        prepared.decode_batch([(False,)], [7])


@requires_stim
def test_runs_are_isolated_from_later_qodec_mutation():
    codec = _repetition_code()
    measure = codec.layers[0].gadgets[_MEASURE]

    def prepare_decoder(layer):
        create = prepare_syndrome_decoder(layer)

        def session(seed):
            # Without its readouts, the measurement would decode to nothing.
            measure.readouts = []
            return create(seed)

        return session

    assert (
        _run(
            'include "stdgates.inc"; qubit data; x data; bit readout = measure data;',
            codec,
            shots=2,
            seed=7,
            decoder=prepare_decoder,
            on_shot_failure="raise",
        )
        == [Result.One] * 2
    )
    assert codec.layers[0].gadgets[_MEASURE].readouts == []


@requires_stim
def test_gadgets_with_intermediate_syndrome_measurements_run():
    codec = repetition_code_with_x_circuit("X 0 1 2\nR 3\nCX 0 3\nM 3")
    assert (
        _run(
            'include "stdgates.inc"; qubit data; x data; bit readout = measure data;',
            codec,
            shots=5,
            seed=7,
            on_shot_failure="raise",
        )
        == [Result.One] * 5
    )


@requires_stim
def test_mixed_reordered_and_repeated_output_records(record_decoder):
    qir = """
        %Qubit = type opaque
        %Result = type opaque
        define void @main() #0 {
            call void @__quantum__qis__x__body(%Qubit* null)
            call void @__quantum__qis__m__body(%Qubit* null, %Result* null)
            call void @__quantum__qis__m__body(%Qubit* inttoptr (i64 1 to %Qubit*), %Result* inttoptr (i64 1 to %Result*))
            call void @__quantum__rt__tuple_record_output(i64 6, i8* null)
            call void @__quantum__rt__int_record_output(i64 42, i8* null)
            call void @__quantum__rt__result_record_output(%Result* inttoptr (i64 1 to %Result*), i8* null)
            call void @__quantum__rt__bool_record_output(i1 true, i8* null)
            call void @__quantum__rt__result_record_output(%Result* null, i8* null)
            call void @__quantum__rt__result_record_output(%Result* null, i8* null)
            call void @__quantum__rt__result_record_output(%Result* inttoptr (i64 2 to %Result*), i8* null)
            ret void
        }
        declare void @__quantum__qis__x__body(%Qubit*)
        declare void @__quantum__qis__m__body(%Qubit*, %Result*)
        declare void @__quantum__rt__tuple_record_output(i64, i8*)
        declare void @__quantum__rt__int_record_output(i64, i8*)
        declare void @__quantum__rt__bool_record_output(i1, i8*)
        declare void @__quantum__rt__result_record_output(%Result*, i8*)
        attributes #0 = { "entry_point" "qir_profiles"="adaptive_profile" "required_num_qubits"="2" "required_num_results"="3" }
    """
    expected = (42, Result.Zero, True, Result.One, Result.One, Result.Zero)
    assert run_qir(qir, shots=2, type="clifford") == [expected] * 2
    assert (
        run_qir(
            qir,
            shots=2,
            seed=7,
            qodec=_repetition_code(),
            decoder=record_decoder,
            on_shot_failure="raise",
        )
        == [expected] * 2
    )


def _unencoded_wire_qodec():
    """A qodec whose QIR gates and measurements run unencoded on physical wires."""
    from qodec.actions import Clifford, Observe, Stabilize
    from qodec.gadgets import Circuit, Encoding
    from qodec.instructions import Block, BlockOperand

    operand = BlockOperand("wire")
    actions = {
        "R": ([], [operand], [Stabilize(["Z_0"])]),
        "H": ([operand], [operand], [Clifford({"X_0": "Z_0", "Z_0": "X_0"})]),
        "CX": (
            [operand] * 2,
            [operand] * 2,
            [Clifford({"X_0": "X_0 X_1", "Z_1": "Z_0 Z_1"})],
        ),
        "M": ([operand], [], [Observe(["Z_0"])]),
    }
    logical_names = {
        "R": "prepare_z",
        "H": "__quantum__qis__h__body",
        "CX": "__quantum__qis__cx__body",
        "M": _MEASURE,
    }

    def instructions(names):
        return {
            physical: qodec.Instruction(
                names.get(physical, physical),
                inputs=inputs,
                outputs=outputs,
                action=action,
            )
            for physical, (inputs, outputs, action) in actions.items()
        }

    physical_instructions = instructions({})
    logical_instructions = instructions(logical_names)
    physical = qodec.InstructionSet(
        "physical",
        blocks=[Block("wire", 1)],
        instructions=list(physical_instructions.values()),
    )
    logical = qodec.InstructionSet(
        "logical",
        blocks=[Block("wire", 1)],
        instructions=list(logical_instructions.values()),
    )
    code = qodec.Code("wire", [], ["X_0"], ["Z_0"])
    gadgets = []
    for name, instruction in logical_instructions.items():
        width = max(len(instruction.inputs), len(instruction.outputs))
        gadgets.append(
            qodec.Gadget(
                instruction,
                Circuit(
                    physical,
                    name + " " + " ".join(str(index) for index in range(width)),
                    format="stim",
                ),
                inputs=[
                    Encoding(code, support=[str(index)])
                    for index in range(len(instruction.inputs))
                ],
                outputs=[
                    Encoding(code, support=[str(index)])
                    for index in range(len(instruction.outputs))
                ],
                readouts=[["circuit.readouts[0]"]] if instruction.observe_count else [],
            )
        )
    return qodec.Qodec(
        [
            qodec.Layer(logical, codes={"wire": code}, gadgets=gadgets),
            qodec.Layer(physical),
        ]
    )


@requires_stim
def test_entangled_measurements_stay_correlated(record_decoder):
    results = _run(
        """
        include "stdgates.inc"; qubit[2] data;
        h data[0]; cx data[0], data[1];
        bit[2] readout = measure data;
        """,
        _unencoded_wire_qodec(),
        shots=100,
        seed=7,
        decoder=record_decoder,
        on_shot_failure="raise",
    )
    assert len(results) == 100
    assert all(first == second for first, second in results)
    assert {tuple(shot) for shot in results} == {
        (Result.Zero, Result.Zero),
        (Result.One, Result.One),
    }


@requires_stim
def test_warm_thousand_shot_demo_stays_under_200_ms():
    import statistics
    import time

    codec = _repetition_code()
    qir = _qasm(_FIVE_X)
    noise = NoiseConfig()
    noise.x.x = 0.01
    run_qir(qir, shots=1, noise=noise, seed=7, qodec=codec)
    timings = []
    for _ in range(3):
        start = time.perf_counter()
        results = run_qir(qir, shots=1000, noise=noise, seed=7, qodec=codec)
        timings.append(time.perf_counter() - start)
        assert len(results) == 1000
        assert all(len(shot) == 5 for shot in results)
    assert statistics.median(timings) < 0.2, timings
