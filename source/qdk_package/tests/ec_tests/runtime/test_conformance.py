from . import FIXTURES

import pytest
import qodec

from qdk import Result
from qdk.simulation import run_qir
from ec_tests.testing.optional import requires_stim


def program(calls):
    """QIR that makes each call of ``calls``, an instruction's mnemonic and
    its number of results, on block 0, and records every result."""
    body = []
    declarations = {}
    results = 0
    for mnemonic, count in calls:
        arguments = ["ptr null"] + [
            f"ptr inttoptr (i64 {results + index} to ptr)" for index in range(count)
        ]
        results += count
        declarations[mnemonic] = ", ".join(["ptr"] * len(arguments))
        body.append(f"call void @{mnemonic}({', '.join(arguments)})")
    body.append(
        f"call void @__quantum__rt__array_record_output(i64 {results}, ptr null)"
    )
    body += [
        "call void @__quantum__rt__result_record_output("
        f"ptr inttoptr (i64 {index} to ptr), ptr null)"
        for index in range(results)
    ]
    calls = "\n".join(body)
    declared = "\n".join(
        f"declare void @{name}({types})" for name, types in declarations.items()
    )
    return f"""
        define void @main() #0 {{
          {calls}
          ret void
        }}
        {declared}
        declare void @__quantum__rt__array_record_output(i64, ptr)
        declare void @__quantum__rt__result_record_output(ptr, ptr)
        attributes #0 = {{ "entry_point" "qir_profiles"="adaptive_profile" "required_num_qubits"="1" "required_num_results"="{results}" }}
    """


def run_calls(codec, calls, shots=3, **options):
    """The distinct records, as bits, of ``shots`` runs of ``calls``."""
    return {
        tuple(result == Result.One for result in shot)
        for shot in run_qir(
            program(calls),
            shots=shots,
            seed=7,
            qodec=codec,
            on_shot_failure="raise",
            **options,
        )
    }


@requires_stim
@pytest.mark.parametrize("basis", ["x", "z"])
def test_published_steane_preparation_and_measurement(basis):
    codec = qodec.Qodec.load(FIXTURES / "steane/qodec.yaml")
    records = run_calls(codec, [(f"prepare_{basis}", 0), (f"measure_{basis}", 1)])
    assert records == {(False,)}


@requires_stim
def test_published_steane_flagged_round_and_basis_transport():
    codec = qodec.Qodec.load(FIXTURES / "steane/qodec.yaml")
    records = run_calls(
        codec, [("prepare_z", 0), ("idle_ft", 6), ("h", 0), ("measure_x", 1)]
    )
    assert records == {(False,) * 7}


@requires_stim
@pytest.mark.parametrize("basis", ["x", "z"])
def test_published_c4_preparation_with_explicit_frame(basis):
    codec = qodec.Qodec.load(FIXTURES / "c4c6/qodec.yaml").slice(1, 3)
    records = run_calls(
        codec, [(f"prepare_{basis}_all", 1), (f"measure_{basis}_all", 2)]
    )
    assert records == {(False, False, False)}


@requires_stim
@pytest.mark.parametrize("basis", ["x", "z"])
def test_published_c4c6_preparation_and_readout(basis):
    from qdk.simulation.decoders import prepare_frame_decoder

    codec = qodec.Qodec.load(FIXTURES / "c4c6/qodec.yaml")
    records = run_calls(
        codec,
        [(f"prepare_{basis}_all", 1), (f"measure_{basis}_all", 2)],
        decoder=prepare_frame_decoder,
    )
    assert records == {(False, False, False)}


@requires_stim
@pytest.mark.parametrize("gate", ["mul_u", "mul_u_sq"])
def test_c4_clifford_frame_transport_includes_stabilizer_signs(gate):
    from qdk.simulation.decoders import prepare_frame_decoder

    codec = qodec.Qodec.load(FIXTURES / "c4c6/qodec.yaml").slice(1, 3)
    records = run_calls(
        codec,
        [("prepare_x_all", 1), (gate, 0), ("measure_x_all", 2)],
        decoder=prepare_frame_decoder,
    )
    assert records == {(False, False, False)}


@requires_stim
def test_published_c4c6_teleportation_preserves_the_prepared_state():
    from qdk.simulation.decoders import prepare_frame_decoder

    codec = qodec.Qodec.load(FIXTURES / "c4c6/qodec.yaml")
    records = run_calls(
        codec,
        [("prepare_z_all", 1), ("idle", 0), ("measure_z_all", 2)],
        decoder=prepare_frame_decoder,
    )
    assert records == {(False, False, False)}


@requires_stim
def test_supplied_code_switch_preserves_a_logical_superposition():
    from qodec.actions import Clifford, Observe, Stabilize
    from qodec.gadgets import Circuit, Encoding
    from qodec.instructions import Block, BlockOperand

    target = (
        qodec.Qodec.load(str(FIXTURES / "repetition3.qodec.yaml"))
        .layers[-1]
        .instruction_set
    )
    declarations = target.instructions
    wire = BlockOperand("qubit")
    declarations["H"] = qodec.Instruction(
        "H",
        inputs=[wire],
        outputs=[wire],
        action=[Clifford({"X_0": "Z_0", "Z_0": "X_0"})],
    )
    target.instructions = declarations
    small = qodec.Code("small", ["Z_0 Z_1"], ["X_0 X_1"], ["Z_0"])
    large = qodec.Code("large", ["Z_0 Z_1", "Z_1 Z_2"], ["X_0 X_1 X_2"], ["Z_0"])
    prepare = qodec.Instruction(
        "prepare_plus", outputs=[BlockOperand("small")], action=[Stabilize(["X_0"])]
    )
    grow = qodec.Instruction(
        "grow", inputs=[BlockOperand("small")], outputs=[BlockOperand("large")]
    )
    measure = qodec.Instruction(
        "measure_x", inputs=[BlockOperand("large")], action=[Observe(["X_0"])]
    )
    source = qodec.InstructionSet(
        "switching",
        blocks=[Block("small", 1), Block("large", 1)],
        instructions=[prepare, grow, measure],
    )
    initial = Encoding(small, support=["0", "1"])
    expanded = Encoding(large, support=["0", "1", "2"])
    switching = qodec.Layer(
        source,
        codes={"small": small, "large": large},
        gadgets=[
            qodec.Gadget(
                prepare,
                Circuit(target, "R 0 1\nH 0\nCX 0 1", format="stim"),
                outputs=[initial],
                checks=[["out[0].stabilizers[0]"]],
            ),
            qodec.Gadget(
                grow,
                Circuit(target, "R 2\nCX 1 2", format="stim"),
                inputs=[initial],
                outputs=[expanded],
                checks=[
                    ["in[0].stabilizers[0]", "out[0].stabilizers[0]"],
                    ["out[0].stabilizers[1]"],
                ],
            ),
            qodec.Gadget(
                measure,
                Circuit(target, "H 0 1 2\nM 0 1 2", format="stim"),
                inputs=[expanded],
                readouts=[["circuit.readouts[0:3]", "in[0].x[0]"]],
            ),
        ],
    )
    # A program's qubits need an instruction set with one block type, so a
    # layer on top runs the switch on one qubit.
    qubit = BlockOperand("qubit")
    top = qodec.InstructionSet(
        "top",
        blocks=[Block("qubit", 1)],
        instructions=[
            qodec.Instruction("prepare_plus", outputs=[qubit], action=prepare.action),
            qodec.Instruction("measure_x", inputs=[qubit], action=measure.action),
        ],
    )
    unencoded = qodec.Code("qubit", [], ["X_0"], ["Z_0"])
    switched = Encoding(unencoded, support=["0"], block_types=["large"])
    codec = qodec.Qodec(
        [
            qodec.Layer(
                top,
                codes={"qubit": unencoded},
                gadgets=[
                    qodec.Gadget(
                        top.instructions["prepare_plus"],
                        Circuit(
                            source,
                            "[{prepare_plus: [0]}, {grow: [0]}]",
                            format="yaml",
                        ),
                        outputs=[switched],
                    ),
                    qodec.Gadget(
                        top.instructions["measure_x"],
                        Circuit(source, "[{measure_x: [0]}]", format="yaml"),
                        inputs=[switched],
                        readouts=[["circuit.readouts[0]", "in[0].x[0]"]],
                    ),
                ],
            ),
            switching,
            qodec.Layer(target),
        ]
    )
    assert run_calls(codec, [("prepare_plus", 0), ("measure_x", 1)], 20) == {(False,)}


def test_temporary_ancilla_channel_preserves_the_unmeasured_subspace():
    from math import pi

    from qodec.actions import Observe, Rotate, Stabilize
    from qodec.instructions import Block, BlockOperand

    operand = BlockOperand("pair")
    isa = qodec.InstructionSet(
        "joint_measurement",
        blocks=[Block("pair", 2)],
        instructions=[
            qodec.Instruction(
                "prepare_plus", outputs=[operand], action=[Stabilize(["X_0", "X_1"])]
            ),
            qodec.Instruction(
                "both_one",
                inputs=[operand],
                outputs=[operand],
                action=[
                    Stabilize(["Z_7"]),
                    Rotate("Y_7", pi / 4),
                    Rotate("Z_0 Y_7", -pi / 4),
                    Rotate("Z_1 Y_7", -pi / 4),
                    Rotate("Z_0 Z_1 Y_7", pi / 4),
                    Observe(["Z_7"]),
                ],
            ),
            qodec.Instruction(
                "measure_xx", inputs=[operand], action=[Observe(["X_0 X_1"])]
            ),
        ],
    )
    shots = run_qir(
        program([("prepare_plus", 0), ("both_one", 1), ("measure_xx", 1)]),
        shots=2000,
        seed=7,
        type="cpu",
        qodec=qodec.Qodec([qodec.Layer(isa)]),
    )
    unmeasured = [xx for both_one, xx in shots if both_one == Result.Zero]

    # From |++>, both_one reports One with probability 1/4. Otherwise it
    # leaves (|00> + |01> + |10>) / sqrt(3), where XX = +1 with probability
    # 5/6; a decohered mixture of the three would give 1/2.
    assert abs(1 - len(unmeasured) / len(shots) - 0.25) < 0.05
    assert abs(unmeasured.count(Result.Zero) / len(unmeasured) - 5 / 6) < 0.05
