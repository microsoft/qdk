from contextlib import closing

import pytest
import qodec
from qodec.actions import Clifford, Condition, Observe, Pauli, Rotate, Stabilize
from qodec.instructions import Block, BlockOperand, Parameter


def test_action_runtime_preserves_sequential_outcomes_and_xor_guards():
    from qdk.simulation._qodec.action_runtime import prepare_actions
    from qdk.simulation._qodec.quantum_instruments import (
        Observation,
        PauliGate,
        TraceOut,
    )

    instruction = qodec.Instruction(
        "conditional",
        inputs=[BlockOperand("wire")],
        parameters=[Parameter("bit", "bit")],
        action=[
            Observe(["Z_0", "Z_0"]),
            Pauli("X_0", condition=Condition(["bit", "outcomes[1]"])),
        ],
    )
    program = prepare_actions(instruction, 1, 0, {"bit": True})
    with closing(program.run()) as requests:
        assert isinstance(next(requests), Observation)
        assert isinstance(requests.send((False,)), Observation)
        assert isinstance(requests.send((False,)), PauliGate)
        assert requests.send(()) == TraceOut((0,))
        with pytest.raises(StopIteration) as result:
            requests.send(())
        assert result.value.value == (False, False)


def test_sparse_semantic_temporary_qubits_are_compact_and_consumed():
    from qdk.simulation._qodec.action_runtime import prepare_actions
    from qdk.simulation._qodec.quantum_instruments import (
        Allocate,
        Observation,
        Stabilization,
        TraceOut,
    )

    instruction = qodec.Instruction(
        "temporary",
        inputs=[BlockOperand("wire")],
        outputs=[BlockOperand("wire")],
        action=[Stabilize(["Z_7"]), Observe(["Z_7"])],
    )
    program = prepare_actions(instruction, 1, 1, {})
    assert program.num_qubits == 2
    with closing(program.run()) as requests:
        assert next(requests) == Allocate((1,))
        step = requests.send(())
        assert isinstance(step, Stabilization)
        assert step.operators[0].characters == "IZ"
        assert isinstance(requests.send(()), Observation)
        assert requests.send((False,)) == TraceOut((1,))
        with pytest.raises(StopIteration) as result:
            requests.send(())
        assert result.value.value == (False,)


@pytest.mark.parametrize(
    "actions",
    [
        [Observe(["Z_7"])],
        [Stabilize(["Z_7"], condition=Condition(["bit"]))],
        [Stabilize(["Z_7"]), Observe(["Z_6"])],
        [Pauli("X_0", condition=Condition(["outcomes[0]"])), Observe(["Z_0"])],
    ],
)
def test_invalid_action_indices_and_guards_fail_during_preparation(actions):
    from qdk.simulation._qodec.action_runtime import prepare_actions

    instruction = qodec.Instruction(
        "invalid",
        inputs=[BlockOperand("wire")],
        outputs=[BlockOperand("wire")],
        parameters=[Parameter("bit", "bit")],
        action=actions,
    )
    with pytest.raises(ValueError):
        prepare_actions(instruction, 1, 1, {"bit": False})


def test_pauli_and_rotation_parameters_keep_their_full_signed_operator():
    from qdk.simulation._qodec.action_runtime import prepare_actions
    from qdk.simulation._qodec.quantum_instruments import Observation, PauliRotation

    instruction = qodec.Instruction(
        "parameterized",
        inputs=[BlockOperand("pair")],
        outputs=[BlockOperand("pair")],
        parameters=[Parameter("operator", "pauli"), Parameter("theta", "number")],
        action=[Rotate("operator", "theta"), Observe(["operator"])],
    )
    program = prepare_actions(instruction, 2, 2, {"operator": "-X_0 Y_1", "theta": 0.7})
    with closing(program.run()) as requests:
        rotation = next(requests)
        assert isinstance(rotation, PauliRotation)
        assert rotation.operator.characters == "XY" and rotation.operator.phase == -1
        assert rotation.angle == 0.7
        assert isinstance(requests.send(()), Observation)
        with pytest.raises(StopIteration) as result:
            requests.send((True,))
        assert result.value.value == (True,)


@pytest.mark.parametrize("bit", [False, True])
def test_unless_guard_has_even_parity_semantics(bit):
    from qdk.simulation._qodec.action_runtime import prepare_actions
    from qdk.simulation._qodec.quantum_instruments import PauliGate

    instruction = qodec.Instruction(
        "unless",
        inputs=[BlockOperand("wire")],
        outputs=[BlockOperand("wire")],
        parameters=[Parameter("bit", "bit")],
        action=[Pauli("X_0", condition=Condition(["bit"], invert=True))],
    )
    requests = prepare_actions(instruction, 1, 1, {"bit": bit}).run()
    with closing(requests):
        if bit:
            with pytest.raises(StopIteration):
                next(requests)
        else:
            assert isinstance(next(requests), PauliGate)


def test_clifford_includes_previously_introduced_temporary_indices():
    from qdk.simulation._qodec.action_runtime import prepare_actions
    from qdk.simulation._qodec.quantum_instruments import CliffordGate

    instruction = qodec.Instruction(
        "temporary_h",
        inputs=[BlockOperand("wire")],
        outputs=[BlockOperand("wire")],
        action=[Stabilize(["Z_7"]), Clifford({"X_7": "Z_7", "Z_7": "X_7"})],
    )
    requests = prepare_actions(instruction, 1, 1, {}).run()
    with closing(requests):
        next(requests)
        requests.send(())
        gate = requests.send(())
        assert isinstance(gate, CliffordGate)
        assert gate.operator.image_z(1).characters == "IX"


@pytest.mark.parametrize("source", ["-X_0", "Y_0", "X_0 Z_1", "I"])
def test_action_clifford_keys_must_be_positive_individual_generators(source):
    from qdk.simulation._qodec.action_runtime import prepare_actions

    instruction = qodec.Instruction(
        "invalid_clifford", action=[Clifford({source: "X_0"})]
    )
    with pytest.raises(ValueError, match="generator"):
        prepare_actions(instruction, 2, 2, {})


_ACTIONS_ISA = qodec.InstructionSet(
    "actions",
    blocks=[Block("pair", 2), Block("wire", 1)],
    instructions=[
        qodec.Instruction(
            "prepare_pair",
            outputs=[BlockOperand("pair")],
            action=[Stabilize(["Z_0", "Z_1"])],
        ),
        qodec.Instruction(
            "flip_first",
            inputs=[BlockOperand("pair")],
            outputs=[BlockOperand("pair")],
            action=[Pauli("X_0")],
        ),
        qodec.Instruction(
            "joint",
            inputs=[BlockOperand("pair")],
            outputs=[BlockOperand("pair")],
            action=[
                Stabilize(["Z_7"]),
                Clifford({"X_0": "X_0 X_7", "Z_7": "Z_0 Z_7"}),
                Observe(["Z_7"]),
                Pauli("X_1", condition=Condition(["outcomes[0]"])),
            ],
        ),
        qodec.Instruction(
            "measure_pair",
            inputs=[BlockOperand("pair")],
            action=[Observe(["Z_0", "Z_1"])],
        ),
        qodec.Instruction("zeros_and_ones", action=[Observe(["I", "-I", "I"])]),
        qodec.Instruction("status", flags=["reject"]),
        qodec.Instruction(
            "prepare", outputs=[BlockOperand("wire")], action=[Stabilize(["Z_0"])]
        ),
        qodec.Instruction(
            "measure",
            inputs=[BlockOperand("wire")],
            outputs=[BlockOperand("wire")],
            action=[Observe(["Z_0"])],
        ),
        qodec.Instruction(
            "consume", inputs=[BlockOperand("wire")], action=[Pauli("X_0")]
        ),
        qodec.Instruction(
            "mzzz",
            inputs=[BlockOperand("wire", is_variadic=True)],
            outputs=[BlockOperand("wire", is_variadic=True)],
            action=[Observe(["-Z_0 Z_1 Z_2"])],
        ),
        qodec.Instruction(
            "probe",
            inputs=[BlockOperand("wire")],
            outputs=[BlockOperand("wire")],
            parameters=[Parameter("theta", "number")],
            action=[Stabilize(["Z_7"]), Rotate("Y_7", "theta"), Observe(["Z_7"])],
        ),
    ],
)


def _ptr(index):
    return f"ptr inttoptr (i64 {index} to ptr)"


def _actions_program(calls, qubits, results):
    """A QIR program of ``calls``, each a callee and its arguments, that records
    ``results`` results."""
    body = "".join(
        f"  call void @{callee}({', '.join(arguments)})\n"
        for callee, arguments in calls
    )
    declarations = "".join(
        f"declare void @{callee}"
        f"({', '.join(argument.split(' ')[0] for argument in arguments)})\n"
        for callee, arguments in dict(calls).items()
    )
    records = "".join(
        f"  call void @__quantum__rt__result_record_output({_ptr(index)}, ptr null)\n"
        for index in range(results)
    )
    return f"""
define void @main() #0 {{
{body}  call void @__quantum__rt__array_record_output(i64 {results}, ptr null)
{records}  ret void
}}
{declarations}declare void @__quantum__rt__array_record_output(i64, ptr)
declare void @__quantum__rt__result_record_output(ptr, ptr)
attributes #0 = {{ "entry_point" "qir_profiles"="adaptive_profile" "required_num_qubits"="{qubits}" "required_num_results"="{results}" }}
"""


@pytest.mark.parametrize("simulator_type", ["clifford", "cpu"])
@pytest.mark.parametrize(
    "calls, qubits, expected",
    [
        # A temporary qubit, a Clifford, and a guard on a two-qubit block.
        (
            [
                ("prepare_pair", [_ptr(0)]),
                ("flip_first", [_ptr(0)]),
                ("joint", [_ptr(0), _ptr(0)]),
                ("measure_pair", [_ptr(0), _ptr(1), _ptr(2)]),
            ],
            1,
            [True, True, True],
        ),
        # Identity observations and ideal flags need no qubits.
        ([("zeros_and_ones", [_ptr(0), _ptr(1), _ptr(2)])], 0, [False, True, False]),
        ([("status", [_ptr(0)])], 0, [False]),
        # A variadic observation binds its width when called.
        (
            [
                ("prepare", [_ptr(0)]),
                ("prepare", [_ptr(1)]),
                ("prepare", [_ptr(2)]),
                ("mzzz", [_ptr(0), _ptr(1), _ptr(2), _ptr(0)]),
            ],
            3,
            [True],
        ),
        # A parameterized action reserves its literal temporary qubit.
        (
            [("prepare", [_ptr(0)]), ("probe", ["double 0.0", _ptr(0), _ptr(0)])],
            1,
            [False],
        ),
        # An explicit preparation recreates a consumed block.
        (
            [
                ("prepare", [_ptr(0)]),
                ("consume", [_ptr(0)]),
                ("prepare", [_ptr(0)]),
                ("measure", [_ptr(0), _ptr(0)]),
            ],
            1,
            [False],
        ),
    ],
)
def test_physical_actions_run_noiselessly_through_run_qir(
    simulator_type, calls, qubits, expected
):
    from qdk import Result
    from qdk.simulation import run_qir

    results = run_qir(
        _actions_program(calls, qubits, len(expected)),
        shots=3,
        seed=7,
        type=simulator_type,
        qodec=qodec.Qodec([qodec.Layer(_ACTIONS_ISA)]),
        on_shot_failure="raise",
    )
    assert results == [[Result.One if bit else Result.Zero for bit in expected]] * 3
