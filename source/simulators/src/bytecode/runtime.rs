// Copyright (c) Microsoft Corporation.
// Licensed under the MIT License.

//! CPU bytecode interpreter for the Adaptive Profile QIR.

// The interpreter intentionally uses u64 registers and must cast between u64, i64,
// usize, and u32 pervasively. These casts are correct by construction (values come
// from a well-formed bytecode program). Suppressing the pedantic clippy lints here
// keeps the opcode dispatch readable.
#![allow(
    clippy::cast_possible_truncation,
    clippy::cast_possible_wrap,
    clippy::cast_precision_loss,
    clippy::cast_sign_loss
)]

use crate::{
    MeasurementResult, OutputRecord, QubitID, ResultID, Simulator,
    bytecode::{AdaptiveProgram, Instruction},
};

// ---------------------------------------------------------------------------
// Opcode constants — must stay in sync with the Python `_adaptive_bytecode.py`
// and the WGSL `gpu_statevector_shaders.wgsl` shader.
// ---------------------------------------------------------------------------

// Flags (pre-shifted to bit 16+)
const FLAG_SRC0_IMM: u64 = 1 << 16;
const FLAG_SRC1_IMM: u64 = 1 << 17;
const FLAG_DST_IMM: u64 = 1 << 18;
const FLAG_AUX0_IMM: u64 = 1 << 19;
const FLAG_AUX1_IMM: u64 = 1 << 20;
const FLAG_AUX2_IMM: u64 = 1 << 21;
const FLAG_AUX3_IMM: u64 = 1 << 22;

// Control flow
const OP_NOP: u8 = 0x00;
const OP_RET: u8 = 0x02;
const OP_JUMP: u8 = 0x04;
const OP_BRANCH: u8 = 0x05;
const OP_SWITCH: u8 = 0x06;
const OP_CALL: u8 = 0x07;
const OP_CALL_RETURN: u8 = 0x08;

// Quantum
const OP_QUANTUM_GATE: u8 = 0x10;
const OP_MEASURE: u8 = 0x11;
const OP_RESET: u8 = 0x12;
const OP_READ_RESULT: u8 = 0x13;
const OP_RECORD_OUTPUT: u8 = 0x14;
const OP_READ_LOSS: u8 = 0x15;
const OP_PEEK_LOSS: u8 = 0x16;
const OP_READOUT_NOISE: u8 = 0x17;
const OP_WRITE_RESULT: u8 = 0x18;

// Integer arithmetic
const OP_ADD: u8 = 0x20;
const OP_SUB: u8 = 0x21;
const OP_MUL: u8 = 0x22;
const OP_UDIV: u8 = 0x23;
const OP_SDIV: u8 = 0x24;
const OP_UREM: u8 = 0x25;
const OP_SREM: u8 = 0x26;

// Bitwise / shift
const OP_AND: u8 = 0x28;
const OP_OR: u8 = 0x29;
const OP_XOR: u8 = 0x2A;
const OP_SHL: u8 = 0x2B;
const OP_LSHR: u8 = 0x2C;
const OP_ASHR: u8 = 0x2D;

// Comparison
const OP_ICMP: u8 = 0x30;
const OP_FCMP: u8 = 0x31;

// Float arithmetic
const OP_FADD: u8 = 0x38;
const OP_FSUB: u8 = 0x39;
const OP_FMUL: u8 = 0x3A;
const OP_FDIV: u8 = 0x3B;
const OP_FREM: u8 = 0x3C;

// Type conversion
const OP_ZEXT: u8 = 0x40;
const OP_SEXT: u8 = 0x41;
const OP_TRUNC: u8 = 0x42;
const OP_FPEXT: u8 = 0x43;
const OP_FPTRUNC: u8 = 0x44;
const OP_INTTOPTR: u8 = 0x45;
const OP_FPTOSI: u8 = 0x46;
const OP_SITOFP: u8 = 0x47;
const OP_FPTOUI: u8 = 0x48;
const OP_UITOFP: u8 = 0x49;

// SSA / data movement
const OP_PHI: u8 = 0x50;
const OP_SELECT: u8 = 0x51;
const OP_MOV: u8 = 0x52;
const OP_CONST: u8 = 0x53;

// Memory operations
const OP_ALLOCA: u8 = 0x60;
const OP_LOAD: u8 = 0x61;
const OP_STORE: u8 = 0x62;
const OP_GEP: u8 = 0x63;

// ICmp condition codes (sub-opcode)
const ICMP_EQ: u8 = 0;
const ICMP_NE: u8 = 1;
const ICMP_SLT: u8 = 2;
const ICMP_SLE: u8 = 3;
const ICMP_SGT: u8 = 4;
const ICMP_SGE: u8 = 5;
const ICMP_ULT: u8 = 6;
const ICMP_ULE: u8 = 7;
const ICMP_UGT: u8 = 8;
const ICMP_UGE: u8 = 9;

// FCmp condition codes (sub-opcode)
const FCMP_OEQ: u8 = 1;
const FCMP_OGT: u8 = 2;
const FCMP_OGE: u8 = 3;
const FCMP_OLT: u8 = 4;
const FCMP_OLE: u8 = 5;
const FCMP_ONE: u8 = 6;

// Quantum op IDs — must match `shader_types.rs` `OpID` and `GATE_MAP` in `_adaptive_pass.py`.
const OPID_RESETZ: u64 = 1;
const OPID_X: u64 = 2;
const OPID_Y: u64 = 3;
const OPID_Z: u64 = 4;
const OPID_H: u64 = 5;
const OPID_S: u64 = 6;
const OPID_S_ADJ: u64 = 7;
const OPID_T: u64 = 8;
const OPID_T_ADJ: u64 = 9;
const OPID_SX: u64 = 10;
const OPID_SX_ADJ: u64 = 11;
const OPID_RX: u64 = 12;
const OPID_RY: u64 = 13;
const OPID_RZ: u64 = 14;
const OPID_CX: u64 = 15;
const OPID_CZ: u64 = 16;
const OPID_RXX: u64 = 17;
const OPID_RYY: u64 = 18;
const OPID_RZZ: u64 = 19;
const OPID_MX: u64 = 30;
const OPID_MY: u64 = 31;
const OPID_MZ: u64 = 21;
const OPID_MRESETZ: u64 = 22;
const OPID_MXX: u64 = 32;
const OPID_MYY: u64 = 33;
const OPID_MZZ: u64 = 34;
const OPID_MZY: u64 = 35;
const OPID_SWAP: u64 = 24;
const OPID_MOVE: u64 = 28;
const OPID_CY: u64 = 29;
const OPID_CORRELATED_NOISE: u64 = 131;
/// A call of an instruction by name, which only a [`QuantumSink`] that knows
/// the program's call sites can run. Must match `INSTRUCTION_CALL_OP_ID` in
/// the Python `qdk.simulation._qodec.bytecode` module.
pub const OPID_INSTRUCTION_CALL: u64 = 132;

// Sentinel
const VOID_RETURN: u64 = 0xFFFF_FFFF_FFFF_FFFF;

// ---------------------------------------------------------------------------
// Runtime state
// ---------------------------------------------------------------------------

struct CallStackFrame {
    block_id: u64,
    previous_block_id: u64,
    return_pc: u64,
    return_reg: u64,
    registers: Vec<u64>,
    memory_size: usize,
}

struct Runtime {
    pc: u64,
    current_block_id: u64,
    previous_block_id: u64,
    exit_code: u64,
    registers: Vec<u64>,
    call_stack: Vec<CallStackFrame>,
    memory: Vec<u64>,
}

impl Runtime {
    fn new(num_registers: u32, entry_block: u64, entry_pc: u64, constant_data: &[u64]) -> Self {
        let mut memory = Vec::with_capacity(constant_data.len() + 256);
        memory.extend_from_slice(constant_data);
        Self {
            pc: entry_pc,
            current_block_id: entry_block,
            previous_block_id: 0,
            exit_code: 0,
            registers: vec![0; num_registers as usize],
            call_stack: Vec::with_capacity(128),
            memory,
        }
    }

    fn read_reg(&self, reg: u64) -> u64 {
        self.registers[reg as usize]
    }

    fn write_reg(&mut self, reg: u64, val: u64) {
        self.registers[reg as usize] = val;
    }

    fn resolve_u64(&self, operand: u64, flags: u64, operand_idx: u64) -> u64 {
        let imm_flag = match operand_idx {
            0 => FLAG_SRC0_IMM,
            1 => FLAG_SRC1_IMM,
            2 => FLAG_DST_IMM,
            3 => FLAG_AUX0_IMM,
            4 => FLAG_AUX1_IMM,
            5 => FLAG_AUX2_IMM,
            6 => FLAG_AUX3_IMM,
            _ => panic!("invalid operand index {operand_idx}"),
        };
        if flags & imm_flag != 0 {
            operand
        } else {
            self.read_reg(operand)
        }
    }

    fn resolve_i64(&self, operand: u64, flags: u64, operand_idx: u64) -> i64 {
        self.resolve_u64(operand, flags, operand_idx) as i64
    }

    fn resolve_f64(&self, operand: u64, flags: u64, operand_idx: u64) -> f64 {
        f64::from_bits(self.resolve_u64(operand, flags, operand_idx))
    }

    fn write_f64(&mut self, reg: u64, val: f64) {
        self.write_reg(reg, val.to_bits());
    }

    fn read_memory(&self, addr: u64) -> u64 {
        self.memory[addr as usize]
    }

    fn write_memory(&mut self, addr: u64, val: u64) {
        let idx = addr as usize;
        if idx >= self.memory.len() {
            self.memory.resize(idx + 1, 0);
        }
        self.memory[idx] = val;
    }
}

// ---------------------------------------------------------------------------
// Quantum op dispatch
// ---------------------------------------------------------------------------

/// What the interpreter runs a program's quantum operations on, and reads its
/// results from. Every [`Simulator`] is one.
pub trait QuantumSink {
    /// Applies the gate `op_id` to `q1` (and `q2` for two-qubit gates), with
    /// `angle` for rotations.
    fn gate(&mut self, op_id: u64, angle: f64, q1: QubitID, q2: QubitID);

    /// Applies the correlated noise intrinsic `intrinsic_id` to `targets`.
    fn correlated_noise(&mut self, intrinsic_id: u32, targets: &[QubitID]);

    /// Runs the single-qubit measurement `op_id` of `qubit` into `result_id`.
    fn measure(&mut self, op_id: u64, qubit: QubitID, result_id: ResultID);

    /// Runs the joint measurement `op_id` of `q1` and `q2` into `result_id`.
    fn measure_joint(&mut self, op_id: u64, q1: QubitID, q2: QubitID, result_id: ResultID);

    /// Runs the reset `op_id` of `qubit`.
    fn reset(&mut self, op_id: u64, qubit: QubitID);

    /// The value of `result_id`; `Zero` if nothing wrote it.
    fn result(&mut self, result_id: ResultID) -> MeasurementResult;

    /// Writes `value` to `result_id`.
    fn write_result(&mut self, value: bool, result_id: ResultID);

    /// Records into `result_id` whether `qubit` is lost, without measuring it.
    fn peek_loss(&mut self, qubit: QubitID, result_id: ResultID);

    /// Flips `result_id` with the given probabilities.
    fn readout_noise(&mut self, p_zero_as_one: f64, p_one_as_zero: f64, result_id: ResultID);

    /// Calls the instruction of call site `site` (see
    /// [`OPID_INSTRUCTION_CALL`]) with `args`, the raw register values of the
    /// call's arguments in order.
    fn instruction_call(&mut self, site: u64, args: &[u64]) {
        let _ = args;
        panic!("instruction call site {site} needs a sink that knows the program's call sites");
    }

    /// Whether the shot must stop: the interpreter checks it after each
    /// quantum operation and ends the shot early if it holds.
    fn halted(&self) -> bool {
        false
    }
}

impl<S: Simulator> QuantumSink for S {
    fn gate(&mut self, op_id: u64, angle: f64, q1: QubitID, q2: QubitID) {
        match op_id {
            OPID_X => self.x(q1),
            OPID_Y => self.y(q1),
            OPID_Z => self.z(q1),
            OPID_H => self.h(q1),
            OPID_S => self.s(q1),
            OPID_S_ADJ => self.s_adj(q1),
            OPID_T => self.t(q1),
            OPID_T_ADJ => self.t_adj(q1),
            OPID_SX => self.sx(q1),
            OPID_SX_ADJ => self.sx_adj(q1),
            OPID_RX => self.rx(angle, q1),
            OPID_RY => self.ry(angle, q1),
            OPID_RZ => self.rz(angle, q1),
            OPID_CX => self.cx(q1, q2),
            OPID_CY => self.cy(q1, q2),
            OPID_CZ => self.cz(q1, q2),
            OPID_RXX => self.rxx(angle, q1, q2),
            OPID_RYY => self.ryy(angle, q1, q2),
            OPID_RZZ => self.rzz(angle, q1, q2),
            OPID_SWAP => self.swap(q1, q2),
            OPID_MOVE => self.mov(q1),
            _ => panic!("unsupported quantum gate op_id={op_id}"),
        }
    }

    fn correlated_noise(&mut self, intrinsic_id: u32, targets: &[QubitID]) {
        self.correlated_noise_intrinsic(intrinsic_id, targets);
    }

    fn measure(&mut self, op_id: u64, qubit: QubitID, result_id: ResultID) {
        match op_id {
            OPID_MX => self.mx(qubit, result_id),
            OPID_MY => self.my(qubit, result_id),
            OPID_MZ => self.mz(qubit, result_id),
            OPID_MRESETZ => self.mresetz(qubit, result_id),
            _ => panic!("unsupported measure op_id={op_id}"),
        }
    }

    fn measure_joint(&mut self, op_id: u64, q1: QubitID, q2: QubitID, result_id: ResultID) {
        match op_id {
            OPID_MXX => self.mxx(q1, q2, result_id),
            OPID_MYY => self.myy(q1, q2, result_id),
            OPID_MZZ => self.mzz(q1, q2, result_id),
            OPID_MZY => self.mzy(q1, q2, result_id),
            _ => panic!("unsupported joint measure op_id={op_id}"),
        }
    }

    fn reset(&mut self, op_id: u64, qubit: QubitID) {
        match op_id {
            OPID_RESETZ => self.resetz(qubit),
            _ => panic!("unsupported reset op_id={op_id}"),
        }
    }

    fn result(&mut self, result_id: ResultID) -> MeasurementResult {
        self.measurements()
            .get(result_id)
            .copied()
            .unwrap_or(MeasurementResult::Zero)
    }

    fn write_result(&mut self, value: bool, result_id: ResultID) {
        Simulator::write_result(self, value, result_id);
    }

    fn peek_loss(&mut self, qubit: QubitID, result_id: ResultID) {
        Simulator::peek_loss(self, qubit, result_id);
    }

    fn readout_noise(&mut self, p_zero_as_one: f64, p_one_as_zero: f64, result_id: ResultID) {
        self.apply_readout_noise(p_zero_as_one, p_one_as_zero, result_id);
    }
}

/// The register values of the arguments of a call-like quantum op, whose
/// argument count and offset into `call_args` are in `aux1` and `aux2`.
fn call_op_args(
    program: &AdaptiveProgram<u64>,
    instr: &Instruction<u64>,
    rt: &Runtime,
) -> Vec<u64> {
    let count = rt.resolve_u64(instr.aux1, instr.opcode, 4) as usize;
    let offset = rt.resolve_u64(instr.aux2, instr.opcode, 5) as usize;
    (0..count)
        .map(|i| rt.read_reg(program.call_args[offset + i]))
        .collect()
}

fn dispatch_quantum_gate<Q: QuantumSink + ?Sized>(
    program: &AdaptiveProgram<u64>,
    sink: &mut Q,
    instr: &Instruction<u64>,
    rt: &Runtime,
) {
    let op = &program.quantum_ops[instr.aux0 as usize];
    match op.op_id {
        OPID_CORRELATED_NOISE => {
            let targets: Vec<QubitID> = call_op_args(program, instr, rt)
                .into_iter()
                .map(|q| q as QubitID)
                .collect();
            sink.correlated_noise(op.q1 as u32, &targets);
        }
        OPID_INSTRUCTION_CALL => {
            sink.instruction_call(op.q1, &call_op_args(program, instr, rt));
        }
        op_id => {
            let angle = rt.resolve_f64(instr.src0, instr.opcode, 0);
            let q1 = rt.resolve_u64(instr.aux1, instr.opcode, 4) as QubitID;
            let q2 = rt.resolve_u64(instr.aux2, instr.opcode, 5) as QubitID;
            sink.gate(op_id, angle, q1, q2);
        }
    }
}

fn dispatch_measure<Q: QuantumSink + ?Sized>(
    program: &AdaptiveProgram<u64>,
    sink: &mut Q,
    instr: &Instruction<u64>,
    rt: &Runtime,
) {
    let op = &program.quantum_ops[instr.aux0 as usize];
    let q1 = rt.resolve_u64(instr.aux1, instr.opcode, 4) as QubitID;
    match op.op_id {
        OPID_MXX | OPID_MYY | OPID_MZZ | OPID_MZY => {
            let q2 = rt.resolve_u64(instr.aux2, instr.opcode, 5) as QubitID;
            let result_id = rt.resolve_u64(instr.aux3, instr.opcode, 6) as ResultID;
            sink.measure_joint(op.op_id, q1, q2, result_id);
        }
        _ => {
            let result_id = rt.resolve_u64(instr.aux2, instr.opcode, 5) as ResultID;
            sink.measure(op.op_id, q1, result_id);
        }
    }
}

fn dispatch_reset<Q: QuantumSink + ?Sized>(
    program: &AdaptiveProgram<u64>,
    sink: &mut Q,
    instr: &Instruction<u64>,
    rt: &Runtime,
) {
    let op = &program.quantum_ops[instr.aux0 as usize];
    let qubit = rt.resolve_u64(instr.aux1, instr.opcode, 4) as QubitID;
    sink.reset(op.op_id, qubit);
}

// ---------------------------------------------------------------------------
// Main interpreter entry point
// ---------------------------------------------------------------------------

/// Runs a single shot of `program` on `sim` and returns the recorded outputs.
///
/// The interpreter runs until the program returns, or until `sim` halts
/// (see [`QuantumSink::halted`]); a program that never returns will not
/// terminate.
#[allow(clippy::too_many_lines)]
pub fn run_shot<Q: QuantumSink + ?Sized>(
    program: &AdaptiveProgram<u64>,
    sim: &mut Q,
) -> Vec<OutputRecord> {
    let entry_pc = program.block_table[program.entry_block as usize].instr_offset;
    let mut rt = Runtime::new(
        program.num_registers,
        program.entry_block,
        entry_pc,
        &program.constant_data,
    );

    // Output records captured during this shot, in execution order.
    let mut records: Vec<OutputRecord> = Vec::new();

    loop {
        let instr = program.instructions[rt.pc as usize];
        let op = instr.primary_opcode();
        let subcode = instr.sub_opcode();
        let flags = instr.opcode;

        match op {
            OP_NOP => rt.pc += 1,

            OP_RET => {
                rt.exit_code = rt.resolve_u64(instr.dst, flags, 2);
                return records;
            }

            OP_JUMP => {
                rt.previous_block_id = rt.current_block_id;
                rt.current_block_id = instr.dst;
                rt.pc = block_pc(program, rt.current_block_id);
            }

            OP_BRANCH => {
                let cond = rt.resolve_u64(instr.src0, flags, 0) != 0;
                let next_block = if cond { instr.aux0 } else { instr.aux1 };
                rt.previous_block_id = rt.current_block_id;
                rt.current_block_id = next_block;
                rt.pc = block_pc(program, rt.current_block_id);
            }

            OP_SWITCH => {
                let val = rt.resolve_u64(instr.src0, flags, 0);
                let default_block = instr.aux0;
                let case_offset = instr.aux1 as usize;
                let case_count = instr.aux2 as usize;
                let mut target_block = default_block;
                for i in 0..case_count {
                    let entry = program.switch_cases[case_offset + i];
                    if entry.case_val == val {
                        target_block = entry.target_block;
                        break;
                    }
                }
                rt.previous_block_id = rt.current_block_id;
                rt.current_block_id = target_block;
                rt.pc = block_pc(program, rt.current_block_id);
            }

            OP_CALL => {
                let func_id = instr.aux0 as usize;
                let arg_count = instr.aux1 as usize;
                let arg_offset = instr.aux2 as usize;
                let func = program.function_table[func_id];

                rt.call_stack.push(CallStackFrame {
                    block_id: rt.current_block_id,
                    previous_block_id: rt.previous_block_id,
                    return_pc: rt.pc + 1,
                    return_reg: instr.dst,
                    registers: rt.registers.clone(),
                    memory_size: rt.memory.len(),
                });

                let param_base = func.param_base_reg;
                for i in 0..arg_count {
                    let arg_reg = program.call_args[arg_offset + i];
                    // Read the saved caller state so overlapping argument registers are safe.
                    let val = rt.call_stack.last().expect("caller frame exists").registers
                        [arg_reg as usize];
                    rt.write_reg(param_base + i as u64, val);
                }

                rt.current_block_id = func.entry_block_id;
                rt.pc = block_pc(program, rt.current_block_id);
            }

            OP_CALL_RETURN => {
                let frame = rt.call_stack.pop().expect("call stack underflow");
                let return_reg = frame.return_reg;
                let return_value =
                    (return_reg != VOID_RETURN).then(|| rt.resolve_u64(instr.src0, flags, 0));
                rt.current_block_id = frame.block_id;
                rt.previous_block_id = frame.previous_block_id;
                rt.pc = frame.return_pc;
                rt.registers = frame.registers;
                // Retain writes through caller-owned pointers; discard only callee allocations.
                rt.memory.truncate(frame.memory_size);
                if let Some(value) = return_value {
                    rt.write_reg(return_reg, value);
                }
            }

            // ----- Quantum operations -----
            OP_QUANTUM_GATE => {
                dispatch_quantum_gate(program, sim, &instr, &rt);
                rt.pc += 1;
                if sim.halted() {
                    return records;
                }
            }

            OP_MEASURE => {
                dispatch_measure(program, sim, &instr, &rt);
                rt.pc += 1;
                if sim.halted() {
                    return records;
                }
            }

            OP_RESET => {
                dispatch_reset(program, sim, &instr, &rt);
                rt.pc += 1;
                if sim.halted() {
                    return records;
                }
            }

            OP_READ_RESULT => {
                let result_id = rt.resolve_u64(instr.src0, flags, 0) as ResultID;
                let val = u64::from(sim.result(result_id) == MeasurementResult::One);
                rt.write_reg(instr.dst, val);
                rt.pc += 1;
                if sim.halted() {
                    return records;
                }
            }

            OP_WRITE_RESULT => {
                let value = match rt.resolve_u64(instr.src0, flags, 0) {
                    0 => false,
                    1 => true,
                    invalid => panic!("Invalid value for write_result: {invalid}"),
                };
                let result_id = rt.resolve_u64(instr.src1, flags, 1) as ResultID;
                sim.write_result(value, result_id);
                rt.pc += 1;
                if sim.halted() {
                    return records;
                }
            }

            OP_READ_LOSS => {
                // Reports whether the measurement that produced this result
                // observed a lost qubit. The simulator records ``Loss`` in
                // its measurement buffer when the qubit was lost prior to
                // the measurement; here we simply project that to a 1/0 bool
                // for the program to branch on.
                let result_id = rt.resolve_u64(instr.src0, flags, 0) as ResultID;
                let val = u64::from(sim.result(result_id) == MeasurementResult::Loss);
                rt.write_reg(instr.dst, val);
                rt.pc += 1;
                if sim.halted() {
                    return records;
                }
            }

            OP_PEEK_LOSS => {
                let target = rt.resolve_u64(instr.aux0, flags, 3) as QubitID;
                let result_id = rt.resolve_u64(instr.aux1, flags, 4) as ResultID;
                sim.peek_loss(target, result_id);
                rt.pc += 1;
                if sim.halted() {
                    return records;
                }
            }

            OP_READOUT_NOISE => {
                let p_zero_as_one = rt.resolve_f64(instr.aux0, flags, 3);
                let p_one_as_zero = rt.resolve_f64(instr.aux1, flags, 4);
                let result_id = rt.resolve_u64(instr.aux2, flags, 5) as ResultID;
                sim.readout_noise(p_zero_as_one, p_one_as_zero, result_id);
                rt.pc += 1;
                if sim.halted() {
                    return records;
                }
            }

            OP_RECORD_OUTPUT => {
                // The record kind is encoded as an immediate in `aux1`. Every
                // leaf record is captured into the unified `records` stream in
                // execution order so results and classical values are handled
                // identically:
                //   0 = result, the value comes from the measurement buffer.
                //   3 = bool, 4 = int, 5 = double; classical values computed
                //       at runtime.
                //   1 = array, 2 = tuple; structural markers reconstructed by
                //       the host from the static QIR, so they are a no-op here.
                match instr.aux1 {
                    0 => {
                        let result_id = rt.resolve_u64(instr.src0, flags, 0) as ResultID;
                        records.push(OutputRecord::Result(sim.result(result_id)));
                    }
                    3 => records.push(OutputRecord::Bool(
                        rt.resolve_u64(instr.src0, flags, 0) != 0,
                    )),
                    4 => records.push(OutputRecord::Int(rt.resolve_i64(instr.src0, flags, 0))),
                    5 => records.push(OutputRecord::Double(rt.resolve_f64(instr.src0, flags, 0))),
                    _ => {}
                }
                rt.pc += 1;
                if sim.halted() {
                    return records;
                }
            }

            // ----- Integer arithmetic -----
            OP_ADD => {
                let a = rt.resolve_i64(instr.src0, flags, 0);
                let b = rt.resolve_i64(instr.src1, flags, 1);
                rt.write_reg(instr.dst, a.wrapping_add(b) as u64);
                rt.pc += 1;
            }

            OP_SUB => {
                let a = rt.resolve_i64(instr.src0, flags, 0);
                let b = rt.resolve_i64(instr.src1, flags, 1);
                rt.write_reg(instr.dst, a.wrapping_sub(b) as u64);
                rt.pc += 1;
            }

            OP_MUL => {
                let a = rt.resolve_i64(instr.src0, flags, 0);
                let b = rt.resolve_i64(instr.src1, flags, 1);
                rt.write_reg(instr.dst, a.wrapping_mul(b) as u64);
                rt.pc += 1;
            }

            OP_UDIV => {
                let a = rt.resolve_u64(instr.src0, flags, 0);
                let b = rt.resolve_u64(instr.src1, flags, 1);
                rt.write_reg(instr.dst, a / b);
                rt.pc += 1;
            }

            OP_SDIV => {
                let a = rt.resolve_i64(instr.src0, flags, 0);
                let b = rt.resolve_i64(instr.src1, flags, 1);
                rt.write_reg(instr.dst, a.wrapping_div(b) as u64);
                rt.pc += 1;
            }

            OP_UREM => {
                let a = rt.resolve_u64(instr.src0, flags, 0);
                let b = rt.resolve_u64(instr.src1, flags, 1);
                rt.write_reg(instr.dst, a % b);
                rt.pc += 1;
            }

            OP_SREM => {
                let a = rt.resolve_i64(instr.src0, flags, 0);
                let b = rt.resolve_i64(instr.src1, flags, 1);
                rt.write_reg(instr.dst, a.wrapping_rem(b) as u64);
                rt.pc += 1;
            }

            // ----- Bitwise / shift -----
            OP_AND => {
                let a = rt.resolve_u64(instr.src0, flags, 0);
                let b = rt.resolve_u64(instr.src1, flags, 1);
                rt.write_reg(instr.dst, a & b);
                rt.pc += 1;
            }

            OP_OR => {
                let a = rt.resolve_u64(instr.src0, flags, 0);
                let b = rt.resolve_u64(instr.src1, flags, 1);
                rt.write_reg(instr.dst, a | b);
                rt.pc += 1;
            }

            OP_XOR => {
                let a = rt.resolve_u64(instr.src0, flags, 0);
                let b = rt.resolve_u64(instr.src1, flags, 1);
                rt.write_reg(instr.dst, a ^ b);
                rt.pc += 1;
            }

            OP_SHL => {
                let a = rt.resolve_u64(instr.src0, flags, 0);
                let b = rt.resolve_u64(instr.src1, flags, 1) as u32;
                rt.write_reg(instr.dst, a.wrapping_shl(b));
                rt.pc += 1;
            }

            OP_LSHR => {
                let a = rt.resolve_u64(instr.src0, flags, 0);
                let b = rt.resolve_u64(instr.src1, flags, 1) as u32;
                rt.write_reg(instr.dst, a.wrapping_shr(b));
                rt.pc += 1;
            }

            OP_ASHR => {
                let a = rt.resolve_i64(instr.src0, flags, 0);
                let b = rt.resolve_u64(instr.src1, flags, 1) as u32;
                rt.write_reg(instr.dst, a.wrapping_shr(b) as u64);
                rt.pc += 1;
            }

            // ----- Integer comparison -----
            OP_ICMP => {
                let a = rt.resolve_i64(instr.src0, flags, 0);
                let b = rt.resolve_i64(instr.src1, flags, 1);
                let result = match subcode {
                    ICMP_EQ => a == b,
                    ICMP_NE => a != b,
                    ICMP_SLT => a < b,
                    ICMP_SLE => a <= b,
                    ICMP_SGT => a > b,
                    ICMP_SGE => a >= b,
                    ICMP_ULT => (a as u64) < (b as u64),
                    ICMP_ULE => (a as u64) <= (b as u64),
                    ICMP_UGT => (a as u64) > (b as u64),
                    ICMP_UGE => (a as u64) >= (b as u64),
                    _ => panic!("unsupported icmp condition code {subcode}"),
                };
                rt.write_reg(instr.dst, u64::from(result));
                rt.pc += 1;
            }

            // ----- Float comparison -----
            OP_FCMP => {
                let a = rt.resolve_f64(instr.src0, flags, 0);
                let b = rt.resolve_f64(instr.src1, flags, 1);
                #[allow(clippy::float_cmp)]
                let result = match subcode {
                    FCMP_OEQ => a == b,
                    FCMP_ONE => a != b,
                    FCMP_OLT => a < b,
                    FCMP_OLE => a <= b,
                    FCMP_OGT => a > b,
                    FCMP_OGE => a >= b,
                    _ => panic!("unsupported fcmp condition code {subcode}"),
                };
                rt.write_reg(instr.dst, u64::from(result));
                rt.pc += 1;
            }

            // ----- Float arithmetic -----
            OP_FADD => {
                let a = rt.resolve_f64(instr.src0, flags, 0);
                let b = rt.resolve_f64(instr.src1, flags, 1);
                rt.write_f64(instr.dst, a + b);
                rt.pc += 1;
            }

            OP_FSUB => {
                let a = rt.resolve_f64(instr.src0, flags, 0);
                let b = rt.resolve_f64(instr.src1, flags, 1);
                rt.write_f64(instr.dst, a - b);
                rt.pc += 1;
            }

            OP_FMUL => {
                let a = rt.resolve_f64(instr.src0, flags, 0);
                let b = rt.resolve_f64(instr.src1, flags, 1);
                rt.write_f64(instr.dst, a * b);
                rt.pc += 1;
            }

            OP_FDIV => {
                let a = rt.resolve_f64(instr.src0, flags, 0);
                let b = rt.resolve_f64(instr.src1, flags, 1);
                rt.write_f64(instr.dst, a / b);
                rt.pc += 1;
            }

            // Rust documentation says f64::rem is implemented as
            // `x - (x / y).trunc() * y`
            // which has the same semantics as C's `fmod`,
            // satisfying LLVM's semantics for `FREM`.
            OP_FREM => {
                let a = rt.resolve_f64(instr.src0, flags, 0);
                let b = rt.resolve_f64(instr.src1, flags, 1);
                rt.write_f64(instr.dst, a % b);
                rt.pc += 1;
            }

            // ----- Type conversion -----
            OP_ZEXT | OP_TRUNC | OP_INTTOPTR => {
                let val = rt.resolve_u64(instr.src0, flags, 0);
                rt.write_reg(instr.dst, val);
                rt.pc += 1;
            }

            OP_SEXT => {
                // Sign-extend a narrower integer (src_bits wide) to a full i64.
                //
                // Uses the shift-left-then-arithmetic-shift-right trick:
                //   1. Shift left by (64 - src_bits) to move the narrow sign bit
                //      into bit 63 (the i64 sign position).
                //   2. Arithmetic shift right by the same amount to replicate the
                //      sign bit across all upper bits.
                //
                // Example: sext i1 true (value 1, src_bits=1)
                //   shift = 63
                //   1 << 63 = 0x8000..0  (sign bit set)
                //   >> 63   = 0xFFFF..F  (-1 as i64)
                let val = rt.resolve_i64(instr.src0, flags, 0);
                let src_bits = instr.aux0 as u32;
                let result = if src_bits > 0 && src_bits < 64 {
                    let shift = 64 - src_bits;
                    (val.wrapping_shl(shift)).wrapping_shr(shift)
                } else {
                    val
                };
                rt.write_reg(instr.dst, result as u64);
                rt.pc += 1;
            }

            OP_FPEXT | OP_FPTRUNC => {
                let val = rt.resolve_f64(instr.src0, flags, 0);
                rt.write_f64(instr.dst, val);
                rt.pc += 1;
            }

            OP_FPTOSI => {
                let val = rt.resolve_f64(instr.src0, flags, 0);
                rt.write_reg(instr.dst, val as i64 as u64);
                rt.pc += 1;
            }

            OP_SITOFP => {
                let val = rt.resolve_i64(instr.src0, flags, 0);
                rt.write_f64(instr.dst, val as f64);
                rt.pc += 1;
            }

            OP_FPTOUI => {
                let val = rt.resolve_f64(instr.src0, flags, 0);
                rt.write_reg(instr.dst, val as u64);
                rt.pc += 1;
            }

            OP_UITOFP => {
                let val = rt.resolve_u64(instr.src0, flags, 0);
                rt.write_f64(instr.dst, val as f64);
                rt.pc += 1;
            }

            // ----- PHI node -----
            OP_PHI => {
                let offset = instr.aux0 as usize;
                let count = instr.aux1 as usize;
                for i in 0..count {
                    let entry = program.phi_entries[offset + i];
                    if entry.block_id == rt.previous_block_id {
                        let val = rt.read_reg(entry.val_reg);
                        rt.write_reg(instr.dst, val);
                        break;
                    }
                }
                rt.pc += 1;
            }

            // ----- Data movement -----
            #[allow(clippy::match_same_arms)]
            OP_MOV => {
                let val = rt.resolve_u64(instr.src0, flags, 0);
                rt.write_reg(instr.dst, val);
                rt.pc += 1;
            }

            OP_SELECT => {
                let cond = rt.resolve_u64(instr.src0, flags, 0) != 0;
                let true_val = rt.resolve_u64(instr.aux0, flags, 3);
                let false_val = rt.resolve_u64(instr.aux1, flags, 4);
                rt.write_reg(instr.dst, if cond { true_val } else { false_val });
                rt.pc += 1;
            }

            OP_CONST => {
                rt.write_reg(instr.dst, instr.src0);
                rt.pc += 1;
            }

            // ----- Memory operations -----
            OP_ALLOCA => {
                let num_words = rt.resolve_u64(instr.src0, flags, 0);
                let addr = rt.memory.len() as u64;
                let end = (addr + num_words) as usize;
                if end > rt.memory.len() {
                    rt.memory.resize(end, 0);
                }
                rt.write_reg(instr.dst, addr);
                rt.pc += 1;
            }

            OP_LOAD => {
                let addr = rt.resolve_u64(instr.src0, flags, 0);
                let val = rt.read_memory(addr);
                rt.write_reg(instr.dst, val);
                rt.pc += 1;
            }

            OP_STORE => {
                let val = rt.resolve_u64(instr.src0, flags, 0);
                let addr = rt.resolve_u64(instr.src1, flags, 1);
                rt.write_memory(addr, val);
                rt.pc += 1;
            }

            OP_GEP => {
                let base = rt.resolve_u64(instr.src0, flags, 0);
                let index = rt.resolve_u64(instr.src1, flags, 1);
                let elem_size = rt.resolve_u64(instr.aux0, flags, 3);
                let addr = base.wrapping_add(index.wrapping_mul(elem_size));
                rt.write_reg(instr.dst, addr);
                rt.pc += 1;
            }

            _ => panic!("unsupported opcode 0x{op:02X} at pc={}", rt.pc),
        }
    }
}

fn block_pc(program: &AdaptiveProgram<u64>, block_id: u64) -> u64 {
    program.block_table[block_id as usize].instr_offset
}
