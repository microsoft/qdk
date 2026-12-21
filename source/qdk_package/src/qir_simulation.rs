// Copyright (c) Microsoft Corporation.
// Licensed under the MIT License.

mod correlated_noise;
pub(crate) mod cpu_simulators;
pub(crate) mod gpu_full_state;

use std::fmt::{Display, Write};

use crate::qir_simulation::correlated_noise::parse_noise_table;

use num_traits::{Float, Unsigned};
use pyo3::{
    Bound, FromPyObject, Py, PyAny, PyRef, PyResult, Python,
    exceptions::{PyAttributeError, PyKeyError, PyTypeError, PyValueError},
    pybacked::PyBackedStr,
    pyclass, pymethods,
    types::{PyAnyMethods, PyDict, PyTuple},
};
use qdk_simulators::{
    bytecode,
    noise_config::{PauliAndLossString, encode_pauli, is_pauli_identity},
};
use rustc_hash::FxHashMap;

type Probability = f64;

#[allow(
    clippy::upper_case_acronyms,
    reason = "these gates are named as in the rest of our stack"
)]
#[derive(Clone, Copy, Debug, PartialEq)]
#[pyclass(eq, eq_int, from_py_object)]
pub enum QirInstructionId {
    I,
    H,
    X,
    Y,
    Z,
    S,
    SAdj,
    SX,
    SXAdj,
    T,
    TAdj,
    CNOT,
    CX,
    CY,
    CZ,
    CCX,
    SWAP,
    RX,
    RY,
    RZ,
    RXX,
    RYY,
    RZZ,
    RESET,
    M,
    MResetZ,
    MZ,
    Move,
    ReadResult,
    ResultRecordOutput,
    BoolRecordOutput,
    IntRecordOutput,
    DoubleRecordOutput,
    TupleRecordOutput,
    ArrayRecordOutput,
    ReadoutNoise,
    /// This is really a family of instructions.
    /// All instructions in the intrinsics fields of the [`NoiseConfig`]
    /// are mapped to this `QirInstructionId`.
    CorrelatedNoise,
    /// New native measurements appended to the end to avoid shifting existing instruction IDs.
    MX,
    MY,
    MXX,
    MYY,
    MZZ,
    MZY,
}

#[derive(Debug)]
#[pyclass(module = "qdk._native")]
#[derive(FromPyObject)]
pub enum QirInstruction {
    OneQubitGate(QirInstructionId, u32),
    TwoQubitGate(QirInstructionId, u32, u32),
    OneQubitRotationGate(QirInstructionId, f64, u32),
    // Must come before `TwoQubitRotationGate`: `FromPyObject` tries variants in order, and a
    // Python int also converts to `f64`, so `(id, q1, q2, q3)` would otherwise match as a rotation.
    ThreeQubitGate(QirInstructionId, u32, u32, u32),
    TwoQubitRotationGate(QirInstructionId, f64, u32, u32),
    OutputRecording(QirInstructionId, String, String), // inst, value, tag
    CorrelatedNoise(
        QirInstructionId,
        u32,      /* table id */
        Vec<u32>, /* qubit args */
    ),
    ReadoutNoise(QirInstructionId, f64, f64, u32),
}

/// Specifies the behavior of a multi-qubit gate when at least one of its
/// qubit operands is lost. Mirrors [`qdk_simulators::noise_config::LossPolicy`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[pyclass(eq, eq_int, from_py_object, module = "qdk._native")]
pub enum LossPolicy {
    #[pyo3(name = "SKIP")]
    Skip = 0,
    #[pyo3(name = "PROPAGATE")]
    Propagate = 1,
    #[pyo3(name = "DEGRADE")]
    Degrade = 2,
    #[pyo3(name = "RESIDUAL_S_DAGGER")]
    ResidualSDagger = 3,
    #[pyo3(name = "APPLY_ANYWAY")]
    ApplyAnyway = 4,
}

impl Display for LossPolicy {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let name = match self {
            LossPolicy::Skip => "SKIP",
            LossPolicy::Propagate => "PROPAGATE",
            LossPolicy::Degrade => "DEGRADE",
            LossPolicy::ResidualSDagger => "RESIDUAL_S_DAGGER",
            LossPolicy::ApplyAnyway => "APPLY_ANYWAY",
        };
        write!(f, "{name}")
    }
}

impl From<LossPolicy> for qdk_simulators::noise_config::LossPolicy {
    fn from(value: LossPolicy) -> Self {
        match value {
            LossPolicy::Skip => Self::Skip,
            LossPolicy::Propagate => Self::Propagate,
            LossPolicy::Degrade => Self::Degrade,
            LossPolicy::ResidualSDagger => Self::ResidualSDagger,
            LossPolicy::ApplyAnyway => Self::ApplyAnyway,
        }
    }
}

impl From<qdk_simulators::noise_config::LossPolicy> for LossPolicy {
    fn from(value: qdk_simulators::noise_config::LossPolicy) -> Self {
        match value {
            qdk_simulators::noise_config::LossPolicy::Skip => Self::Skip,
            qdk_simulators::noise_config::LossPolicy::Propagate => Self::Propagate,
            qdk_simulators::noise_config::LossPolicy::Degrade => Self::Degrade,
            qdk_simulators::noise_config::LossPolicy::ResidualSDagger => Self::ResidualSDagger,
            qdk_simulators::noise_config::LossPolicy::ApplyAnyway => Self::ApplyAnyway,
        }
    }
}

#[derive(Debug)]
#[pyclass(module = "qdk._native")]
pub struct NoiseConfig {
    #[pyo3(get)]
    pub i: Py<NoiseTable>,
    #[pyo3(get)]
    pub x: Py<NoiseTable>,
    #[pyo3(get)]
    pub y: Py<NoiseTable>,
    #[pyo3(get)]
    pub z: Py<NoiseTable>,
    #[pyo3(get)]
    pub h: Py<NoiseTable>,
    #[pyo3(get)]
    pub s: Py<NoiseTable>,
    #[pyo3(get)]
    pub s_adj: Py<NoiseTable>,
    #[pyo3(get)]
    pub t: Py<NoiseTable>,
    #[pyo3(get)]
    pub t_adj: Py<NoiseTable>,
    #[pyo3(get)]
    pub sx: Py<NoiseTable>,
    #[pyo3(get)]
    pub sx_adj: Py<NoiseTable>,
    #[pyo3(get)]
    pub rx: Py<NoiseTable>,
    #[pyo3(get)]
    pub ry: Py<NoiseTable>,
    #[pyo3(get)]
    pub rz: Py<NoiseTable>,
    #[pyo3(get)]
    pub cx: Py<NoiseTable>,
    #[pyo3(get)]
    pub cy: Py<NoiseTable>,
    #[pyo3(get)]
    pub cz: Py<NoiseTable>,
    #[pyo3(get)]
    pub rxx: Py<NoiseTable>,
    #[pyo3(get)]
    pub ryy: Py<NoiseTable>,
    #[pyo3(get)]
    pub rzz: Py<NoiseTable>,
    #[pyo3(get)]
    pub swap: Py<NoiseTable>,
    #[pyo3(get)]
    pub ccx: Py<NoiseTable>,
    #[pyo3(get)]
    pub mov: Py<NoiseTable>,
    #[pyo3(get)]
    pub mx: Py<NoiseTable>,
    #[pyo3(get)]
    pub my: Py<NoiseTable>,
    #[pyo3(get)]
    pub mz: Py<NoiseTable>,
    #[pyo3(get)]
    pub mresetz: Py<NoiseTable>,
    #[pyo3(get)]
    pub mxx: Py<NoiseTable>,
    #[pyo3(get)]
    pub myy: Py<NoiseTable>,
    #[pyo3(get)]
    pub mzz: Py<NoiseTable>,
    #[pyo3(get)]
    pub mzy: Py<NoiseTable>,
    // Idle noise parameters not yet supported
    // #[pyo3(get)]
    // pub idle: Py<IdleNoiseParams>,
    #[pyo3(get)]
    pub intrinsics: Py<NoiseIntrinsicsTable>,
}

#[pymethods]
impl NoiseConfig {
    #[new]
    fn new(py: Python) -> PyResult<Self> {
        bind_noise_config(
            py,
            &<qdk_simulators::noise_config::NoiseConfig<f64, f64>>::NOISELESS,
        )
    }

    fn intrinsic<'py>(
        &'py mut self,
        py: Python<'py>,
        name: &str,
        num_qubits: u32,
    ) -> PyResult<Py<NoiseTable>> {
        if self.intrinsics.borrow(py).contains_key(name) {
            Ok(self
                .intrinsics
                .borrow(py)
                .get(py, name)
                .expect("the key should be in the table"))
        } else {
            let new_table = Py::new(
                py,
                from_qdk_simulators_noise_table(
                    &qdk_simulators::noise_config::NoiseTable::<f64>::noiseless(num_qubits),
                    "",
                ),
            )?;
            self.intrinsics
                .borrow_mut(py)
                .insert(name.to_string(), new_table);
            Ok(self
                .intrinsics
                .borrow(py)
                .get(py, name)
                .expect("the key should be in the table"))
        }
    }

    fn load_csv_dir(&mut self, py: Python<'_>, dir_path: &str) -> PyResult<()> {
        use rayon::prelude::*;

        // Get all valid file paths.
        // Use entry.file_type() instead of path.is_file() to avoid an
        // extra stat syscall per entry (the OS caches the type in the
        // directory listing).
        let paths: Vec<_> = std::fs::read_dir(dir_path)?
            .filter_map(std::result::Result::ok)
            .filter(|e| {
                e.file_type().is_ok_and(|ft| ft.is_file())
                    && e.path().extension() == Some("csv".as_ref())
            })
            .map(|e| e.path())
            .collect();

        // Release the GIL while doing file I/O and parsing — none of
        // this work touches Python objects.
        let results: Vec<_> = py.detach(|| {
            paths
                .par_iter()
                .map(|path| {
                    let contents = std::fs::read_to_string(path)?;
                    let filename = path
                        .file_stem()
                        .expect("file should have a name")
                        .to_str()
                        .expect("file name should be a valid unicode string");
                    parse_noise_table(&contents)
                        .map(|table| (filename.to_string(), table))
                        .map_err(pyo3::PyErr::from)
                })
                .collect::<Result<Vec<_>, _>>()
        })?;

        // Insert into Python objects on the main thread (GIL required).
        for (name, table) in results {
            let new_table = Py::new(py, table)?;
            self.intrinsics.borrow_mut(py).insert(name, new_table);
        }

        Ok(())
    }
}

fn generic_float_cast<T: Float, Q: Float>(value: T) -> Q {
    // SAFETY:
    //   Casts from f32 to f32, f32 to f64, and f64 to f64 work without issue.
    //   Casting from f64 to f32 will also work but there might be truncation.
    num_traits::NumCast::from(value).expect("casting f64 to f32 should succeed")
}

fn bind_noise_config<T: Float, Q: Float>(
    py: Python,
    value: &qdk_simulators::noise_config::NoiseConfig<T, Q>,
) -> PyResult<NoiseConfig> {
    Ok(NoiseConfig {
        i: Py::new(py, from_qdk_simulators_noise_table(&value.i, "i"))?,
        x: Py::new(py, from_qdk_simulators_noise_table(&value.x, "x"))?,
        y: Py::new(py, from_qdk_simulators_noise_table(&value.y, "y"))?,
        z: Py::new(py, from_qdk_simulators_noise_table(&value.z, "z"))?,
        h: Py::new(py, from_qdk_simulators_noise_table(&value.h, "h"))?,
        s: Py::new(py, from_qdk_simulators_noise_table(&value.s, "s"))?,
        s_adj: Py::new(py, from_qdk_simulators_noise_table(&value.s_adj, "s_adj"))?,
        t: Py::new(py, from_qdk_simulators_noise_table(&value.t, "t"))?,
        t_adj: Py::new(py, from_qdk_simulators_noise_table(&value.t_adj, "t_adj"))?,
        sx: Py::new(py, from_qdk_simulators_noise_table(&value.sx, "sx"))?,
        sx_adj: Py::new(py, from_qdk_simulators_noise_table(&value.sx_adj, "sx_adj"))?,
        rx: Py::new(py, from_qdk_simulators_noise_table(&value.rx, "rx"))?,
        ry: Py::new(py, from_qdk_simulators_noise_table(&value.ry, "ry"))?,
        rz: Py::new(py, from_qdk_simulators_noise_table(&value.rz, "rz"))?,
        cx: Py::new(py, from_qdk_simulators_noise_table(&value.cx, "cx"))?,
        cy: Py::new(py, from_qdk_simulators_noise_table(&value.cy, "cy"))?,
        cz: Py::new(py, from_qdk_simulators_noise_table(&value.cz, "cz"))?,
        rxx: Py::new(py, from_qdk_simulators_noise_table(&value.rxx, "rxx"))?,
        ryy: Py::new(py, from_qdk_simulators_noise_table(&value.ryy, "ryy"))?,
        rzz: Py::new(py, from_qdk_simulators_noise_table(&value.rzz, "rzz"))?,
        swap: Py::new(py, from_qdk_simulators_noise_table(&value.swap, "swap"))?,
        ccx: Py::new(py, from_qdk_simulators_noise_table(&value.ccx, "ccx"))?,
        mov: Py::new(py, from_qdk_simulators_noise_table(&value.mov, "mov"))?,
        mx: Py::new(py, from_qdk_simulators_noise_table(&value.mx, "mx"))?,
        my: Py::new(py, from_qdk_simulators_noise_table(&value.my, "my"))?,
        mz: Py::new(py, from_qdk_simulators_noise_table(&value.mz, "mz"))?,
        mresetz: Py::new(
            py,
            from_qdk_simulators_noise_table(&value.mresetz, "mresetz"),
        )?,
        mxx: Py::new(py, from_qdk_simulators_noise_table(&value.mxx, "mxx"))?,
        myy: Py::new(py, from_qdk_simulators_noise_table(&value.myy, "myy"))?,
        mzz: Py::new(py, from_qdk_simulators_noise_table(&value.mzz, "mzz"))?,
        mzy: Py::new(py, from_qdk_simulators_noise_table(&value.mzy, "mzy"))?,
        // idle: Py::new(py, IdleNoiseParams::from(value.idle))?,
        intrinsics: Py::new(py, NoiseIntrinsicsTable::default())?,
    })
}

/// Builds a Python [`NoiseConfig`] for the Stim-to-QIR path, populating the
/// intrinsics table from the Rust intrinsics map. The intrinsics handling is
/// specific to Stim, so it lives here rather than in the general
/// [`bind_noise_config`].
pub(crate) fn bind_stim_noise_config<T: Float, Q: Float>(
    py: Python,
    value: &qdk_simulators::noise_config::NoiseConfig<T, Q>,
) -> PyResult<NoiseConfig> {
    let mut config = bind_noise_config(py, value)?;
    config.intrinsics = Py::new(py, to_stim_intrinsics_table(py, &value.intrinsics)?)?;
    Ok(config)
}

/// Builds a Python [`NoiseIntrinsicsTable`] from the Rust intrinsics map,
/// preserving each intrinsic's id and naming it `noise_intrinsic_{id}` so the
/// name matches the call emitted by the Stim-to-QIR compiler.
fn to_stim_intrinsics_table<Q: Float>(
    py: Python,
    intrinsics: &FxHashMap<u32, qdk_simulators::noise_config::NoiseTable<Q>>,
) -> PyResult<NoiseIntrinsicsTable> {
    let mut table = FxHashMap::default();
    let mut next_id = 0u32;
    for (id, noise_table) in intrinsics {
        let name = format!("noise_intrinsic_{id}");
        table.insert(
            name,
            (
                *id,
                Py::new(py, from_qdk_simulators_noise_table(noise_table, ""))?,
            ),
        );
        next_id = next_id.max(*id + 1);
    }
    Ok(NoiseIntrinsicsTable { next_id, table })
}

pub(crate) fn unbind_noise_config<T: Float, Q: Float>(
    py: Python,
    value: &Bound<NoiseConfig>,
) -> qdk_simulators::noise_config::NoiseConfig<T, Q> {
    let value = value.borrow();
    qdk_simulators::noise_config::NoiseConfig {
        i: from_noise_table_ref(value.i.borrow(py)),
        x: from_noise_table_ref(value.x.borrow(py)),
        y: from_noise_table_ref(value.y.borrow(py)),
        z: from_noise_table_ref(value.z.borrow(py)),
        h: from_noise_table_ref(value.h.borrow(py)),
        s: from_noise_table_ref(value.s.borrow(py)),
        s_adj: from_noise_table_ref(value.s_adj.borrow(py)),
        t: from_noise_table_ref(value.t.borrow(py)),
        t_adj: from_noise_table_ref(value.t_adj.borrow(py)),
        sx: from_noise_table_ref(value.sx.borrow(py)),
        sx_adj: from_noise_table_ref(value.sx_adj.borrow(py)),
        rx: from_noise_table_ref(value.rx.borrow(py)),
        ry: from_noise_table_ref(value.ry.borrow(py)),
        rz: from_noise_table_ref(value.rz.borrow(py)),
        cx: from_noise_table_ref(value.cx.borrow(py)),
        cy: from_noise_table_ref(value.cy.borrow(py)),
        cz: from_noise_table_ref(value.cz.borrow(py)),
        rxx: from_noise_table_ref(value.rxx.borrow(py)),
        ryy: from_noise_table_ref(value.ryy.borrow(py)),
        rzz: from_noise_table_ref(value.rzz.borrow(py)),
        swap: from_noise_table_ref(value.swap.borrow(py)),
        ccx: from_noise_table_ref(value.ccx.borrow(py)),
        mov: from_noise_table_ref(value.mov.borrow(py)),
        mx: from_noise_table_ref(value.mx.borrow(py)),
        my: from_noise_table_ref(value.my.borrow(py)),
        mz: from_noise_table_ref(value.mz.borrow(py)),
        mresetz: from_noise_table_ref(value.mresetz.borrow(py)),
        mxx: from_noise_table_ref(value.mxx.borrow(py)),
        myy: from_noise_table_ref(value.myy.borrow(py)),
        mzz: from_noise_table_ref(value.mzz.borrow(py)),
        mzy: from_noise_table_ref(value.mzy.borrow(py)),
        idle: qdk_simulators::noise_config::IdleNoiseParams::NOISELESS, // _from_idle_noise_params_ref(value.idle.borrow(py)),
        intrinsics: from_intrinsics_table_ref(py, value.intrinsics.borrow(py)),
    }
}

#[derive(Clone, Copy, Debug)]
#[pyclass(from_py_object, module = "qdk._native")]
pub struct IdleNoiseParams {
    #[pyo3(get, set)]
    pub s_probability: Probability,
}

#[pymethods]
impl IdleNoiseParams {
    #[new]
    fn new() -> Self {
        IdleNoiseParams { s_probability: 0.0 }
    }
}

impl From<IdleNoiseParams> for qdk_simulators::noise_config::IdleNoiseParams {
    fn from(value: IdleNoiseParams) -> Self {
        qdk_simulators::noise_config::IdleNoiseParams {
            #[allow(clippy::cast_possible_truncation)]
            s_probability: value.s_probability as f32,
        }
    }
}

#[allow(clippy::needless_pass_by_value, reason = "we are passing a reference")]
fn _from_idle_noise_params_ref(
    value: PyRef<'_, IdleNoiseParams>,
) -> qdk_simulators::noise_config::IdleNoiseParams {
    qdk_simulators::noise_config::IdleNoiseParams {
        #[allow(clippy::cast_possible_truncation)]
        s_probability: value.s_probability as f32,
    }
}

impl From<qdk_simulators::noise_config::IdleNoiseParams> for IdleNoiseParams {
    fn from(value: qdk_simulators::noise_config::IdleNoiseParams) -> Self {
        IdleNoiseParams {
            s_probability: f64::from(value.s_probability),
        }
    }
}

#[derive(Clone, Debug)]
#[pyclass(from_py_object, module = "qdk._native")]
pub struct NoiseTable {
    qubits: u32,
    #[pyo3(get)]
    on_loss: LossPolicy,
    pauli_noise: FxHashMap<PauliAndLossString, Probability>,
    allowed_loss_policies: Vec<LossPolicy>,
}

impl NoiseTable {
    /// Loss policies doesn't make sense for single-qubit gates.
    const DEFAULT_SINGLE_QUBIT_LOSS_POLICIES: [LossPolicy; 0] = [];

    /// All multi-qubit gates support these loss policies.
    const DEFAULT_MULTI_QUBIT_LOSS_POLICIES: [LossPolicy; 3] = [
        LossPolicy::Skip,
        LossPolicy::Propagate,
        LossPolicy::ResidualSDagger,
    ];

    fn validate_probability(p: Probability) -> PyResult<()> {
        // If the user enters an entry with a probability of zero, we delete this
        // entry from the noise table if it was previously set, or ignore it if
        // it is not in the noise table.
        if !(0.0..=1.0).contains(&p) {
            return Err(PyValueError::new_err(format!(
                "Probabilities must be in the range [0, 1], found {p}."
            )));
        }
        Ok(())
    }

    fn validate_pauli_string(&self, pauli_string: &str) -> PyResult<()> {
        // Validate pauli string chars.
        if !pauli_string
            .chars()
            .all(|c| matches!(c, 'I' | 'X' | 'Y' | 'Z' | 'L'))
        {
            return Err(PyAttributeError::new_err(format!(
                "Pauli string can only contain 'I', 'X', 'Y', 'Z', 'L' characters, found {pauli_string}"
            )));
        }
        // Validate number of qubits.
        if pauli_string.len() != self.qubits as usize {
            return Err(PyAttributeError::new_err(format!(
                "Expected a pauli string with {} characters for this operation, found {}",
                self.qubits, pauli_string
            )));
        }
        Ok(())
    }

    fn generate_pauli_strings(n: u32, strings: Vec<String>) -> Vec<String> {
        // Base case.
        if n == 0 {
            return strings;
        }

        // Recursive case.
        let mut extended_strings = Vec::with_capacity(strings.len() * 4);
        for s in &strings {
            extended_strings.push(s.clone() + "X");
            extended_strings.push(s.clone() + "Y");
            extended_strings.push(s.clone() + "Z");
            extended_strings.push(s.clone() + "I");
        }
        Self::generate_pauli_strings(n - 1, extended_strings)
    }

    fn get_pauli_noise_elt(&self, pauli: &str) -> PyResult<Probability> {
        self.validate_pauli_string(pauli)?;
        let key = encode_pauli(pauli);
        if let Some(p) = self.pauli_noise.get(&key) {
            return Ok(*p);
        }
        // If pauli string is valid but is not in the noise table
        // it means it has not been set. Just return 0 in this case.
        Ok(0.0)
    }

    /// Set the probability of noise for an element on the [`NoiseTable`]
    /// without validating the pauli string or the probability.
    ///
    /// Make sure to validate the pauli strings and probabilities before hand.
    unsafe fn set_pauli_noise_elt_unchecked(&mut self, pauli: &str, value: Probability) {
        let key = encode_pauli(pauli);
        if !is_pauli_identity(key) {
            if self.pauli_noise.contains_key(&key) && value == 0.0 {
                self.pauli_noise.remove(&key);
            } else {
                self.pauli_noise.insert(key, value);
            }
        }
    }

    fn set_pauli_noise_elt(&mut self, pauli: &str, value: Probability) -> PyResult<()> {
        self.validate_pauli_string(pauli)?;
        Self::validate_probability(value)?;

        // SAFETY: we validated the pauli string and probability above.
        unsafe {
            self.set_pauli_noise_elt_unchecked(pauli, value);
        }
        Ok(())
    }

    fn set_pauli_noise_from_zipped_lists(
        &mut self,
        list: Vec<(PyBackedStr, Probability)>,
    ) -> PyResult<()> {
        // Do all validation first.
        for (pauli, value) in &list {
            self.validate_pauli_string(pauli)?;
            Self::validate_probability(*value)?;
        }
        for (pauli, value) in list {
            // SAFETY: we validated all the pauli strings and probabilities above.
            unsafe {
                self.set_pauli_noise_elt_unchecked(pauli.as_ref(), value);
            }
        }
        Ok(())
    }

    fn set_pauli_noise_from_lists(
        &mut self,
        paulis: Vec<PyBackedStr>,
        probs: Vec<Probability>,
    ) -> PyResult<()> {
        // Do all validation first.
        for pauli in &paulis {
            self.validate_pauli_string(pauli)?;
        }
        for p in &probs {
            Self::validate_probability(*p)?;
        }
        let additional = paulis.len().saturating_sub(self.pauli_noise.len());
        self.pauli_noise.reserve(additional);
        for (pauli, value) in paulis.into_iter().zip(probs) {
            // SAFETY: we validated all the pauli strings and probabilities above.
            unsafe {
                self.set_pauli_noise_elt_unchecked(pauli.as_ref(), value);
            }
        }
        Ok(())
    }

    /// Distributes a per-qubit loss probability across the correlated loss
    /// fault strings so that it is equivalent to applying loss independently
    /// to each qubit targeted by the operation: a single-qubit operation sets
    /// the `L` entry, and a two-qubit operation sets `IL`, `LI`, and `LL`.
    fn set_loss(&mut self, value: Probability) -> PyResult<()> {
        Self::validate_probability(value)?;
        match self.qubits {
            1 => self.set_pauli_noise_elt("L", value),
            2 => {
                let single = value * (1.0 - value);
                let both = value * value;
                for fault in ["XL", "YL", "ZL", "LX", "LY", "LZ"] {
                    self.set_pauli_noise_elt(fault, 0.0)?;
                }
                self.set_pauli_noise_elt("IL", single)?;
                self.set_pauli_noise_elt("LI", single)?;
                self.set_pauli_noise_elt("LL", both)
            }
            n => Err(PyAttributeError::new_err(format!(
                "The `loss` attribute is only supported for one- and two-qubit operations, but this operation targets {n} qubits."
            ))),
        }
    }

    fn set_loss_policy(&mut self, value: LossPolicy) -> PyResult<()> {
        if self.allowed_loss_policies.contains(&value) {
            self.on_loss = value;
            Ok(())
        } else {
            let mut buffer = String::from(
                "The `on_loss` attribute for the {} gate only supports the following policies:",
            );
            for policy in &self.allowed_loss_policies {
                write!(buffer, "\n  {policy}").expect("writing to a String should succeed");
            }

            Err(PyAttributeError::new_err(buffer))
        }
    }

    fn get_loss(&self) -> PyResult<Probability> {
        match self.qubits {
            1 => self.get_pauli_noise_elt("L"),
            2 => {
                for fault in ["XL", "YL", "ZL", "LX", "LY", "LZ"] {
                    if self.get_pauli_noise_elt(fault)? > 0.0 {
                        return Err(PyAttributeError::new_err(
                            "`.loss` convenience mechanism should not be used with setting correlated faults individually.
To get the loss probabilities, access the correlated strings individually.
E.g.: `noise_config.cz.IL`"
                                .to_string(),
                        ));
                    }
                }
                let both = self.get_pauli_noise_elt("LL")?;
                Ok(both.sqrt())
            }
            n => Err(PyAttributeError::new_err(format!(
                "The `loss` attribute is only supported for one- and two-qubit operations, but this operation targets {n} qubits."
            ))),
        }
    }
}

#[allow(
    clippy::doc_markdown,
    clippy::doc_link_with_quotes,
    reason = "these docstrings conform to the python docstring format"
)]
#[pymethods]
impl NoiseTable {
    #[new]
    fn new(num_qubits: u32) -> Self {
        NoiseTable {
            qubits: num_qubits,
            pauli_noise: FxHashMap::default(),
            on_loss: LossPolicy::Skip,
            allowed_loss_policies: if num_qubits == 1 {
                NoiseTable::DEFAULT_SINGLE_QUBIT_LOSS_POLICIES.to_vec()
            } else {
                NoiseTable::DEFAULT_MULTI_QUBIT_LOSS_POLICIES.to_vec()
            },
        }
    }

    /// Defining __getattr__ allows getting noise like this
    ///
    /// noise_table.ziz
    ///
    /// for arbitrary pauli fields.
    fn __getattr__(&mut self, name: &str) -> PyResult<Probability> {
        if name == "loss" {
            return self.get_loss();
        }
        self.get_pauli_noise_elt(&name.to_uppercase())
    }

    #[allow(
        clippy::doc_markdown,
        reason = "this docstring conforms to the python docstring format"
    )]
    /// Defining __setattr__ allows setting noise like this
    ///
    /// noise_table = NoiseTable(3)
    /// noise_table.ziz = 0.005
    ///
    /// for arbitrary pauli fields. Setting an element that was
    /// previously set overrides that entry with the new value.
    ///
    /// The `on_loss` attribute is special-cased to accept a `LossPolicy`.
    fn __setattr__(&mut self, name: &str, value: &Bound<'_, PyAny>) -> PyResult<()> {
        match name {
            "on_loss" => {
                if self.qubits < 2 {
                    Err(PyAttributeError::new_err(
                        "Loss policies only apply to multi-qubit gates.".to_string(),
                    ))
                } else {
                    self.set_loss_policy(value.extract::<LossPolicy>()?)
                }
            }
            "loss" => self.set_loss(value.extract::<Probability>()?),
            _ => self.set_pauli_noise_elt(&name.to_uppercase(), value.extract::<Probability>()?),
        }
    }

    /// The correlated pauli noise to use in simulation. Setting an element
    /// that was previously set overrides that entry with the new value.
    ///
    /// Example:
    ///     noise_table = NoiseTable(2)
    ///     noise_table.set_pauli_noise("XZ", 1e-10)
    ///     noise_table.set_pauli_noise(["XI", "XZ"], [1e-10, 3.7e-8])
    ///     noise_table.set_pauli_noise([("XI", 1e-10), ("XZ", 1e-8)])
    ///
    ///
    #[pyo3(signature = (*py_args))]
    pub fn set_pauli_noise(&mut self, py_args: &Bound<'_, PyTuple>) -> PyResult<()> {
        type Pair = (PyBackedStr, Probability);

        if let Ok((pauli, value)) = py_args.extract::<Pair>() {
            return self.set_pauli_noise_elt(&pauli, value);
        }
        if let Ok((paulis, probs)) = py_args.extract::<(Vec<PyBackedStr>, Vec<Probability>)>() {
            return self.set_pauli_noise_from_lists(paulis, probs);
        }

        if let Ok((list,)) = py_args.extract::<(Vec<Pair>,)>() {
            return self.set_pauli_noise_from_zipped_lists(list);
        }
        Err(PyTypeError::new_err(format!(
            "Expected two arguments of types 'str, float',
or two arguments of types 'list[str], list[float]',
or one argument of type 'list[tuple[str, float]]', but found {py_args:?}"
        )))
    }

    ///
    /// The depolarizing noise to use in simulation.
    ///
    pub fn set_depolarizing(&mut self, value: Probability) -> PyResult<()> {
        Self::validate_probability(value)?;

        // Generate all pauli strings.
        let mut pauli_strings = Self::generate_pauli_strings(self.qubits, vec![String::new()]);
        // Remove identity.
        pauli_strings.pop();

        let val = value / Probability::from(4_u32.pow(self.qubits) - 1);
        let mut probabilities = Vec::with_capacity(pauli_strings.len());
        for _ in 0..pauli_strings.len() {
            probabilities.push(val);
        }

        self.pauli_noise = pauli_strings
            .iter()
            .map(|s| encode_pauli(s))
            .zip(probabilities)
            .collect::<FxHashMap<_, _>>();

        Ok(())
    }

    ///
    /// The bit flip noise to use in simulation. Only applies to single-qubit operations.
    ///
    pub fn set_bitflip(&mut self, value: Probability) -> PyResult<()> {
        if self.qubits > 1 {
            return Err(PyValueError::new_err(
                "This bitflip noise only applies to single-qubit gates. Use `set_pauli_noise` for multi-qubit gates."
                    .to_string(),
            ));
        }
        self.set_pauli_noise_elt("X", value)
    }

    ///
    /// The phase flip noise to use in simulation.
    ///
    pub fn set_phaseflip(&mut self, value: Probability) -> PyResult<()> {
        if self.qubits > 1 {
            return Err(PyValueError::new_err(
                "This phaseflip noise only applies to single-qubit gates. Use `set_pauli_noise` for multi-qubit gates."
                    .to_string(),
            ));
        }
        self.set_pauli_noise_elt("Z", value)
    }

    // TODO(pjain): Implement a helper for readout_noise()?
    // Would mirror Stim; useful for all measurements

    pub fn is_noiseless(&self) -> PyResult<bool> {
        Ok(self
            .pauli_noise
            .values()
            .all(|probability| *probability == 0.0))
    }
}

impl<T: Float> From<NoiseTable> for qdk_simulators::noise_config::NoiseTable<T> {
    fn from(value: NoiseTable) -> Self {
        let mut pauli_strings = Vec::with_capacity(value.pauli_noise.len());
        let mut probabilities = Vec::with_capacity(value.pauli_noise.len());
        for (key, probability) in value.pauli_noise {
            pauli_strings.push(key);
            probabilities.push(generic_float_cast(probability));
        }
        qdk_simulators::noise_config::NoiseTable {
            qubits: value.qubits,
            pauli_strings,
            probabilities,
            on_loss: value.on_loss.into(),
        }
    }
}

#[allow(clippy::needless_pass_by_value, reason = "we are passing a reference")]
fn from_noise_table_ref<T: Float>(
    value: PyRef<'_, NoiseTable>,
) -> qdk_simulators::noise_config::NoiseTable<T> {
    let mut pauli_strings = Vec::with_capacity(value.pauli_noise.len());
    let mut probabilities: Vec<T> = Vec::with_capacity(value.pauli_noise.len());
    for (key, probability) in &value.pauli_noise {
        pauli_strings.push(*key);
        probabilities.push(generic_float_cast(*probability));
    }
    qdk_simulators::noise_config::NoiseTable {
        qubits: value.qubits,
        pauli_strings,
        probabilities,
        on_loss: value.on_loss.into(),
    }
}

fn from_qdk_simulators_noise_table<T: Float>(
    value: &qdk_simulators::noise_config::NoiseTable<T>,
    gate_name: &str,
) -> NoiseTable {
    let pauli_noise = value
        .pauli_strings
        .iter()
        .copied()
        .zip(value.probabilities.iter().map(|p| generic_float_cast(*p)))
        .collect::<FxHashMap<_, _>>();
    NoiseTable {
        qubits: value.qubits,
        pauli_noise,
        on_loss: value.on_loss.into(),
        allowed_loss_policies: allowed_noise_policies_from_gate_name(gate_name),
    }
}

fn allowed_noise_policies_from_gate_name(gate_name: &str) -> Vec<LossPolicy> {
    match gate_name {
        "i" | "x" | "y" | "z" | "h" | "s" | "s_adj" | "t" | "t_adj" | "sx" | "sx_adj" | "rx"
        | "ry" | "rz" | "mx" | "my" | "mz" | "mresetz" | "mov" => {
            return NoiseTable::DEFAULT_SINGLE_QUBIT_LOSS_POLICIES.to_vec();
        }
        _ => (),
    }

    let additional_policies: &[LossPolicy] = match gate_name {
        "rxx" | "ryy" | "rzz" => &[LossPolicy::Degrade],
        "swap" => &[LossPolicy::ApplyAnyway],
        _ => &[],
    };

    [
        &NoiseTable::DEFAULT_MULTI_QUBIT_LOSS_POLICIES,
        additional_policies,
    ]
    .concat()
    .clone()
}

#[derive(Debug, Default)]
#[pyclass(from_py_object, module = "qdk._native")]
pub struct NoiseIntrinsicsTable {
    next_id: u32,
    table: FxHashMap<String, (u32, Py<NoiseTable>)>,
}

impl Clone for NoiseIntrinsicsTable {
    fn clone(&self) -> Self {
        Python::attach(|py| Self {
            next_id: self.next_id,
            table: self
                .table
                .iter()
                .map(|(k, (id, noise))| (k.clone(), (*id, noise.clone_ref(py))))
                .collect(),
        })
    }
}

impl NoiseIntrinsicsTable {
    fn contains_key(&self, key: &str) -> bool {
        self.table.contains_key(key)
    }

    fn insert(&mut self, key: String, value: Py<NoiseTable>) {
        // If the intrinsic was already in the noise table, override it.
        if let Ok(id) = self.get_intrinsic_id(&key) {
            self.table.insert(key, (id, value));
            return;
        }
        self.table.insert(key, (self.next_id, value));
        self.next_id += 1;
    }

    fn get(&self, py: Python, key: &str) -> Option<Py<NoiseTable>> {
        self.table.get(key).map(|tuple| tuple.1.clone_ref(py))
    }
}

#[pymethods]
impl NoiseIntrinsicsTable {
    #[new]
    fn new() -> Self {
        Self::default()
    }

    fn __contains__(&self, py: Python, key: &str) -> bool {
        self.get(py, key).is_some()
    }

    fn __getitem__(&self, py: Python, key: &str) -> PyResult<Py<NoiseTable>> {
        if let Some(value) = self.get(py, key) {
            Ok(value.clone_ref(py))
        } else {
            Err(PyKeyError::new_err(key.to_string()))
        }
    }

    fn __setitem__(&mut self, key: &str, value: Py<NoiseTable>) {
        self.insert(key.to_string(), value);
    }

    fn get_intrinsic_id(&self, key: &str) -> PyResult<u32> {
        if let Some((id, _)) = self.table.get(key) {
            Ok(*id)
        } else {
            Err(PyKeyError::new_err(key.to_string()))
        }
    }
}

#[allow(clippy::needless_pass_by_value, reason = "we are passing a reference")]
fn from_intrinsics_table_ref<T: Float>(
    py: Python,
    value: PyRef<'_, NoiseIntrinsicsTable>,
) -> FxHashMap<u32, qdk_simulators::noise_config::NoiseTable<T>> {
    value
        .table
        .values()
        .map(|(k, v)| (*k, from_noise_table_ref(v.borrow(py))))
        .collect()
}

fn extract_key<T>(dict: &Bound<'_, PyDict>, key: &'static str) -> PyResult<T>
where
    T: for<'a, 'py> FromPyObject<'a, 'py, Error = pyo3::PyErr>,
{
    use pyo3::types::PyDictMethods;
    dict.get_item(key)?
        .ok_or_else(move || PyKeyError::new_err(key))?
        .extract()
}

pub(crate) fn adaptive_program_from_pydict<Word>(
    dict: &Bound<'_, PyDict>,
) -> PyResult<bytecode::AdaptiveProgram<Word>>
where
    Word: Unsigned + Default + for<'a, 'py> FromPyObject<'a, 'py, Error = pyo3::PyErr>,
{
    use bytecode::{AdaptiveProgram, Block, Function, Instruction, Op, PhiNodeEntry, SwitchCase};

    type BlockTuple<W> = (W, W, W);
    type InsTuple<W> = (W, W, W, W, W, W, W, W);
    type OpTuple<W> = (W, W, W, W, W);
    type FunTuple<W> = (W, W, W);
    type PhiTuple<W> = (W, W);
    type SwitchTuple<W> = (W, W);

    let num_qubits: u32 = extract_key(dict, "num_qubits")?;
    let num_results: u32 = extract_key(dict, "num_results")?;
    let num_registers: u32 = extract_key(dict, "num_registers")?;
    let entry_block: Word = extract_key(dict, "entry_block")?;

    let instructions = extract_key::<Vec<InsTuple<Word>>>(dict, "instructions")?
        .into_iter()
        .map(Instruction::from_tuple)
        .collect();

    let quantum_ops = extract_key::<Vec<OpTuple<Word>>>(dict, "quantum_ops")?
        .into_iter()
        .map(Op::from_tuple)
        .collect();

    let mut block_table = extract_key::<Vec<BlockTuple<Word>>>(dict, "blocks")?
        .into_iter()
        .map(|(_block_id, instr_offset, instr_count)| (instr_offset, instr_count))
        .map(Block::from_tuple)
        .collect();

    let mut function_table = extract_key::<Vec<FunTuple<Word>>>(dict, "functions")?
        .into_iter()
        .map(Function::from_tuple)
        .collect();

    let mut phi_entries = extract_key::<Vec<PhiTuple<Word>>>(dict, "phi_entries")?
        .into_iter()
        .map(PhiNodeEntry::from_tuple)
        .collect();

    let mut switch_cases = extract_key::<Vec<SwitchTuple<Word>>>(dict, "switch_cases")?
        .into_iter()
        .map(SwitchCase::from_tuple)
        .collect();

    let mut call_args = extract_key::<Vec<Word>>(dict, "call_args")?;

    let mut constant_data = extract_key::<Vec<Word>>(dict, "constant_data")?;

    // WebGPU requires that arrays have at least one element,
    // so, we push a dummy element on each of these arrays if they are empty.
    push_default_if_empty(&mut block_table);
    push_default_if_empty(&mut function_table);
    push_default_if_empty(&mut phi_entries);
    push_default_if_empty(&mut switch_cases);
    push_default_if_empty(&mut call_args);
    push_default_if_empty(&mut constant_data);

    Ok(AdaptiveProgram {
        instructions,
        block_table,
        function_table,
        quantum_ops,
        phi_entries,
        switch_cases,
        call_args,
        constant_data,
        num_qubits,
        num_results,
        num_registers,
        entry_block,
    })
}

fn push_default_if_empty<T: Default>(v: &mut Vec<T>) {
    if v.is_empty() {
        v.push(T::default());
    }
}
