from pathlib import Path

FIXTURES = Path(__file__).with_name("fixtures")


def physical_qodec():
    """The repetition fixture's physical layer, with instructions named for QIR."""
    import qodec

    codec = qodec.Qodec.load(str(FIXTURES / "repetition3.qodec.yaml"))
    isa = codec.layers[-1].instruction_set
    names = {"R": "reset", "M": "m", "CX": "cx", "rotate_z": "rz"}
    instructions = {}
    for mnemonic, instruction in isa.instructions.items():
        name = f"__quantum__qis__{names.get(mnemonic, mnemonic.lower())}__body"
        instructions[name] = qodec.Instruction(
            name,
            description=instruction.description,
            inputs=instruction.inputs,
            outputs=instruction.outputs,
            flags=instruction.flags,
            parameters=instruction.parameters,
            action=instruction.action,
        )
    return qodec.Qodec(
        [
            qodec.Layer(
                qodec.InstructionSet(
                    isa.name, blocks=isa.blocks, instructions=instructions
                )
            )
        ]
    )


def repetition_code_with_x_circuit(source, *, non_destructive_measurement=False):
    """The repetition fixture, with ``source``, in stim, as its X gadget's circuit.

    With ``non_destructive_measurement``, the physical ``M`` keeps its qubit.
    """
    import qodec
    from qodec.actions import Observe
    from qodec.gadgets import Circuit
    from qodec.instructions import BlockOperand

    codec = qodec.Qodec.load(str(FIXTURES / "repetition3.qodec.yaml"))
    physical = codec.layers[-1].instruction_set
    if non_destructive_measurement:
        operand = BlockOperand("qubit")
        instructions = physical.instructions
        instructions["M"] = qodec.Instruction(
            "M", inputs=[operand], outputs=[operand], action=[Observe(["Z_0"])]
        )
        physical.instructions = instructions
    gadget = codec.layers[0].gadgets["__quantum__qis__x__body"]
    gadget.circuit = Circuit(physical, source, format="stim")
    return codec


def compile_qasm(source):
    """The adaptive program of an OpenQASM ``source``."""
    import qdk
    import qdk.openqasm
    import qdk.simulation._simulation as simulation
    from qdk.simulation._qodec.bytecode import compile

    qir = qdk.openqasm.compile(source, target_profile=qdk.TargetProfile.Adaptive)
    module, _, _, _ = simulation.preprocess_simulation_input(qir)
    return compile(module)


def drive_requests(requests, respond):
    """Run a request generator to its end, answering each request with
    ``respond``, and return its value."""
    from contextlib import closing

    with closing(requests):
        reply = None
        while True:
            try:
                request = requests.send(reply)
            except StopIteration as completed:
                return completed.value
            reply = respond(request)


drive = drive_requests


def invocation_for(gadget):
    """An invocation of ``gadget`` on blocks numbered from 0."""
    from qodec.instructions import InstructionCall

    from qdk.simulation._qodec.protocols import BlockReference, Invocation

    instruction = gadget.implements
    call = InstructionCall(
        instruction.mnemonic,
        operands=list(range(max(len(instruction.inputs), len(instruction.outputs)))),
    )
    return Invocation(
        0,
        gadget,
        call,
        tuple(
            BlockReference(index, 1, operand.block)
            for index, operand in enumerate(instruction.inputs)
        ),
        tuple(
            BlockReference(index, 1, operand.block)
            for index, operand in enumerate(instruction.outputs)
        ),
    )


def decode_gadget(decoder, gadget, readouts, corrections=None):
    """Decode ``readouts`` of an invocation of ``gadget`` with a decoder
    session, collecting its corrections in ``corrections``."""
    captured = [] if corrections is None else corrections

    def complete(correction):
        captured.append(correction)
        return ()

    return drive_requests(decoder.decode(invocation_for(gadget), readouts), complete)


def assert_same_state(actual, expected):
    """Whether two state vectors are equal up to a global phase."""
    import numpy as np

    assert np.allclose(
        np.outer(actual, np.conj(actual)),
        np.outer(expected, np.conj(expected)),
        atol=1e-10,
    )


def nested_repetition_qodec():
    """The repetition fixture with a second, unencoded-qubit layer in between."""
    import qodec
    from qodec.gadgets import Circuit, Encoding

    codec = qodec.Qodec.load(str(FIXTURES / "repetition3.qodec.yaml"))
    logical, physical = codec.layers
    lower_isa = physical.instruction_set
    middle_isa = qodec.InstructionSet(
        "encoded-qubit", blocks=lower_isa.blocks, instructions=lower_isa.instructions
    )
    gadgets = {}
    for name, source in (
        ("R", "prepare_z"),
        ("M", "__quantum__qis__m__body"),
        ("rotate_z", "__quantum__qis__rz__body"),
        ("X", "__quantum__qis__x__body"),
        ("Y", "__quantum__qis__y__body"),
        ("Z", "__quantum__qis__z__body"),
    ):
        gadget = logical.gadgets[source]
        gadgets[name] = qodec.Gadget(
            middle_isa.instructions[name],
            Circuit(lower_isa, gadget.circuit.source, format=gadget.circuit.format),
            inputs=gadget.inputs,
            outputs=gadget.outputs,
            checks=gadget.checks,
            readouts=gadget.readouts,
            parameter_bindings=dict(gadget.parameter_bindings),
        )
    code = logical.codes["repetition3"]
    encodings = [
        Encoding(code, support=["0", "1", "2"]),
        Encoding(code, support=["3", "4", "5"]),
    ]
    gadgets["CX"] = qodec.Gadget(
        middle_isa.instructions["CX"],
        Circuit(lower_isa, "CX 0 3 1 4 2 5", format="stim"),
        inputs=encodings,
        outputs=encodings,
    )
    middle = qodec.Layer(middle_isa, gadgets=gadgets, codes={"qubit": code})
    for gadget in logical.gadgets.values():
        gadget.circuit.instruction_set = middle_isa
    return qodec.Qodec([logical, middle, physical])
