# Copyright (c) Microsoft Corporation.
# Licensed under the MIT License.

from collections import Counter
from concurrent.futures import ThreadPoolExecutor
import math
import pytest
from qdk import TargetProfile
from qdk._native import QSharpError

from interop_qiskit import QISKIT_AVAILABLE, SKIP_REASON

if QISKIT_AVAILABLE:
    from .test_circuits import (
        generate_repro_information,
    )
    from qiskit.circuit import QuantumCircuit, Parameter
    from qiskit_aer import AerSimulator
    from qiskit.qasm3 import loads as from_qasm3
    from qiskit.providers import JobStatus
    from qiskit import ClassicalRegister
    from qdk.openqasm import run as run_qasm
    from qdk.qiskit import QSharpBackend
    from qdk.simulation import NoiseConfig
    from .test_circuits import (
        generate_repro_information,
    )


# Convert the circuit to QASM3 and back to a backend.
# Then load the QASM3 and convert it back to a circuit.
# This is to ensure that the QASM3 conversion is semantically correct.
def round_trip_circuit(circuit, backend):
    qasm = backend._qasm(circuit)
    circuit = from_qasm3(qasm)
    return circuit


@pytest.mark.skipif(not QISKIT_AVAILABLE, reason=SKIP_REASON)
def test_run_smoke() -> None:
    circuit = QuantumCircuit(2, 2)
    circuit.x(0)
    circuit.cx(0, 1)
    circuit.measure_all(add_bits=False)
    backend = QSharpBackend()
    res = backend.run(circuit, shots=1).result()
    assert res is not None


@pytest.mark.skipif(not QISKIT_AVAILABLE, reason=SKIP_REASON)
def test_run_with_qsharp_keyword_name() -> None:
    circuit = QuantumCircuit(1, 1, name="if")
    circuit.x(0)
    circuit.measure(0, 0)

    result = QSharpBackend().run(circuit, shots=1).result()
    assert result.get_counts() == {"1": 1}


@pytest.mark.skipif(not QISKIT_AVAILABLE, reason=SKIP_REASON)
def test_run_state_prep_smoke() -> None:
    circuit = QuantumCircuit(1)
    circuit.initialize([0.6, 0.8])
    circuit.measure_all()
    backend = QSharpBackend()
    res = backend.run(circuit, shots=1).result()
    assert res is not None


@pytest.mark.skipif(not QISKIT_AVAILABLE, reason=SKIP_REASON)
def test_get_counts_matches_qiskit_simulator():
    target_profile = TargetProfile.Base
    circuit = create_deterministic_test_circuit()
    backend = QSharpBackend(target_profile=target_profile)

    try:
        circuit = round_trip_circuit(circuit, backend)

        aersim = AerSimulator()
        job = aersim.run(circuit, shots=5)
        qsjob = backend.run(circuit, shots=5)
        qscounts = qsjob.result().get_counts()
        assert qscounts == job.result().get_counts()
    except AssertionError:
        raise
    except Exception as ex:
        additional_info = generate_repro_information(circuit, backend)
        raise RuntimeError(additional_info) from ex


@pytest.mark.skipif(not QISKIT_AVAILABLE, reason=SKIP_REASON)
def create_deterministic_test_circuit():
    cr0 = ClassicalRegister(2, "first")
    cr1 = ClassicalRegister(3, "second")
    circuit = QuantumCircuit(5)
    circuit.add_register(cr0)
    circuit.add_register(cr1)
    circuit.x(0)
    circuit.id(1)
    circuit.id(2)
    circuit.x(3)
    circuit.x(4)
    circuit.measure_all(add_bits=False)
    return circuit


@pytest.mark.skipif(not QISKIT_AVAILABLE, reason=SKIP_REASON)
def test_execution_works_with_threadpool_set_on_backend():
    target_profile = TargetProfile.Base
    circuit = create_deterministic_test_circuit()
    executor = ThreadPoolExecutor(max_workers=4)
    backend = QSharpBackend(target_profile=target_profile, executor=executor, shots=5)

    try:
        job = backend.run(circuit)
        qscounts = job.result().get_counts()
        assert str(qscounts) == "{'110 01': 5}"
    except AssertionError:
        raise
    except Exception as ex:
        additional_info = generate_repro_information(circuit, backend)
        raise RuntimeError(additional_info) from ex


@pytest.mark.skipif(not QISKIT_AVAILABLE, reason=SKIP_REASON)
def test_execution_works_with_threadpool_set_on_run():
    target_profile = TargetProfile.Base
    circuit = create_deterministic_test_circuit()

    backend = QSharpBackend(target_profile=target_profile, shots=5)
    try:
        executor = ThreadPoolExecutor(max_workers=1)
        job = backend.run(circuit, executor=executor)
        qscounts = job.result().get_counts()
        assert str(qscounts) == "{'110 01': 5}"
    except AssertionError:
        raise
    except Exception as ex:
        additional_info = generate_repro_information(circuit, backend)
        raise RuntimeError(additional_info) from ex


@pytest.mark.skipif(not QISKIT_AVAILABLE, reason=SKIP_REASON)
def test_get_counts_matches_qiskit_simulator_multiple_circuits():
    target_profile = TargetProfile.Base
    circuit = create_deterministic_test_circuit()
    circuit2 = create_deterministic_test_circuit()
    backend = QSharpBackend(target_profile=target_profile)

    try:
        circuit = round_trip_circuit(circuit, backend)

        aersim = AerSimulator()
        job = aersim.run([circuit, circuit2], shots=5)
        qsjob = backend.run([circuit, circuit2], shots=5)
        qscounts = qsjob.result().get_counts()
        assert qscounts == job.result().get_counts()
    except AssertionError:
        raise
    except Exception as ex:
        additional_info = generate_repro_information(circuit, backend)
        raise RuntimeError(additional_info) from ex


@pytest.mark.skipif(not QISKIT_AVAILABLE, reason=SKIP_REASON)
def test_simulting_with_unbound_param_raises():
    theta = Parameter("theta")

    circuit = QuantumCircuit(1)
    circuit.name = "test"
    circuit.rx(theta, 0)
    circuit.measure_all()

    backend = QSharpBackend()
    try:
        with pytest.raises(QSharpError) as ex:
            _ = backend.run(circuit).result()
        message = str(ex.value)
        assert "Circuit has unbound input parameters" in message
        assert "help: Parameters: theta: Double" in message
    except AssertionError:
        raise
    except Exception as ex:
        additional_info = generate_repro_information(circuit, backend)
        raise RuntimeError(additional_info) from ex


@pytest.mark.skipif(not QISKIT_AVAILABLE, reason=SKIP_REASON)
@pytest.mark.parametrize("backend_options", [False, True])
def test_zero_seed_is_reproducible(backend_options) -> None:
    circuit = QuantumCircuit(8, 8)
    circuit.h(range(8))
    circuit.measure(range(8), range(8))
    options = {"seed": 0, "shots": 64}
    backend = QSharpBackend(**options) if backend_options else QSharpBackend()
    run_options = {} if backend_options else options

    first = backend.run(circuit, **run_options).result().get_counts()
    second = backend.run(circuit, **run_options).result().get_counts()
    assert first == second


@pytest.mark.skipif(not QISKIT_AVAILABLE, reason=SKIP_REASON)
@pytest.mark.parametrize("backend_options", [False, True])
def test_noise_config_is_applied(backend_options) -> None:
    shots = 8
    circuit = QuantumCircuit(1, 1)
    circuit.rx(math.pi, 0)
    circuit.measure(0, 0)
    noise = NoiseConfig()
    noise.rx.set_bitflip(1.0)
    options = {"noise": noise, "shots": shots}
    backend = QSharpBackend(**options) if backend_options else QSharpBackend()
    run_options = {} if backend_options else options

    qasm = backend._qasm(circuit)
    assert "rx(" in qasm
    assert QSharpBackend().run(circuit, shots=shots).result().get_counts() == {
        "1": shots
    }
    assert backend.run(circuit, **run_options).result().get_counts() == {"0": shots}


@pytest.mark.skipif(not QISKIT_AVAILABLE, reason=SKIP_REASON)
@pytest.mark.parametrize("backend_options", [False, True])
def test_pauli_tuple_noise_is_applied(backend_options) -> None:
    shots = 16
    circuit = QuantumCircuit(1, 1)
    circuit.x(0)
    circuit.measure(0, 0)
    noise = (0.5, 0.0, 0.0)
    options = {"noise": noise, "seed": 42, "shots": shots}
    backend = QSharpBackend(**options) if backend_options else QSharpBackend()
    run_options = {} if backend_options else options

    expected = dict(
        Counter(
            run_qasm(
                backend._qasm(circuit),
                shots=shots,
                noise=noise,
                seed=42,
                as_bitstring=True,
            )
        )
    )
    assert expected != {"1": shots}
    assert backend.run(circuit, **run_options).result().get_counts() == expected


@pytest.mark.skipif(not QISKIT_AVAILABLE, reason=SKIP_REASON)
@pytest.mark.parametrize("backend_options", [False, True])
def test_unsupported_noise_type_raises(backend_options) -> None:
    circuit = QuantumCircuit(1, 1)
    circuit.measure(0, 0)
    backend = QSharpBackend(noise="invalid") if backend_options else QSharpBackend()
    run_options = {} if backend_options else {"noise": "invalid"}

    with pytest.raises(ValueError, match="noise must be a NoiseConfig"):
        backend.run(circuit, **run_options)


@pytest.mark.skipif(not QISKIT_AVAILABLE, reason=SKIP_REASON)
def test_qubit_loss_raises() -> None:
    circuit = QuantumCircuit(1, 1)
    circuit.rx(math.pi, 0)
    circuit.measure(0, 0)
    noise = NoiseConfig()
    noise.rx.loss = 1.0

    with pytest.raises(
        ValueError,
        match=(
            "QSharpBackend does not support qubit loss; use NeutralAtomBackend "
            "for loss-aware simulation"
        ),
    ):
        QSharpBackend().run(circuit, noise=noise, shots=1).result()


@pytest.mark.skipif(not QISKIT_AVAILABLE, reason=SKIP_REASON)
@pytest.mark.parametrize("backend_options", [False, True])
def test_zero_shots_returns_empty_counts(backend_options) -> None:
    circuit = QuantumCircuit(1, 1)
    circuit.measure(0, 0)
    backend = QSharpBackend(shots=0) if backend_options else QSharpBackend()
    run_options = {} if backend_options else {"shots": 0}

    result = backend.run(circuit, **run_options).result()
    assert result.get_counts() == {}
    assert result.data(0)["probabilities"] == {}
    assert result.results[0].shots == 0
