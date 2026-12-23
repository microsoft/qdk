// Copyright (c) Microsoft Corporation.
// Licensed under the MIT License.

#![allow(
    clippy::doc_markdown,
    reason = "docstrings in this module conform to the python docstring format."
)]

pub(crate) mod data_interop;

use crate::{
    displayable_output::{DisplayableMatrix, DisplayableOutput, DisplayableState},
    fs::file_system,
    generic_estimator::register_generic_estimator_submodule,
    interop::{
        compile_stim_to_qir, create_filesystem_from_py, get_operation_name, get_output_semantics,
        get_program_type, get_search_path, sanitize_name,
    },
    interpreter::data_interop::{
        PrimitiveKind, TypeIR, TypeKind, UdtFields, UdtIR, UdtValue, first_unsupported_interop_ty,
        pyobj_to_value, type_ir_from_qsharp_ty, value_to_pyobj,
    },
    noisy_simulator::register_noisy_simulator_submodule,
    openqasm::register_openqasm_types,
    qir_simulation::{
        IdleNoiseParams, LossPolicy, NoiseConfig, NoiseTable, QirInstruction, QirInstructionId,
        cpu_simulators::{
            run_clifford, run_clifford_adaptive, run_cpu_adaptive, run_cpu_full_state,
        },
        gpu_full_state::{
            GpuContext, run_adaptive_parallel_shots, run_parallel_shots, try_create_gpu_adapter,
        },
        unbind_noise_config,
    },
    qre::register_qre_submodule,
};
use miette::{Diagnostic, Report};
use num_bigint::BigUint;
use num_complex::Complex64;
use pyo3::{
    IntoPyObjectExt, create_exception,
    exceptions::{PyException, PyTypeError, PyValueError},
    prelude::*,
    types::{PyBool, PyDict, PyList, PyString, PyTuple, PyType},
};
use qsc::{
    FunctorApp, LanguageFeatures, PackageType, SourceMap,
    circuit::{TracerConfig, circuit_to_standalone_qsharp, circuits_to_qsharp},
    error::WithSource,
    fir::{self},
    hir::ty::Ty,
    interpret::{
        self, CircuitEntryPoint, PackageGlobal, PauliNoise, SimType, TaggedItem, Value,
        output::{Error, Receiver},
    },
    openqasm::{
        CompilerConfig, QubitSemantics,
        compiler::{compile_to_qsharp_ast_with_config, set_unit_entry_expr},
    },
    packages::BuildableProgram,
    project::{FileSystem, PackageCache, PackageGraphSources, ProjectType},
    target::Profile,
};

use resource_estimator::{
    self as re, estimate_call, estimate_expr, logical_counts_call, logical_counts_expr,
};
use rustc_hash::FxHashMap;
use std::{cell::RefCell, fmt::Write, path::PathBuf, rc::Rc, str::FromStr, sync::Arc};

/// If the classes are not Send, the Python interpreter
/// will not be able to use them in a separate thread.
///
pub(crate) type QirOutput = (String, Vec<(String, String)>);

pub(crate) fn qir_output(result: qsc::codegen::qir::QirGenerationResult) -> QirOutput {
    let warnings = result
        .warnings
        .into_iter()
        .map(|warning| {
            (
                warning
                    .code()
                    .map(|code| code.to_string())
                    .unwrap_or_default(),
                qsc::error::diagnostic_message(&warning),
            )
        })
        .collect();
    (result.qir, warnings)
}

/// Compatibility entry points use the same Python presentation policy as public APIs.
pub(crate) fn report_qir_warnings(py: Python<'_>, result: QirOutput) -> PyResult<String> {
    py.import("qdk._diagnostics")?
        .getattr("report_qir_warnings")?
        .call1((result,))?
        .extract()
}

/// This function is used to verify that the classes are Send.
/// The code will fail to compile if the classes are not Send.
///
/// ### Note
/// `QSharpError`, and `QasmError` are not `Send`, *BUT*
/// we return `QasmError::new_err` or `QSharpError::new_err` which
/// actually returns a `PyErr` that is `Send` and the args passed
/// into the `new_err` call must also impl `Send`.
/// Because of this, we don't need to check the `Send`-ness of
/// them. On the Python side, the `PyErr` is converted into the
/// corresponding exception.
fn verify_classes_are_sendable() {
    fn is_send<T: Send>() {}
    is_send::<OutputSemantics>();
    is_send::<ProgramType>();
    is_send::<TargetProfile>();
    is_send::<Result>();
    is_send::<Pauli>();
    is_send::<Output>();
    is_send::<StateDumpData>();
    is_send::<CircuitConfig>();
    is_send::<CircuitGenerationMethod>();
    is_send::<Circuit>();
    is_send::<UdtValue>();
    is_send::<UdtFields>();
    is_send::<TypeIR>();
    is_send::<TypeKind>();
    is_send::<PrimitiveKind>();
    is_send::<UdtIR>();
    is_send::<QirInstructionId>();
    is_send::<QirInstruction>();
    is_send::<NoiseConfig>();
    is_send::<NoiseTable>();
    is_send::<IdleNoiseParams>();
    is_send::<LossPolicy>();

    crate::openqasm::verify_interop_struct_traits();
}

#[pymodule]
fn _native<'a>(py: Python<'a>, m: &Bound<'a, PyModule>) -> PyResult<()> {
    verify_classes_are_sendable();
    m.add_class::<OutputSemantics>()?;
    m.add_class::<ProgramType>()?;
    m.add_class::<TargetProfile>()?;
    m.add_class::<Interpreter>()?;
    m.add_class::<Result>()?;
    m.add_class::<Pauli>()?;
    m.add_class::<Output>()?;
    m.add_class::<StateDumpData>()?;
    m.add_class::<CircuitConfig>()?;
    m.add_class::<CircuitGenerationMethod>()?;
    m.add_class::<Circuit>()?;
    m.add_class::<GlobalCallable>()?;
    m.add_class::<Closure>()?;
    m.add_class::<UdtValue>()?;
    m.add_class::<TypeIR>()?;
    m.add_class::<TypeKind>()?;
    m.add_class::<PrimitiveKind>()?;
    m.add_class::<UdtIR>()?;
    m.add_class::<QirInstructionId>()?;
    m.add_class::<QirInstruction>()?;
    m.add_class::<GpuContext>()?;
    m.add_class::<NoiseConfig>()?;
    m.add_class::<NoiseTable>()?;
    m.add_class::<IdleNoiseParams>()?;
    m.add_class::<LossPolicy>()?;
    m.add_function(wrap_pyfunction!(physical_estimates, m)?)?;
    m.add_function(wrap_pyfunction!(run_clifford, m)?)?;
    m.add_function(wrap_pyfunction!(try_create_gpu_adapter, m)?)?;
    m.add_function(wrap_pyfunction!(run_cpu_full_state, m)?)?;
    m.add_function(wrap_pyfunction!(run_cpu_adaptive, m)?)?;
    m.add_function(wrap_pyfunction!(run_clifford_adaptive, m)?)?;
    m.add_function(wrap_pyfunction!(run_parallel_shots, m)?)?;
    m.add_function(wrap_pyfunction!(run_adaptive_parallel_shots, m)?)?;
    m.add("QSharpError", py.get_type::<QSharpError>())?;
    register_noisy_simulator_submodule(py, m)?;
    register_generic_estimator_submodule(m)?;
    register_qre_submodule(m)?;
    m.add("StimError", py.get_type::<StimError>())?;
    m.add_function(wrap_pyfunction!(compile_stim_to_qir, m)?)?;
    m.add_function(wrap_pyfunction!(compile_visual_circuit_to_qsharp, m)?)?;
    // QASM interop
    register_openqasm_types(py, m)?;
    Ok(())
}

// This ordering must match the _native.pyi file.
#[derive(Clone, Copy, Default, PartialEq)]
#[pyclass(eq, eq_int, from_py_object, module = "qdk._native")]
#[allow(non_camel_case_types)]
/// A Q# target profile.
///
/// A target profile describes the capabilities of the hardware or simulator
/// which will be used to run the Q# program.
pub(crate) enum TargetProfile {
    /// Target supports the minimal set of capabilities required to run a quantum program.
    ///
    /// This option maps to the Base Profile as defined by the QIR specification.
    #[default]
    Base,
    /// Target supports the Adaptive profile with the integer computation extension.
    ///
    /// This profile includes all of the required Adaptive Profile
    /// capabilities, as well as the optional integer computation
    /// extension defined by the QIR specification.
    Adaptive_RI,
    /// Target supports the Adaptive profile with integer & floating-point
    /// computation extensions.
    ///
    /// This profile includes all required Adaptive Profile and `Adaptive_RI`
    /// capabilities, as well as the optional floating-point computation
    /// extension defined by the QIR specification.
    Adaptive_RIF,
    /// Target supports the QIR Adaptive Profile with all QDK-supported extensions.
    Adaptive,
    /// Target supports the full set of capabilities required to run any Q# program.
    ///
    /// This option maps to the Full Profile as defined by the QIR specification.
    Unrestricted,
}

#[pymethods]
impl TargetProfile {
    #[new]
    // We need to define `new` so that instances of `TargetProfile` can be created by Python
    pub(crate) fn new() -> Self {
        Self::default()
    }

    // called and the returned object is pickled as the contents for the instance
    #[allow(clippy::trivially_copy_pass_by_ref)]
    fn __getstate__(&self) -> PyResult<isize> {
        Ok(self.__pyo3__int__())
    }

    // called with the unpickled state and the instance is updated in place
    // This is what requires `new` to be implemented as we can't hydrate an
    // unininitialized instance in Python.
    fn __setstate__(&mut self, state: i32) -> PyResult<()> {
        (*self) = match state {
            0 => Self::Base,
            1 => Self::Adaptive_RI,
            2 => Self::Adaptive_RIF,
            3 => Self::Adaptive,
            4 => Self::Unrestricted,
            _ => return Err(PyValueError::new_err("invalid state")),
        };
        Ok(())
    }

    #[allow(clippy::trivially_copy_pass_by_ref)]
    fn __str__(&self) -> String {
        Into::<Profile>::into(*self).to_str().to_owned()
    }

    /// Creates a target profile from a string.
    /// :param value: The string to parse.
    /// :raises ValueError: If the string does not match any target profile.
    #[classmethod]
    #[allow(clippy::needless_pass_by_value)]
    fn from_str(_cls: &Bound<'_, PyType>, key: String) -> pyo3::PyResult<Self> {
        let profile = Profile::from_str(key.as_str())
            .map_err(|()| PyValueError::new_err(format!("{key} is not a valid target profile")))?;
        Ok(TargetProfile::from(profile))
    }
}

impl From<Profile> for TargetProfile {
    fn from(profile: Profile) -> Self {
        match profile {
            Profile::Base => TargetProfile::Base,
            Profile::AdaptiveRI => TargetProfile::Adaptive_RI,
            Profile::AdaptiveRIF => TargetProfile::Adaptive_RIF,
            Profile::Adaptive => TargetProfile::Adaptive,
            Profile::Unrestricted => TargetProfile::Unrestricted,
        }
    }
}

impl From<TargetProfile> for Profile {
    fn from(profile: TargetProfile) -> Self {
        match profile {
            TargetProfile::Base => Profile::Base,
            TargetProfile::Adaptive_RI => Profile::AdaptiveRI,
            TargetProfile::Adaptive_RIF => Profile::AdaptiveRIF,
            TargetProfile::Adaptive => Profile::Adaptive,
            TargetProfile::Unrestricted => Profile::Unrestricted,
        }
    }
}

// This ordering must match the _native.pyi file.
#[derive(Clone, Copy, Default, PartialEq)]
#[pyclass(eq, eq_int, from_py_object, module = "qdk._native")]
#[allow(non_camel_case_types)]
/// Controls which classical values a compiled OpenQASM program returns.
///
/// The selected mode also controls the semantic checks applied to output
/// declarations.
pub(crate) enum OutputSemantics {
    /// Returns all classical registers in reverse declaration order, with the
    /// bits in each register also reversed to match Qiskit conventions.
    #[default]
    Qiskit,
    /// Follows `OpenQASM 3 output semantics
    /// <https://openqasm.com/language/directives.html#input-output>`_: returns
    /// variables declared as ``output``, or all declared classical variables when
    /// the program has no explicit outputs.
    OpenQasm,
    /// No output semantics are applied. The entry point returns `Unit`.
    ResourceEstimation,
}

#[pymethods]
impl OutputSemantics {
    #[new]
    // We need to define `new` so that instances of `TargetProfile` can be created by Python
    pub(crate) fn new() -> Self {
        Self::default()
    }

    // called and the returned object is pickled as the contents for the instance
    #[allow(clippy::trivially_copy_pass_by_ref)]
    fn __getstate__(&self) -> PyResult<isize> {
        Ok(self.__pyo3__int__())
    }

    // called with the unpickled state and the instance is updated in place
    // This is what requires `new` to be implemented as we can't hydrate an
    // unininitialized instance in Python.
    fn __setstate__(&mut self, state: i32) -> PyResult<()> {
        (*self) = match state {
            0 => Self::Qiskit,
            1 => Self::OpenQasm,
            2 => Self::ResourceEstimation,
            _ => return Err(PyValueError::new_err("invalid state")),
        };
        Ok(())
    }
}

impl From<OutputSemantics> for qsc::openqasm::OutputSemantics {
    fn from(output_semantics: OutputSemantics) -> Self {
        match output_semantics {
            OutputSemantics::Qiskit => qsc::openqasm::OutputSemantics::Qiskit,
            OutputSemantics::OpenQasm => qsc::openqasm::OutputSemantics::OpenQasm,
            OutputSemantics::ResourceEstimation => {
                qsc::openqasm::OutputSemantics::ResourceEstimation
            }
        }
    }
}

// This ordering must match the _native.pyi file.
#[derive(Clone, Copy, Default, PartialEq)]
#[pyclass(eq, eq_int, from_py_object, module = "qdk._native")]
#[allow(non_camel_case_types)]
/// Controls how OpenQASM source is introduced into a Q# context.
pub enum ProgramType {
    /// Treats the source as a stand-alone program. The generated operation takes
    /// declared classical inputs as parameters, allocates declared qubits
    /// internally, and returns declared outputs. It is marked as an entry point
    /// when it has no input parameters.
    #[default]
    File,
    /// Creates a callable operation whose parameters include declared classical
    /// inputs and qubits, and whose return value contains declared outputs.
    Operation,
    /// Evaluates the source as interactive fragments, adding its declarations to
    /// the current scope and returning the value of its final statement.
    Fragments,
}

#[pymethods]
impl ProgramType {
    #[new]
    // We need to define `new` so that instances of `TargetProfile` can be created by Python
    pub(crate) fn new() -> Self {
        Self::default()
    }

    // called and the returned object is pickled as the contents for the instance
    #[allow(clippy::trivially_copy_pass_by_ref)]
    fn __getstate__(&self) -> PyResult<isize> {
        Ok(self.__pyo3__int__())
    }

    // called with the unpickled state and the instance is updated in place
    // This is what requires `new` to be implemented as we can't hydrate an
    // unininitialized instance in Python.
    fn __setstate__(&mut self, state: i32) -> PyResult<()> {
        (*self) = match state {
            0 => Self::File,
            1 => Self::Operation,
            2 => Self::Fragments,
            _ => return Err(PyValueError::new_err("invalid state")),
        };
        Ok(())
    }
}

impl From<ProgramType> for qsc::openqasm::ProgramType {
    fn from(output_semantics: ProgramType) -> Self {
        match output_semantics {
            ProgramType::File => qsc::openqasm::ProgramType::File,
            ProgramType::Operation => qsc::openqasm::ProgramType::Operation,
            ProgramType::Fragments => qsc::openqasm::ProgramType::Fragments,
        }
    }
}

#[allow(clippy::struct_field_names)]
#[pyclass(unsendable)]
pub(crate) struct Interpreter {
    pub(crate) interpreter: interpret::Interpreter,
    /// Shared with opaque callables without retaining their interpreter.
    callable_owner: Rc<()>,
    /// The Python function to call to create a new function wrapping a callable invocation.
    pub(crate) make_callable: Option<Py<PyAny>>,
    /// The Python function to call to create a class representing a qsharp struct.
    pub(crate) make_class: Option<Py<PyAny>>,
    /// Whether circuit tracing was enabled.
    trace_circuit: bool,
}

thread_local! { static PACKAGE_CACHE: Rc<RefCell<PackageCache>> = Rc::default(); }

// Converts Q# config from PyDict to FxHashMap.
fn convert_qdk_config(
    qdk_config: Option<Bound<'_, PyDict>>,
) -> PyResult<FxHashMap<Rc<str>, Value>> {
    let mut config = FxHashMap::default();
    if let Some(config_dict) = qdk_config {
        for (key, value) in config_dict.iter() {
            let key: String = key.extract()?;
            let value = if value.is_instance_of::<PyBool>() {
                Value::Bool(value.extract::<bool>()?)
            } else if let Ok(value) = value.extract::<i64>() {
                Value::Int(value)
            } else if let Ok(value) = value.extract::<f64>() {
                Value::Double(value)
            } else if let Ok(value) = value.extract::<String>() {
                Value::String(value.into())
            } else {
                return Err(PyTypeError::new_err(
                    "config value must be bool, int, float, or str",
                ));
            };
            config.insert(key.into(), value);
        }
    }
    Ok(config)
}

#[pymethods]
/// A Q# interpreter.
impl Interpreter {
    #[allow(clippy::too_many_arguments)]
    #[allow(clippy::needless_pass_by_value)]
    #[allow(clippy::too_many_lines)]
    #[pyo3(signature = (target_profile, language_features=None, project_root=None, read_file=None, list_directory=None, resolve_path=None, fetch_github=None, make_callable=None, make_class=None, trace_circuit=None, qdk_config=None))]
    #[new]
    /// Initializes a new Q# interpreter.
    pub(crate) fn new(
        py: Python,
        target_profile: TargetProfile,
        language_features: Option<Vec<String>>,
        project_root: Option<String>,
        read_file: Option<Py<PyAny>>,
        list_directory: Option<Py<PyAny>>,
        resolve_path: Option<Py<PyAny>>,
        fetch_github: Option<Py<PyAny>>,
        make_callable: Option<Py<PyAny>>,
        make_class: Option<Py<PyAny>>,
        trace_circuit: Option<bool>,
        qdk_config: Option<Bound<'_, PyDict>>,
    ) -> PyResult<Self> {
        let target = Into::<Profile>::into(target_profile).into();

        let language_features = LanguageFeatures::from_iter(language_features.unwrap_or_default());

        let package_cache = PACKAGE_CACHE.with(Clone::clone);

        let buildable_program = if let Some(project_root) = project_root {
            if let (Some(read_file), Some(list_directory), Some(resolve_path), Some(fetch_github)) =
                (read_file, list_directory, resolve_path, fetch_github)
            {
                let project =
                    file_system(py, read_file, list_directory, resolve_path, fetch_github)
                        .load_project(&PathBuf::from(project_root), Some(&package_cache))
                        .map_err(IntoPyErr::into_py_err)?;

                if !project.errors.is_empty() {
                    return Err(project.errors.into_py_err());
                }
                let ProjectType::QSharp(package_graph_sources) = project.project_type else {
                    unreachable!("Project type should be Q#")
                };
                BuildableProgram::new(target, package_graph_sources)
            } else {
                panic!("file system hooks should have been passed in with a manifest descriptor")
            }
        } else {
            let graph =
                PackageGraphSources::with_no_dependencies(Vec::default(), language_features, None);
            BuildableProgram::new(target, graph)
        };

        let qdk_config = convert_qdk_config(qdk_config)?;
        let trace_circuit = trace_circuit.unwrap_or(false);
        let interpreter = if trace_circuit {
            interpret::Interpreter::with_circuit_trace(
                SourceMap::new(buildable_program.user_code.sources, None),
                PackageType::Lib,
                target,
                buildable_program.user_code.language_features,
                buildable_program.store,
                &buildable_program.user_code_dependencies,
                // `trace_circuit` is a deprecated option, so here we pass `false`
                // for any newer features to discourage its use.
                // The encouraged alternative is to use the `circuit()` method.
                TracerConfig {
                    max_operations: TracerConfig::DEFAULT_MAX_OPERATIONS,
                    max_loop_iterations: None,
                    source_locations: false,
                    group_by_scope: false,
                    prune_classical_qubits: false,
                },
                qdk_config,
            )
        } else {
            interpret::Interpreter::new(
                SourceMap::new(buildable_program.user_code.sources, None),
                PackageType::Lib,
                target,
                buildable_program.user_code.language_features,
                buildable_program.store,
                &buildable_program.user_code_dependencies,
                qdk_config,
            )
        }
        .map_err(|errors| QSharpError::new_err(format_errors(errors)))?;

        let callable_owner = Rc::new(());
        if let Some(make_callable) = &make_callable {
            // Add any global callables from the user source as Python functions to the environment.
            let exported_items = interpreter.source_globals();
            for PackageGlobal {
                namespace,
                name,
                value,
                is_test,
            } in exported_items
            {
                create_py_callable(
                    py,
                    make_callable,
                    &namespace,
                    &name,
                    value,
                    is_test,
                    &callable_owner,
                )?;
            }
        }
        if let Some(make_class) = &make_class {
            // Add any global structs from the user source as Python classes to the environment.
            let exported_items = interpreter.source_types();
            for TaggedItem {
                item_id,
                name,
                namespace,
            } in exported_items
            {
                let ty = Ty::Udt(name.clone(), qsc::hir::Res::Item(item_id));
                create_py_class(&interpreter, py, make_class, &namespace, &name, &ty)?;
            }
        }

        Ok(Self {
            interpreter,
            callable_owner,
            make_callable,
            make_class,
            trace_circuit,
        })
    }

    /// Interprets Q# source code.
    ///
    /// :param input: The Q# source code to interpret.
    /// :param output_fn: A callback function that will be called with each output.
    ///
    /// :returns value: The value returned by the last statement in the input.
    ///
    /// :raises QSharpError: If there is an error interpreting the input.
    #[pyo3(signature=(input, callback=None))]
    fn interpret(
        &mut self,
        py: Python,
        input: &str,
        callback: Option<Py<PyAny>>,
    ) -> PyResult<Py<PyAny>> {
        let mut receiver = OptionalCallbackReceiver { callback, py };
        match self.interpreter.eval_fragments(&mut receiver, input) {
            Ok(value) => {
                if let Some(make_callable) = &self.make_callable {
                    // Get any global callables from the evaluated input and add them to the environment. This will grab
                    // every callable that was defined in the input and by previous calls that added to the open package.
                    // This is safe because either the callable will be replaced with itself or a new callable with the
                    // same name will shadow the previous one, which is the expected behavior.
                    let new_items = self.interpreter.user_globals();
                    for PackageGlobal {
                        namespace,
                        name,
                        value,
                        is_test,
                    } in new_items
                    {
                        create_py_callable(
                            py,
                            make_callable,
                            &namespace,
                            &name,
                            value,
                            is_test,
                            &self.callable_owner,
                        )?;
                    }
                }
                if let Some(make_class) = &self.make_class {
                    // Get any global UDTs from the evaluated input and add them to the environment. This will grab
                    // every UDT that was defined in the input and by previous calls that added to the open package.
                    // This is safe because either the UDT will be replaced with itself or a new UDT with the
                    // same name will shadow the previous one, which is the expected behavior.
                    let new_items = self.interpreter.user_types();
                    for TaggedItem {
                        item_id,
                        name,
                        namespace,
                    } in new_items
                    {
                        let ty = Ty::Udt(name.clone(), qsc::hir::Res::Item(item_id));
                        create_py_class(&self.interpreter, py, make_class, &namespace, &name, &ty)?;
                    }
                }
                value_to_pyobj(&self.interpreter, py, &value, &self.callable_owner)
            }
            Err(errors) => Err(QSharpError::new_err(format_errors(errors))),
        }
    }

    /// Imports OpenQASM source code into the active Q# interpreter.
    ///
    /// Args:
    ///     source (str): An OpenQASM program or fragment.
    ///     output_fn: The function to handle the output of the execution.
    ///     read_file: A callable that reads a file and returns its content and path.
    ///     list_directory: A callable that lists the contents of a directory.
    ///     resolve_path: A callable that resolves a file path given a base path and a relative path.
    ///     fetch_github: A callable that fetches a file from GitHub.
    ///     **kwargs: Additional keyword arguments to pass to the execution.
    ///         - name (str): The name of the program. This is used as the entry point for the program.
    ///         - search_path (Optional[str]): The optional search path for resolving file references.
    ///         - output_semantics (OutputSemantics, optional): The output semantics for the compilation.
    ///         - program_type (ProgramType, optional): The type of program compilation to perform.
    ///
    /// Returns:
    ///     value: The value returned by the last statement in the source code.
    ///
    /// Raises:
    ///     QasmError: If there is an error generating, parsing, or analyzing the OpenQASM source.
    ///     QSharpError: If there is an error compiling the program.
    ///     QSharpError: If there is an error evaluating the source code.
    #[pyo3(signature=(input, output_fn, read_file, list_directory, resolve_path, fetch_github, **kwargs))]
    #[allow(clippy::needless_pass_by_value)]
    #[allow(clippy::too_many_arguments)]
    fn import_qasm(
        &mut self,
        py: Python,
        input: &str,
        output_fn: Option<Py<PyAny>>,
        read_file: Option<Py<PyAny>>,
        list_directory: Option<Py<PyAny>>,
        resolve_path: Option<Py<PyAny>>,
        fetch_github: Option<Py<PyAny>>,
        kwargs: Option<Bound<'_, PyDict>>,
    ) -> PyResult<Py<PyAny>> {
        let kwargs = kwargs.unwrap_or_else(|| PyDict::new(py));

        let operation_name = get_operation_name(&kwargs)?;
        let search_path = get_search_path(&kwargs)?;
        let program_ty = get_program_type(&kwargs, || ProgramType::Operation)?;
        let output_semantics = get_output_semantics(&kwargs, || OutputSemantics::OpenQasm)?;

        let fs =
            create_filesystem_from_py(py, read_file, list_directory, resolve_path, fetch_github);
        let file_path = PathBuf::from_str(&search_path)
            .expect("from_str is infallible")
            .join("program.qasm");
        let project = fs.load_openqasm_project(&file_path, Some(Arc::<str>::from(input)));
        let ProjectType::OpenQASM(sources) = project.project_type else {
            return Err(QasmError::new_err(
                "Expected OpenQASM project, but got a different type".to_string(),
            ));
        };

        let config = CompilerConfig::new(
            QubitSemantics::Qiskit,
            output_semantics.into(),
            program_ty.into(),
            Some(operation_name.into()),
            None,
        );
        let res = qsc::openqasm::analyze_all(&sources);
        let unit = compile_to_qsharp_ast_with_config(res, config);
        let (sources, errors, mut package, _, _) = unit.into_tuple();

        // Explicitly set the entry expression for the package. This avoids having the call to `eval_ast_fragments`
        // below have the side-effect of executing the code, which might have a callable marked as `@EntryPoint`
        // if the program type is `File` and the QASM code has no unbound inputs.
        set_unit_entry_expr(&mut package);

        if !errors.is_empty() {
            let errors = errors
                .iter()
                .map(|e| {
                    use qsc::compile::ErrorKind;
                    use qsc::interpret::Error;
                    let error = e.error().clone();
                    let kind = ErrorKind::OpenQasm(error);
                    let v = WithSource::from_map(&sources, kind);
                    Error::Compile(v)
                })
                .collect();
            return Err(QSharpError::new_err(format_errors(errors)));
        }
        let mut receiver = OptionalCallbackReceiver {
            callback: output_fn,
            py,
        };

        match self
            .interpreter
            .eval_ast_fragments(&mut receiver, input, package)
        {
            Ok(value) => {
                if let Some(make_callable) = &self.make_callable {
                    // Get any global callables from the evaluated input and add them to the environment. This will grab
                    // every callable that was defined in the input and by previous calls that added to the open package.
                    // This is safe because either the callable will be replaced with itself or a new callable with the
                    // same name will shadow the previous one, which is the expected behavior.
                    let new_items = self.interpreter.user_globals();
                    for PackageGlobal {
                        namespace,
                        name,
                        value,
                        is_test,
                    } in new_items
                    {
                        create_py_callable(
                            py,
                            make_callable,
                            &namespace,
                            &name,
                            value,
                            is_test,
                            &self.callable_owner,
                        )?;
                    }
                }
                value_to_pyobj(&self.interpreter, py, &value, &self.callable_owner)
            }
            Err(errors) => Err(QSharpError::new_err(format_errors(errors))),
        }
    }

    /// Sets the quantum seed for the interpreter.
    #[pyo3(signature=(seed=None))]
    fn set_quantum_seed(&mut self, seed: Option<u64>) {
        self.interpreter.set_quantum_seed(seed);
    }

    /// Sets the classical seed for the interpreter.
    #[pyo3(signature=(seed=None))]
    fn set_classical_seed(&mut self, seed: Option<u64>) {
        self.interpreter.set_classical_seed(seed);
    }

    /// Dumps the quantum state of the interpreter.
    /// Returns a tuple of (amplitudes, num_qubits), where amplitudes is a dictionary from integer indices to
    /// pairs of real and imaginary amplitudes.
    fn dump_machine(&mut self) -> StateDumpData {
        let (state, qubit_count) = self.interpreter.get_quantum_state();
        StateDumpData(DisplayableState(state, qubit_count))
    }

    /// Dumps a circuit showing the current state of the simulator.
    ///
    /// This circuit will contain the gates that have been applied
    /// in the simulator up to the current point.
    ///
    /// Requires the interpreter to be initialized with `trace_circuit=True`.
    fn dump_circuit(&mut self, py: Python) -> PyResult<Py<PyAny>> {
        if !self.trace_circuit {
            return Err(QSharpError::new_err(
                "to enable circuit dumping, the interpreter must be created with trace_circuit=True",
            ));
        }
        Circuit(self.interpreter.get_circuit()).into_py_any(py)
    }

    #[allow(clippy::too_many_arguments)]
    #[pyo3(signature=(entry_expr=None, callback=None, noise_config=None, noise=None, qubit_loss=None, callable=None, args=None, seed=None, sim_type=None, num_qubits=None, shot=0))]
    fn run(
        &mut self,
        py: Python,
        entry_expr: Option<&str>,
        callback: Option<Py<PyAny>>,
        noise_config: Option<&Bound<NoiseConfig>>,
        noise: Option<(f64, f64, f64)>,
        qubit_loss: Option<f64>,
        callable: Option<Py<PyAny>>,
        args: Option<Py<PyAny>>,
        seed: Option<u64>,
        sim_type: Option<&str>,
        num_qubits: Option<usize>,
        shot: u64,
    ) -> PyResult<Py<PyAny>> {
        let mut receiver = OptionalCallbackReceiver { callback, py };

        let callable_val = if let Some(callable) = callable {
            Some(extract_callable_value(py, &callable, &self.callable_owner)?)
        } else {
            None
        };

        let noise = match noise {
            None => None,
            Some((px, py, pz)) => match PauliNoise::from_probabilities(px, py, pz) {
                Ok(noise_struct) => Some(noise_struct),
                Err(error_message) => return Err(PyException::new_err(error_message)),
            },
        };

        // Convert NoiseConfig to a rust NoiseConfig.
        let noise_config: Option<qdk_simulators::noise_config::NoiseConfig<f64, f64>> =
            noise_config.map(|noise_config| unbind_noise_config(py, noise_config));

        let sim_type = sim_type
            .map(|s| match s {
                "sparse" => SimType::Sparse,
                "clifford" => SimType::Clifford(num_qubits.unwrap_or(1000)),
                _ => panic!("invalid sim_type {s}"),
            })
            .unwrap_or_default();

        let result = match callable_val {
            Some(callable) => {
                let args = prepare_callable_args(
                    &self.interpreter,
                    py,
                    &callable,
                    args,
                    &self.callable_owner,
                )?;

                self.interpreter.invoke_with_noise(
                    &mut receiver,
                    callable,
                    args,
                    noise,
                    qubit_loss,
                    noise_config,
                    seed,
                    shot,
                    sim_type,
                )
            }
            _ => self.interpreter.run(
                &mut receiver,
                entry_expr,
                noise,
                qubit_loss,
                noise_config,
                seed,
                shot,
                sim_type,
            ),
        };

        match result {
            Ok(value) => value_to_pyobj(&self.interpreter, py, &value, &self.callable_owner),
            Err(errors) => Err(QSharpError::new_err(format_errors(errors))),
        }
    }

    #[pyo3(signature=(callable, args=None, callback=None))]
    #[allow(clippy::needless_pass_by_value)]
    fn invoke(
        &mut self,
        py: Python,
        callable: Py<PyAny>,
        args: Option<Py<PyAny>>,
        callback: Option<Py<PyAny>>,
    ) -> PyResult<Py<PyAny>> {
        let callable = extract_callable_value(py, &callable, &self.callable_owner)?;
        let mut receiver = OptionalCallbackReceiver { callback, py };
        let args =
            prepare_callable_args(&self.interpreter, py, &callable, args, &self.callable_owner)?;

        match self.interpreter.invoke(&mut receiver, callable, args) {
            Ok(value) => value_to_pyobj(&self.interpreter, py, &value, &self.callable_owner),
            Err(errors) => Err(QSharpError::new_err(format_errors(errors))),
        }
    }

    #[pyo3(signature=(entry_expr=None, callable=None, args=None))]
    fn qir(
        &mut self,
        py: Python,
        entry_expr: Option<&str>,
        callable: Option<Py<PyAny>>,
        args: Option<Py<PyAny>>,
    ) -> PyResult<String> {
        let result = self.qir_with_diagnostics(py, entry_expr, callable, args)?;
        report_qir_warnings(py, result)
    }

    #[pyo3(signature=(entry_expr=None, callable=None, args=None))]
    fn qir_with_diagnostics(
        &mut self,
        py: Python,
        entry_expr: Option<&str>,
        callable: Option<Py<PyAny>>,
        args: Option<Py<PyAny>>,
    ) -> PyResult<QirOutput> {
        if let Some(entry_expr) = entry_expr {
            match self.interpreter.qirgen_with_diagnostics(entry_expr) {
                Ok(result) => Ok(qir_output(result)),
                Err(errors) => Err(QSharpError::new_err(format_errors(errors))),
            }
        } else {
            let callable = callable.ok_or_else(|| {
                QSharpError::new_err("either entry_expr or callable must be specified")
            })?;
            let callable = extract_callable_value(py, &callable, &self.callable_owner)?;
            let args = prepare_callable_args(
                &self.interpreter,
                py,
                &callable,
                args,
                &self.callable_owner,
            )?;
            match self
                .interpreter
                .qirgen_from_callable_with_diagnostics(&callable, args)
            {
                Ok(result) => Ok(qir_output(result)),
                Err(errors) => Err(QSharpError::new_err(format_errors(errors))),
            }
        }
    }

    /// Synthesizes a circuit for a Q# program. Either an entry
    /// expression or an operation must be provided.
    ///
    /// :param config: Circuit generation options.
    ///
    /// :param entry_expr: An entry expression.
    ///
    /// :param operation: The operation to synthesize. This can be a name of
    /// an operation of a lambda expression. The operation must take only
    /// qubits or arrays of qubits as parameters.
    ///
    /// :param callable: A callable to synthesize.
    ///
    /// :param args: The arguments to pass to the callable.
    ///
    /// :raises QSharpError: If there is an error synthesizing the circuit.
    #[pyo3(signature=(config, entry_expr=None,*, operation=None, callable=None, args=None))]
    fn circuit(
        &mut self,
        py: Python,
        config: &CircuitConfig,
        entry_expr: Option<String>,
        operation: Option<String>,
        callable: Option<Py<PyAny>>,
        args: Option<Py<PyAny>>,
    ) -> PyResult<Py<PyAny>> {
        let entrypoint = match (entry_expr, operation, callable) {
            (Some(entry_expr), None, None) => CircuitEntryPoint::EntryExpr(entry_expr),
            (None, Some(operation), None) => CircuitEntryPoint::Operation(operation),
            (None, None, Some(callable)) => {
                let callable = extract_callable_value(py, &callable, &self.callable_owner)?;
                let args = prepare_callable_args(
                    &self.interpreter,
                    py,
                    &callable,
                    args,
                    &self.callable_owner,
                )?;
                CircuitEntryPoint::Callable(callable, args)
            }
            _ => {
                return Err(PyException::new_err(
                    "either entry_expr or operation must be specified",
                ));
            }
        };

        let tracer_config = qsc::circuit::TracerConfig {
            max_operations: config
                .max_operations
                .unwrap_or(TracerConfig::DEFAULT_MAX_OPERATIONS),
            max_loop_iterations: config.max_loop_iterations,
            source_locations: config.source_locations,
            group_by_scope: config.group_by_scope,
            prune_classical_qubits: config.prune_classical_qubits,
        };

        let generation_method = if let Some(generation_method) = config.generation_method {
            generation_method.into()
        } else {
            qsc::interpret::CircuitGenerationMethod::ClassicalEval
        };

        match self
            .interpreter
            .circuit(entrypoint, generation_method, tracer_config)
        {
            Ok(circuit) => Circuit(circuit).into_py_any(py),
            Err(errors) => Err(QSharpError::new_err(format_errors(errors))),
        }
    }

    #[pyo3(signature=(job_params, entry_expr=None, callable=None, args=None))]
    fn estimate(
        &mut self,
        py: Python,
        job_params: &str,
        entry_expr: Option<&str>,
        callable: Option<Py<PyAny>>,
        args: Option<Py<PyAny>>,
    ) -> PyResult<String> {
        let results = if let Some(entry_expr) = entry_expr {
            estimate_expr(&mut self.interpreter, entry_expr, job_params)
        } else {
            let callable = callable.ok_or_else(|| {
                QSharpError::new_err("either entry_expr or callable must be specified")
            })?;
            let callable = extract_callable_value(py, &callable, &self.callable_owner)?;
            let args = prepare_callable_args(
                &self.interpreter,
                py,
                &callable,
                args,
                &self.callable_owner,
            )?;
            estimate_call(&mut self.interpreter, callable, args, job_params)
        };
        match results {
            Ok(estimate) => Ok(estimate),
            Err(errors) if matches!(errors[0], re::Error::Interpreter(_)) => {
                Err(QSharpError::new_err(format_errors(
                    errors
                        .into_iter()
                        .map(|e| match e {
                            re::Error::Interpreter(e) => e,
                            re::Error::Estimation(_) => unreachable!(),
                        })
                        .collect::<Vec<_>>(),
                )))
            }
            Err(errors) => Err(QSharpError::new_err(
                errors
                    .into_iter()
                    .map(|e| match e {
                        re::Error::Estimation(e) => e.to_string(),
                        re::Error::Interpreter(_) => unreachable!(),
                    })
                    .collect::<Vec<_>>()
                    .join("\n"),
            )),
        }
    }

    #[pyo3(signature=(entry_expr=None, callable=None, args=None))]
    fn logical_counts<'a>(
        &mut self,
        py: Python<'a>,
        entry_expr: Option<&str>,
        callable: Option<Py<PyAny>>,
        args: Option<Py<PyAny>>,
    ) -> PyResult<Bound<'a, PyDict>> {
        let results = if let Some(entry_expr) = entry_expr {
            logical_counts_expr(&mut self.interpreter, entry_expr)
        } else {
            let callable = callable.ok_or_else(|| {
                QSharpError::new_err("either entry_expr or callable must be specified")
            })?;
            let callable = extract_callable_value(py, &callable, &self.callable_owner)?;
            let args = prepare_callable_args(
                &self.interpreter,
                py,
                &callable,
                args,
                &self.callable_owner,
            )?;
            logical_counts_call(&mut self.interpreter, callable, args)
        };
        match results {
            Ok(counts) => {
                let dict = PyDict::new(py);
                dict.set_item("numQubits", counts.num_qubits)?;
                dict.set_item("tCount", counts.t_count)?;
                dict.set_item("rotationCount", counts.rotation_count)?;
                dict.set_item("rotationDepth", counts.rotation_depth)?;
                dict.set_item("cczCount", counts.ccz_count)?;
                dict.set_item("ccixCount", counts.ccix_count)?;
                dict.set_item("measurementCount", counts.measurement_count)?;
                if let Some(num_compute_qubits) = counts.num_compute_qubits {
                    dict.set_item("numComputeQubits", num_compute_qubits)?;
                }
                if let Some(read_from_memory_count) = counts.read_from_memory_count {
                    dict.set_item("readFromMemoryCount", read_from_memory_count)?;
                }
                if let Some(write_to_memory_count) = counts.write_to_memory_count {
                    dict.set_item("writeToMemoryCount", write_to_memory_count)?;
                }
                if let Some(approximate_replay_count) = counts.approximate_replay_count {
                    dict.set_item("approximateReplayCount", approximate_replay_count)?;
                }
                Ok(dict)
            }
            Err(errors) if matches!(errors[0], re::Error::Interpreter(_)) => {
                Err(QSharpError::new_err(format_errors(
                    errors
                        .into_iter()
                        .map(|e| match e {
                            re::Error::Interpreter(e) => e,
                            re::Error::Estimation(_) => unreachable!(),
                        })
                        .collect::<Vec<_>>(),
                )))
            }
            Err(errors) => Err(QSharpError::new_err(
                errors
                    .into_iter()
                    .map(|e| match e {
                        re::Error::Estimation(e) => e.to_string(),
                        re::Error::Interpreter(_) => unreachable!(),
                    })
                    .collect::<Vec<_>>()
                    .join("\n"),
            )),
        }
    }

    #[allow(clippy::needless_pass_by_value)] // PyO3 extracts Python integers into an owned Vec.
    #[pyo3(signature=(compute_capacities, policies, entry_expr=None, callable=None, args=None))]
    fn stream_psspc(
        &mut self,
        py: Python,
        compute_capacities: Vec<u64>,
        policies: Vec<PyRef<'_, crate::qre::PSSPC>>,
        entry_expr: Option<&str>,
        callable: Option<Py<PyAny>>,
        args: Option<Py<PyAny>>,
    ) -> PyResult<(Vec<Vec<crate::qre::Trace>>, u64)> {
        let entry = self.trace_entry(py, entry_expr, callable, args)?;
        let policies: Vec<_> = policies
            .into_iter()
            .map(|policy| policy.0.clone())
            .collect();
        let (layouts, width) =
            ::qre::stream_psspc(&mut self.interpreter, entry, &compute_capacities, &policies)
                .map_err(|error| match error {
                    ::qre::StreamError::Evaluation(errors) => {
                        QSharpError::new_err(format_errors(errors))
                    }
                    other => QSharpError::new_err(other.to_string()),
                })?;
        Ok((
            layouts
                .into_iter()
                .map(|group| {
                    group
                        .into_iter()
                        .map(crate::qre::Trace::from_qre_trace)
                        .collect()
                })
                .collect(),
            width,
        ))
    }

    #[pyo3(signature=(entry_expr=None, callable=None, args=None))]
    fn trace(
        &mut self,
        py: Python,
        entry_expr: Option<&str>,
        callable: Option<Py<PyAny>>,
        args: Option<Py<PyAny>>,
    ) -> PyResult<crate::qre::Trace> {
        let results = match self.trace_entry(py, entry_expr, callable, args)? {
            ::qre::TraceEntry::Expression(expr) => ::qre::trace_expr(&mut self.interpreter, expr),
            ::qre::TraceEntry::Callable(callable, args) => {
                ::qre::trace_call(&mut self.interpreter, callable, args)
            }
        };

        match results {
            Ok(trace) => Ok(crate::qre::Trace::from_qre_trace(trace)),
            Err(errors) => Err(QSharpError::new_err(format_errors(errors))),
        }
    }
}

impl Interpreter {
    fn trace_entry<'a>(
        &self,
        py: Python,
        entry_expr: Option<&'a str>,
        callable: Option<Py<PyAny>>,
        args: Option<Py<PyAny>>,
    ) -> PyResult<::qre::TraceEntry<'a>> {
        if let Some(expr) = entry_expr {
            return Ok(::qre::TraceEntry::Expression(expr));
        }
        let callable = callable.ok_or_else(|| {
            QSharpError::new_err("either entry_expr or callable must be specified")
        })?;
        let callable = extract_callable_value(py, &callable, &self.callable_owner)?;
        let args =
            prepare_callable_args(&self.interpreter, py, &callable, args, &self.callable_owner)?;
        Ok(::qre::TraceEntry::Callable(callable, args))
    }
}

/// Reflects an entry callable and converts its Python arguments.
/// Callers must first validate the handle with `extract_callable_value`.
/// Keeping extraction separate lets `run` check ownership before noise settings,
/// then prepare arguments after those settings have been validated.
fn prepare_callable_args(
    ctx: &interpret::Interpreter,
    py: Python,
    callable: &Value,
    args: Option<Py<PyAny>>,
    callable_owner: &Rc<()>,
) -> PyResult<Value> {
    let (input_ty, output_ty) = ctx
        .global_callable_ty(callable)
        .map_err(|error| PyTypeError::new_err(error.to_string()))?
        .ok_or(QSharpError::new_err("callable not found"))?;

    // If the types are not supported, we can't convert the arguments or return value.
    // Check this before trying to convert the arguments, and return an error if the types are not supported.
    if let Some(ty) = first_unsupported_interop_ty(ctx, &input_ty, false) {
        return Err(QSharpError::new_err(format!(
            "unsupported input type: `{ty}`"
        )));
    }
    if let Some(ty) = first_unsupported_interop_ty(ctx, &output_ty, false) {
        return Err(QSharpError::new_err(format!(
            "unsupported output type: `{ty}`"
        )));
    }

    // Convert the Python arguments to Q# values, treating None as an empty tuple aka `Unit`.
    if matches!(&input_ty, Ty::Tuple(tup) if tup.is_empty()) {
        // Special case for unit, where args should be None
        if args.is_some() {
            return Err(QSharpError::new_err("expected no arguments"));
        }
        Ok(Value::unit())
    } else {
        let Some(args) = args else {
            return Err(QSharpError::new_err(format!(
                "expected arguments of type `{input_ty}`"
            )));
        };
        // This conversion will produce errors if the types don't match or can't be converted.
        Ok(pyobj_to_value(ctx, py, &args, &input_ty, callable_owner)?)
    }
}

fn extract_callable_value(py: Python, callable: &Py<PyAny>, owner: &Rc<()>) -> PyResult<Value> {
    let callable_val = if let Ok(global_callable) = callable.extract::<GlobalCallable>(py) {
        check_callable_owner(&global_callable.1, owner)?;
        global_callable.0
    } else if let Ok(closure) = callable.extract::<Closure>(py) {
        check_callable_owner(&closure.1, owner)?;
        closure.0
    } else {
        return Err(QSharpError::new_err(
            "callable must be either a GlobalCallable or a Closure",
        ));
    };

    // Direct invocation targets cannot have applied functors. Callable arguments
    // use signature compatibility instead and can retain their functor applications.
    match &callable_val {
        Value::Closure(closure) if closure.functor == FunctorApp::default() => {}
        Value::Global(_, functor) if *functor == FunctorApp::default() => {}
        Value::GlobalWithArgs(global) if global.functor == FunctorApp::default() => {}
        Value::Closure(_) | Value::Global(..) | Value::GlobalWithArgs(..) => {
            return Err(QSharpError::new_err(
                "callable must have no applied functors (`Adjoint` or `Controlled`)",
            ));
        }
        _ => {
            return Err(QSharpError::new_err(
                "callable must be either a GlobalCallable or a Closure",
            ));
        }
    }

    Ok(callable_val)
}

#[pyfunction]
pub fn compile_visual_circuit_to_qsharp(
    file_name: &str,
    circuit_json: &str,
    index: usize,
    program_type: ProgramType,
) -> PyResult<(String, String)> {
    let operation_name = sanitize_name(file_name);
    let source = match program_type {
        ProgramType::File => circuit_to_standalone_qsharp(&operation_name, circuit_json, index),
        ProgramType::Operation => circuits_to_qsharp(&operation_name, circuit_json),
        ProgramType::Fragments => Err(
            "Visual circuit import supports ProgramType.File and ProgramType.Operation only."
                .to_string(),
        ),
    };
    match source {
        Ok(source) => Ok((operation_name, source)),
        Err(error) => Err(QSharpError::new_err(error)),
    }
}

#[pyfunction]
pub fn physical_estimates(logical_resources: &str, job_params: &str) -> PyResult<String> {
    match re::estimate_physical_resources_from_json(logical_resources, job_params) {
        Ok(estimates) => Ok(estimates),
        Err(error) => Err(QSharpError::new_err(error.to_string())),
    }
}

create_exception!(
    module,
    QSharpError,
    pyo3::exceptions::PyException,
    "An error returned from the Q# interpreter."
);

create_exception!(
    module,
    QasmError,
    pyo3::exceptions::PyException,
    "An error raised while parsing, analyzing, compiling, or running OpenQASM."
);

create_exception!(
    module,
    StimError,
    pyo3::exceptions::PyException,
    "An error returned from the Stim compiler."
);

pub(crate) fn format_errors(errors: Vec<interpret::Error>) -> String {
    errors
        .into_iter()
        .map(|e| format_error(&e))
        .collect::<Vec<_>>()
        .join("\n")
}

pub(crate) fn format_error(e: &interpret::Error) -> String {
    let mut message = String::new();
    if let Some(stack_trace) = e.stack_trace() {
        write!(message, "{stack_trace}").expect("write should succeed");
    }
    let additional_help = python_help(e);
    let report = Report::new(e.clone());
    write!(message, "{report:?}")
        .unwrap_or_else(|err| panic!("writing error failed: {err} error was: {e:?}"));
    if let Some(additional_help) = additional_help {
        writeln!(message, "{additional_help}").expect("write should succeed");
    }
    message
}

/// Additional help text for an error specific to the Python module
fn python_help(error: &interpret::Error) -> Option<String> {
    if matches!(error, interpret::Error::UnsupportedRuntimeCapabilities) {
        Some("Unsupported target profile. Initialize Q# by running `qsharp.init(target_profile=qsharp.TargetProfile.Base)` before performing code generation.".into())
    } else {
        None
    }
}

#[pyclass]
pub(crate) struct Output(DisplayableOutput);

#[pymethods]
/// An output returned from the Q# interpreter.
/// Outputs can be a state dumps or messages. These are normally printed to the console.
impl Output {
    fn __repr__(&self) -> String {
        match &self.0 {
            DisplayableOutput::State(state) => state.to_plain(),
            DisplayableOutput::Matrix(matrix) => matrix.to_plain(),
            DisplayableOutput::Message(msg) => msg.clone(),
        }
    }

    fn __str__(&self) -> String {
        self.__repr__()
    }

    fn _repr_markdown_(&self) -> Option<String> {
        match &self.0 {
            DisplayableOutput::State(state) => {
                let latex = if let Some(latex) = state.to_latex() {
                    format!("\n\n{latex}")
                } else {
                    String::default()
                };
                Some(format!("{}{latex}", state.to_html()))
            }
            DisplayableOutput::Message(_) => None,
            DisplayableOutput::Matrix(matrix) => Some(matrix.to_latex()),
        }
    }

    fn state_dump(&self) -> Option<StateDumpData> {
        match &self.0 {
            DisplayableOutput::State(state) => Some(StateDumpData(state.clone())),
            DisplayableOutput::Matrix(_) | DisplayableOutput::Message(_) => None,
        }
    }

    fn is_state_dump(&self) -> bool {
        matches!(&self.0, DisplayableOutput::State(_))
    }

    fn is_matrix(&self) -> bool {
        matches!(&self.0, DisplayableOutput::Matrix(_))
    }

    fn is_message(&self) -> bool {
        matches!(&self.0, DisplayableOutput::Message(_))
    }
}

#[pyclass]
/// Captured simulation state dump.
pub(crate) struct StateDumpData(pub(crate) DisplayableState);

#[pymethods]
impl StateDumpData {
    fn get_dict<'a>(&self, py: Python<'a>) -> PyResult<Bound<'a, PyDict>> {
        let dict = rustc_hash::FxHashMap::from_iter(self.0.0.clone());
        dict.into_pyobject(py)
    }

    #[getter]
    fn get_qubit_count(&self) -> usize {
        self.0.1
    }

    fn __len__(&self) -> usize {
        self.0.0.len()
    }

    fn __repr__(&self) -> String {
        self.0.to_plain()
    }

    fn __str__(&self) -> String {
        self.__repr__()
    }

    fn _repr_markdown_(&self) -> String {
        let latex = if let Some(latex) = self.0.to_latex() {
            format!("\n\n{latex}")
        } else {
            String::default()
        };
        format!("{}{latex}", self.0.to_html())
    }

    fn _repr_latex_(&self) -> Option<String> {
        self.0.to_latex()
    }
}

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
#[pyclass(eq, eq_int, from_py_object, ord)]
/// A Q# measurement result.
pub(crate) enum Result {
    Zero,
    One,
    Loss,
}

impl From<Result> for qsc::interpret::Result {
    fn from(value: Result) -> Self {
        match value {
            Result::Loss => qsc::interpret::Result::Loss,
            Result::One | Result::Zero => qsc::interpret::Result::Val(value == Result::One),
        }
    }
}

#[pymethods]
impl Result {
    #[allow(clippy::trivially_copy_pass_by_ref)]
    fn __repr__(&self) -> String {
        match self {
            Result::Zero => "Zero".to_owned(),
            Result::One => "One".to_owned(),
            Result::Loss => "Loss".to_owned(),
        }
    }

    #[allow(clippy::trivially_copy_pass_by_ref)]
    fn __str__(&self) -> String {
        self.__repr__()
    }

    #[allow(clippy::trivially_copy_pass_by_ref)]
    fn __hash__(&self) -> u32 {
        match self {
            Result::Zero => 0,
            Result::One => 1,
            Result::Loss => 2,
        }
    }
}

#[derive(Clone, Copy, PartialEq)]
#[pyclass(eq, eq_int, from_py_object)]
/// A Q# Pauli operator.
pub(crate) enum Pauli {
    I,
    X,
    Y,
    Z,
}

impl From<Pauli> for fir::Pauli {
    fn from(value: Pauli) -> Self {
        match value {
            Pauli::I => fir::Pauli::I,
            Pauli::X => fir::Pauli::X,
            Pauli::Y => fir::Pauli::Y,
            Pauli::Z => fir::Pauli::Z,
        }
    }
}

pub(crate) struct OptionalCallbackReceiver<'a> {
    pub(crate) callback: Option<Py<PyAny>>,
    pub(crate) py: Python<'a>,
}

impl Receiver for OptionalCallbackReceiver<'_> {
    fn state(
        &mut self,
        state: Vec<(BigUint, Complex64)>,
        qubit_count: usize,
    ) -> core::result::Result<(), Error> {
        if let Some(callback) = &self.callback {
            let out = DisplayableOutput::State(DisplayableState(state, qubit_count));
            callback
                .call1(
                    self.py,
                    PyTuple::new(
                        self.py,
                        &[Py::new(self.py, Output(out)).expect("should be able to create output")],
                    )
                    .map_err(|_| Error)?,
                )
                .map_err(|_| Error)?;
        }
        Ok(())
    }

    fn matrix(&mut self, matrix: Vec<Vec<Complex64>>) -> std::result::Result<(), Error> {
        if let Some(callback) = &self.callback {
            let out = DisplayableOutput::Matrix(DisplayableMatrix(matrix));
            callback
                .call1(
                    self.py,
                    PyTuple::new(
                        self.py,
                        &[Py::new(self.py, Output(out)).expect("should be able to create output")],
                    )
                    .map_err(|_| Error)?,
                )
                .map_err(|_| Error)?;
        }
        Ok(())
    }

    fn message(&mut self, msg: &str) -> core::result::Result<(), Error> {
        if let Some(callback) = &self.callback {
            let out = DisplayableOutput::Message(msg.to_owned());
            callback
                .call1(
                    self.py,
                    PyTuple::new(
                        self.py,
                        &[Py::new(self.py, Output(out)).expect("should be able to create output")],
                    )
                    .map_err(|_| Error)?,
                )
                .map_err(|_| Error)?;
        }
        Ok(())
    }
}

#[pyclass]
pub(crate) struct CircuitConfig {
    #[pyo3(get, set)]
    pub(crate) max_operations: Option<usize>,
    #[pyo3(get, set)]
    pub(crate) max_loop_iterations: Option<usize>,
    #[pyo3(get, set)]
    pub(crate) generation_method: Option<CircuitGenerationMethod>,
    #[pyo3(get, set)]
    pub(crate) source_locations: bool,
    #[pyo3(get, set)]
    pub(crate) group_by_scope: bool,
    #[pyo3(get, set)]
    pub(crate) prune_classical_qubits: bool,
}

#[pymethods]
impl CircuitConfig {
    #[new]
    #[pyo3(signature=(*,max_operations=None, max_loop_iterations=None, generation_method=None, source_locations=false, group_by_scope=false, prune_classical_qubits=false))]
    fn new(
        max_operations: Option<usize>,
        max_loop_iterations: Option<usize>,
        generation_method: Option<CircuitGenerationMethod>,
        source_locations: bool,
        group_by_scope: bool,
        prune_classical_qubits: bool,
    ) -> Self {
        Self {
            max_operations,
            max_loop_iterations,
            generation_method,
            source_locations,
            group_by_scope,
            prune_classical_qubits,
        }
    }
}

#[pyclass(from_py_object)]
#[derive(Clone, Copy)]
pub(crate) enum CircuitGenerationMethod {
    ClassicalEval,
    Simulate,
    Static,
}

impl From<CircuitGenerationMethod> for qsc::interpret::CircuitGenerationMethod {
    fn from(value: CircuitGenerationMethod) -> Self {
        match value {
            CircuitGenerationMethod::ClassicalEval => {
                qsc::interpret::CircuitGenerationMethod::ClassicalEval
            }
            CircuitGenerationMethod::Simulate => qsc::interpret::CircuitGenerationMethod::Simulate,
            CircuitGenerationMethod::Static => qsc::interpret::CircuitGenerationMethod::Static,
        }
    }
}

#[pyclass]
pub(crate) struct Circuit(pub qsc::circuit::Circuit);

#[pymethods]
impl Circuit {
    fn __repr__(&self) -> String {
        // Disable rendering source locations for user-facing string representation,
        // as they make the circuit look cluttered.
        self.0.display_no_locations().to_string()
    }

    fn __str__(&self) -> String {
        self.__repr__()
    }

    fn json(&self, _py: Python) -> PyResult<String> {
        serde_json::to_string(&self.0).map_err(|e| PyException::new_err(e.to_string()))
    }
}

trait IntoPyErr {
    fn into_py_err(self) -> PyErr;
}

impl IntoPyErr for Report {
    fn into_py_err(self) -> PyErr {
        PyException::new_err(format!("{self:?}"))
    }
}

impl<E> IntoPyErr for Vec<E>
where
    E: Diagnostic + Send + Sync + 'static,
{
    fn into_py_err(self) -> PyErr {
        let mut message = String::new();
        for diag in self {
            let report = Report::new(diag);
            writeln!(message, "{report:?}").expect("string should be writable");
        }
        PyException::new_err(message)
    }
}

/// An opaque Q# global handle accepted by its originating interpreter's APIs.
/// Retains checked type arguments and an ownership token, not the interpreter itself.
#[pyclass(from_py_object, unsendable)]
#[derive(Clone)]
struct GlobalCallable(Value, Rc<()>);

impl GlobalCallable {
    fn new(val: Value, owner: &Rc<()>) -> Self {
        match val {
            val @ (Value::Global(..) | Value::GlobalWithArgs(..)) => {
                GlobalCallable(val, Rc::clone(owner))
            }
            _ => panic!("expected global callable"),
        }
    }
}

/// An opaque Q# closure handle with captured values and lexical type evidence.
/// Its ownership token prevents use with another interpreter without retaining
/// the original interpreter. For codegen, pass it as an argument to a global wrapper.
#[pyclass(from_py_object, unsendable)]
#[derive(Clone)]
struct Closure(Value, Rc<()>);

impl Closure {
    fn new(val: Value, owner: &Rc<()>) -> Self {
        match val {
            val @ Value::Closure(..) => Closure(val, Rc::clone(owner)),
            _ => panic!("expected closure"),
        }
    }
}

fn check_callable_owner(actual: &Rc<()>, expected: &Rc<()>) -> PyResult<()> {
    if Rc::ptr_eq(actual, expected) {
        Ok(())
    } else {
        Err(QSharpError::new_err(
            "This callable belongs to a different Context.",
        ))
    }
}

/// Create a Python callable from a Q# callable and adds it to the given environment.
fn create_py_callable(
    py: Python,
    make_callable: &Py<PyAny>,
    namespace: &[Rc<str>],
    name: &str,
    val: Value,
    is_test: bool,
    owner: &Rc<()>,
) -> PyResult<()> {
    if namespace.is_empty() && name.starts_with(".lambda") {
        // We don't want to bind auto-generated lambda callables.
        return Ok(());
    }

    let args = (
        Py::new(py, GlobalCallable::new(val, owner)).expect("should be able to create callable"), // callable id
        PyList::new(py, namespace.iter().map(ToString::to_string))?, // namespace as string array
        PyString::new(py, name),                                     // name of callable
        PyBool::new(py, is_test), // whether the callable has the @Test attribute
    );

    // Call into the Python layer to create the function wrapping the callable invocation.
    make_callable.call1(py, args)?;

    Ok(())
}

/// Create a Python class from a Q# type and adds it to the given environment.
fn create_py_class(
    ctx: &interpret::Interpreter,
    py: Python,
    make_class: &Py<PyAny>,
    namespace: &[Rc<str>],
    name: &str,
    ty: &Ty,
) -> PyResult<()> {
    let Some(type_ir) = type_ir_from_qsharp_ty(ctx, ty) else {
        // If the UDT can't be expressed in Python, we don't want to raise
        // an error, instead we just don't define that type in `qsharp.code.*`.
        return Ok(());
    };

    let args = (
        Py::new(py, type_ir).expect("should be able to create callable"), // callable id
        PyList::new(py, namespace.iter().map(ToString::to_string))?, // namespace as string array
        PyString::new(py, name),                                     // name of callable
    );

    // Call into the Python layer to create the function wrapping the callable invocation.
    make_class.call1(py, args)?;

    Ok(())
}
