// Copyright (c) Microsoft Corporation.
// Licensed under the MIT License.

//! Runs Adaptive Profile programs on a qodec, with the Rust qodec runtime.

mod python_decoder;

use crate::qir_simulation::{
    NoiseConfig, QirInstructionId, adaptive_program_from_pydict,
    cpu_simulators::output_records_to_pylist, unbind_noise_config,
};
use pyo3::{
    IntoPyObjectExt, PyErr, PyResult, Python,
    exceptions::{PyNotImplementedError, PyValueError},
    prelude::*,
    pyfunction,
    types::{PyBool, PyDict, PyTuple},
};
use python_decoder::{Classes, PythonDesign, py_block_reference, py_invocation};
use qdk_simulators::{
    action_simulators::{RecordedCircuit, RecordedOp},
    noise_config,
};
use qodec_runtime_qir::{
    ArgKind, CallSite, FailureKind, FrameDecoding, RunError, Runner, ShotPolicy, SimulatorKind,
    TraceError, TraceEvent, trace, trace_gadget,
};
use qodec_runtime_recipes::{Design, OwnedParam, QodecModel};
use std::collections::BTreeMap;

/// Runs `shots` shots of `program`, an adaptive program whose instruction
/// calls are `sites`, on the qodec in `qodec`, a single-file bundle whose
/// circuits are inline YAML, with `noise` applied to the bottom ISA's gates.
///
/// Each site is `(mnemonic, argument kinds, receives flags)`, with the kinds
/// `qubit`, `result`, `bool`, `int` and `double`. `simulator` is `stabilizer`
/// or `full_state`, and `on_shot_failure` is `discard`, `raise` or `retry`.
///
/// `decoders` decode the qodec's encoded layers, top first: each is a Python
/// `qodec.Layer` and the `DecoderFactory` prepared from it. Shots then run one
/// after the other. Without them, each layer decodes with the Rust frame
/// decoder.
///
/// Returns each kept shot's output records. A shot that fails under `raise`,
/// or under `retry` after `max_retries` more attempts, raises
/// `ExecutionRejected`, `ExecutionUnresolved` or `InconsistentParity`. Any
/// other exception a decoder raises stops the run and propagates as it is;
/// any other error raises `ValueError`.
#[pyfunction]
#[allow(clippy::too_many_arguments, clippy::needless_pass_by_value)]
#[pyo3(signature = (program, sites, qodec, shots, noise, seed, simulator, on_shot_failure, max_retries, decoders=None))]
pub fn run_qodec_adaptive<'py>(
    py: Python<'py>,
    program: &Bound<'py, PyDict>,
    sites: Vec<(String, Vec<String>, bool)>,
    qodec: &str,
    shots: usize,
    noise: Option<&Bound<'py, NoiseConfig>>,
    seed: Option<u64>,
    simulator: &str,
    on_shot_failure: &str,
    max_retries: u32,
    decoders: Option<Vec<(Py<PyAny>, Py<PyAny>)>>,
) -> PyResult<Py<PyAny>> {
    let noise = noise.map_or(noise_config::NoiseConfig::NOISELESS, |noise| {
        unbind_noise_config(py, noise)
    });
    let program = adaptive_program_from_pydict::<u64>(program)?;
    let sites = call_sites(sites)?;
    let simulator = match simulator {
        "stabilizer" => SimulatorKind::Stabilizer,
        "full_state" => SimulatorKind::FullState,
        other => {
            return Err(PyValueError::new_err(format!(
                "unknown simulator `{other}`"
            )));
        }
    };
    let policy = match on_shot_failure {
        "discard" => ShotPolicy::Discard,
        "raise" => ShotPolicy::Raise,
        "retry" => ShotPolicy::Retry(max_retries),
        other => {
            return Err(PyValueError::new_err(format!(
                "unknown shot failure policy `{other}`"
            )));
        }
    };
    let model = read_qodec(qodec)?;
    let python = match decoders {
        Some(layers) => {
            // The run's seed also seeds the decoder sessions; any seed will do
            // without one.
            let base = seed.unwrap_or_else(rand::random);
            Some(PythonDesign::new(py, layers, base)?)
        }
        None => None,
    };
    let output = py
        .detach(|| {
            let design: &dyn Design = python.as_ref().map_or(&FrameDecoding, |d| d);
            let runner = Runner::new(&model, design, &program, sites, simulator, noise)?;
            // Python decoders hold the GIL, so their shots run in order.
            let runner = if python.is_some() {
                runner.sequential()
            } else {
                runner
            };
            runner.run(shots, seed, policy)
        })
        .map_err(
            |e| match (&e, python.as_ref().and_then(PythonDesign::take_raised)) {
                // A decoder's own exception stopped the run: raise it as it is.
                (RunError::Execution(_), Some(raised)) => raised,
                _ => run_error(py, &e, max_retries),
            },
        )?;
    output_records_to_pylist(py, output)
}

/// Records `program`, an adaptive program whose instruction calls are
/// `sites`, on the qodec in `qodec` (as for [`run_qodec_adaptive`]), whose
/// one encoded layer is `layer`, a Python `qodec.Layer`, as one fixed
/// physical circuit for whole-circuit decoders such as deq. `noise` decides
/// only where the circuit's resets go.
///
/// Returns a dict: the circuit's `instructions` as `run_clifford` tuples,
/// `num_qubits`, `num_measurements`, the positions of its `noiseless` gates,
/// its `events` (`("call", invocation, start, width)` with a Python
/// `Invocation`, or `("discard", blocks)`), the `sources` of the results calls
/// wrote as `(event, readout)`, the program's output `records`, and the
/// `output_sources` of each record. Raises `NotImplementedError` if the run
/// can't be one fixed circuit, and `ValueError` if it can't run at all.
#[pyfunction]
#[allow(clippy::needless_pass_by_value)]
pub fn trace_qodec_adaptive<'py>(
    py: Python<'py>,
    program: &Bound<'py, PyDict>,
    sites: Vec<(String, Vec<String>, bool)>,
    qodec: &str,
    noise: Option<&Bound<'py, NoiseConfig>>,
    layer: &Bound<'py, PyAny>,
) -> PyResult<Bound<'py, PyDict>> {
    let noise = noise.map_or(noise_config::NoiseConfig::NOISELESS, |noise| {
        unbind_noise_config(py, noise)
    });
    let program = adaptive_program_from_pydict::<u64>(program)?;
    let sites = call_sites(sites)?;
    let model = read_qodec(qodec)?;
    let traced = py
        .detach(|| trace(&model, &program, sites, &noise))
        .map_err(trace_error)?;
    let classes = Classes::import(py)?;
    let events = traced
        .events
        .iter()
        .map(|event| match event {
            TraceEvent::Call {
                mnemonic,
                invocation,
                start,
                width,
                clears_flags,
            } => {
                let invocation =
                    py_invocation(py, &classes, layer, mnemonic, invocation, *clears_flags)?;
                ("call", invocation, *start, *width).into_bound_py_any(py)
            }
            TraceEvent::Discard(blocks) => {
                let blocks = blocks
                    .iter()
                    .map(|r| py_block_reference(py, &classes, r))
                    .collect::<PyResult<Vec<_>>>()?;
                ("discard", PyTuple::new(py, blocks)?).into_bound_py_any(py)
            }
        })
        .collect::<PyResult<Vec<_>>>()?;
    let records = output_records_to_pylist(py, vec![traced.records])?
        .bind(py)
        .get_item(0)?;
    let result = circuit_dict(py, &traced.circuit)?;
    result.set_item("events", events)?;
    result.set_item("sources", traced.sources)?;
    result.set_item("records", records)?;
    result.set_item("output_sources", traced.output_sources)?;
    Ok(result)
}

/// Records the body of the gadget that implements `mnemonic` in the qodec
/// in `qodec` (as for [`run_qodec_adaptive`]), which must have one encoded
/// layer, called with `arguments`, as one fixed physical circuit on fresh
/// qubits. `noise` decides only where the circuit's resets go.
///
/// Returns a dict: the circuit as [`trace_qodec_adaptive`] returns it, and
/// the circuit qubits of each input and output operand, in code-qubit order,
/// as `inputs` and `outputs`. Raises `NotImplementedError` if the body can't
/// be one fixed circuit, and `ValueError` if it can't run at all.
#[pyfunction]
pub fn trace_qodec_gadget<'py>(
    py: Python<'py>,
    qodec: &str,
    mnemonic: &str,
    arguments: &Bound<'py, PyDict>,
    noise: Option<&Bound<'py, NoiseConfig>>,
) -> PyResult<Bound<'py, PyDict>> {
    let noise = noise.map_or(noise_config::NoiseConfig::NOISELESS, |noise| {
        unbind_noise_config(py, noise)
    });
    let mut args = BTreeMap::new();
    for (name, value) in arguments {
        let value = if let Ok(b) = value.cast::<PyBool>() {
            OwnedParam::Bool(b.is_true())
        } else if let Ok(i) = value.extract::<i64>() {
            OwnedParam::Int(i)
        } else if let Ok(f) = value.extract::<f64>() {
            OwnedParam::Float(f)
        } else {
            OwnedParam::Text(value.extract()?)
        };
        args.insert(name.extract::<String>()?, value);
    }
    let model = read_qodec(qodec)?;
    let traced = py
        .detach(|| trace_gadget(&model, mnemonic, &args, &noise))
        .map_err(trace_error)?;
    let result = circuit_dict(py, &traced.circuit)?;
    result.set_item("inputs", traced.inputs)?;
    result.set_item("outputs", traced.outputs)?;
    Ok(result)
}

fn trace_error(error: TraceError) -> PyErr {
    match error {
        TraceError::Invalid(e) => PyValueError::new_err(e.to_string()),
        TraceError::Unrecordable(message) => PyNotImplementedError::new_err(message),
    }
}

/// A recorded circuit as a dict: its `instructions` as `run_clifford`
/// tuples, `num_qubits`, `num_measurements`, and the positions of its
/// `noiseless` gates.
fn circuit_dict<'py>(py: Python<'py>, circuit: &RecordedCircuit) -> PyResult<Bound<'py, PyDict>> {
    let instructions = circuit
        .ops
        .iter()
        .map(|op| {
            Ok(match op {
                RecordedOp::Gate { name, qubits } => {
                    let id = gate_id(name).ok_or_else(|| {
                        PyValueError::new_err(format!("a recorded `{name}` has no QIR instruction"))
                    })?;
                    let mut items = vec![id.into_bound_py_any(py)?];
                    for &q in qubits {
                        items.push(q.into_bound_py_any(py)?);
                    }
                    PyTuple::new(py, items)?
                }
                RecordedOp::Measure { qubit, index } => {
                    (QirInstructionId::MZ, *qubit, *index).into_pyobject(py)?
                }
                RecordedOp::Reset(qubit) => (QirInstructionId::RESET, *qubit).into_pyobject(py)?,
            })
        })
        .collect::<PyResult<Vec<_>>>()?;
    let result = PyDict::new(py);
    result.set_item("instructions", instructions)?;
    result.set_item("num_qubits", circuit.qubits)?;
    result.set_item("num_measurements", circuit.measurements)?;
    result.set_item("noiseless", circuit.noiseless.clone())?;
    Ok(result)
}

/// The QIR instruction of a recorded gate.
fn gate_id(name: &str) -> Option<QirInstructionId> {
    Some(match name {
        "x" => QirInstructionId::X,
        "y" => QirInstructionId::Y,
        "z" => QirInstructionId::Z,
        "h" => QirInstructionId::H,
        "s" => QirInstructionId::S,
        "s_adj" => QirInstructionId::SAdj,
        "sx" => QirInstructionId::SX,
        "sx_adj" => QirInstructionId::SXAdj,
        "cx" => QirInstructionId::CX,
        "cy" => QirInstructionId::CY,
        "cz" => QirInstructionId::CZ,
        "swap" => QirInstructionId::SWAP,
        _ => return None,
    })
}

fn call_sites(sites: Vec<(String, Vec<String>, bool)>) -> PyResult<Vec<CallSite>> {
    sites
        .into_iter()
        .map(|(mnemonic, arguments, receives_flags)| {
            Ok(CallSite {
                mnemonic,
                arguments: arguments
                    .iter()
                    .map(|kind| arg_kind(kind))
                    .collect::<PyResult<_>>()?,
                receives_flags,
            })
        })
        .collect()
}

fn read_qodec(bundle: &str) -> PyResult<QodecModel> {
    let qodec = qodec::Qodec::from_bundle_str(bundle)
        .map_err(|e| PyValueError::new_err(format!("the qodec does not load: {e}")))?;
    qodec_runtime_reader::read(&qodec).map_err(|e| PyValueError::new_err(e.0))
}

fn arg_kind(kind: &str) -> PyResult<ArgKind> {
    Ok(match kind {
        "qubit" => ArgKind::Qubit,
        "result" => ArgKind::Result,
        "bool" => ArgKind::Bool,
        "int" => ArgKind::Int,
        "double" => ArgKind::Double,
        other => {
            return Err(PyValueError::new_err(format!(
                "unknown argument kind `{other}`"
            )));
        }
    })
}

/// The Python exception for `error`: a failed shot raises the exception its
/// Python decoders raise for the same reason.
fn run_error(py: Python<'_>, error: &RunError, max_retries: u32) -> PyErr {
    let RunError::Shot {
        shot,
        attempts,
        kind,
        message,
    } = error
    else {
        return PyValueError::new_err(error.to_string());
    };
    let (module, name) = match kind {
        FailureKind::Rejected => ("qdk.simulation._qodec.protocols", "ExecutionRejected"),
        FailureKind::Unresolved => ("qdk.simulation._qodec.protocols", "ExecutionUnresolved"),
        FailureKind::Inconsistent => (
            "qdk.simulation._qodec.readout_equations",
            "InconsistentParity",
        ),
    };
    let message = if *attempts > 1 {
        format!(
            "{message}\nShot {} failed after {attempts} attempts (max_retries={max_retries}).",
            shot + 1
        )
    } else {
        message.clone()
    };
    match py
        .import(module)
        .and_then(|m| m.getattr(name))
        .and_then(|class| class.call1((message,)))
    {
        Ok(exception) => PyErr::from_value(exception),
        Err(err) => err,
    }
}
