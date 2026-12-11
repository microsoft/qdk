# Copyright (c) Microsoft Corporation.
# Licensed under the MIT License.

from pathlib import Path
import random
from typing import Callable, Literal, List, Optional, Tuple, TypeAlias, Union, cast
import pyqir
from .._native import (
    QirInstructionId,
    QirInstruction,
    run_clifford,
    run_clifford_adaptive,
    run_clifford_adaptive_and_get_tableau,
    run_parallel_shots,
    run_adaptive_parallel_shots,
    run_cpu_adaptive,
    run_cpu_full_state,
    NoiseConfig,
    LossPolicy,
    GpuContext,
    try_create_gpu_adapter,
    Result,
)
from pyqir import (
    BasicBlock,
    Call,
    Context,
    FloatConstant,
    Function,
    FunctionType,
    IntConstant,
    Module,
    Opcode,
    PointerType,
    Type,
    Value,
    Linkage,
)
from .._types import QirInputData
from typing import TYPE_CHECKING
from .._adaptive_pass import (
    AdaptiveProfilePass,
    AdaptiveProgram,
    Bytecode,
    OP_RECORD_OUTPUT,
    validate_qubit_arguments,
)

if TYPE_CHECKING:
    from qodec import Qodec

    from .._native import GpuShotResults  # This is in the pyi file only
    from .decoders import PrepareDecoder


class AggregateGatesPass(pyqir.QirModuleVisitor):
    def __init__(self) -> None:
        super().__init__()
        self.gates: List[QirInstruction | Tuple] = []
        self.required_num_qubits: Optional[int] = None
        self.required_num_results: Optional[int] = None

    def _get_value_as_string(self, value: Value) -> str:
        value_bytes = pyqir.extract_byte_string(value)
        if value_bytes is None:
            return ""
        return value_bytes.decode("utf-8")

    def run(self, qir: Module) -> None:
        errors = qir.verify()
        if errors is not None:
            raise ValueError(f"Module verification failed: {errors}")

        # verify that the module is base profile
        func = next(filter(pyqir.is_entry_point, qir.functions))
        self.required_num_qubits = pyqir.required_num_qubits(func)
        self.required_num_results = pyqir.required_num_results(func)

        super().run(qir)

    def run_and_collect(
        self, qir: Module
    ) -> Tuple[List[QirInstruction | Tuple], int, int]:
        self.run(qir)
        assert self.required_num_qubits is not None
        assert self.required_num_results is not None
        return (self.gates, self.required_num_qubits, self.required_num_results)

    def _on_block(self, block: BasicBlock) -> None:
        if (
            block.terminator
            and block.terminator.opcode == Opcode.BR
            and len(block.terminator.operands) > 1
        ):
            raise ValueError(
                "simulation of programs with branching control flow is not supported"
            )
        super()._on_block(block)

    def _on_call_instr(self, call: Call) -> None:
        callee_name = call.callee.name
        if callee_name == "__quantum__qis__ccx__body":
            validate_qubit_arguments(call)
            self.gates.append(
                (
                    QirInstructionId.CCX,
                    pyqir.ptr_id(call.args[0]),
                    pyqir.ptr_id(call.args[1]),
                    pyqir.ptr_id(call.args[2]),
                )
            )
        elif callee_name == "__quantum__qis__cx__body":
            validate_qubit_arguments(call)
            self.gates.append(
                (
                    QirInstructionId.CX,
                    pyqir.ptr_id(call.args[0]),
                    pyqir.ptr_id(call.args[1]),
                )
            )
        elif callee_name == "__quantum__qis__cy__body":
            validate_qubit_arguments(call)
            self.gates.append(
                (
                    QirInstructionId.CY,
                    pyqir.ptr_id(call.args[0]),
                    pyqir.ptr_id(call.args[1]),
                )
            )
        elif callee_name == "__quantum__qis__cz__body":
            validate_qubit_arguments(call)
            self.gates.append(
                (
                    QirInstructionId.CZ,
                    pyqir.ptr_id(call.args[0]),
                    pyqir.ptr_id(call.args[1]),
                )
            )
        elif callee_name == "__quantum__qis__swap__body":
            validate_qubit_arguments(call)
            self.gates.append(
                (
                    QirInstructionId.SWAP,
                    pyqir.ptr_id(call.args[0]),
                    pyqir.ptr_id(call.args[1]),
                )
            )
        elif callee_name == "__quantum__qis__rx__body":
            angle = cast(FloatConstant, call.args[0]).value
            self.gates.append(
                (
                    QirInstructionId.RX,
                    angle,
                    pyqir.ptr_id(call.args[1]),
                )
            )
        elif callee_name == "__quantum__qis__rxx__body":
            validate_qubit_arguments(call)
            angle = cast(FloatConstant, call.args[0]).value
            self.gates.append(
                (
                    QirInstructionId.RXX,
                    angle,
                    pyqir.ptr_id(call.args[1]),
                    pyqir.ptr_id(call.args[2]),
                )
            )
        elif callee_name == "__quantum__qis__ry__body":
            angle = cast(FloatConstant, call.args[0]).value
            self.gates.append(
                (
                    QirInstructionId.RY,
                    angle,
                    pyqir.ptr_id(call.args[1]),
                )
            )
        elif callee_name == "__quantum__qis__ryy__body":
            validate_qubit_arguments(call)
            angle = cast(FloatConstant, call.args[0]).value
            self.gates.append(
                (
                    QirInstructionId.RYY,
                    angle,
                    pyqir.ptr_id(call.args[1]),
                    pyqir.ptr_id(call.args[2]),
                )
            )
        elif callee_name == "__quantum__qis__rz__body":
            angle = cast(FloatConstant, call.args[0]).value
            self.gates.append(
                (
                    QirInstructionId.RZ,
                    angle,
                    pyqir.ptr_id(call.args[1]),
                )
            )
        elif callee_name == "__quantum__qis__rzz__body":
            validate_qubit_arguments(call)
            angle = cast(FloatConstant, call.args[0]).value
            self.gates.append(
                (
                    QirInstructionId.RZZ,
                    angle,
                    pyqir.ptr_id(call.args[1]),
                    pyqir.ptr_id(call.args[2]),
                )
            )
        elif callee_name == "__quantum__qis__h__body":
            self.gates.append((QirInstructionId.H, pyqir.ptr_id(call.args[0])))
        elif callee_name == "__quantum__qis__s__body":
            self.gates.append((QirInstructionId.S, pyqir.ptr_id(call.args[0])))
        elif callee_name == "__quantum__qis__s__adj":
            self.gates.append((QirInstructionId.SAdj, pyqir.ptr_id(call.args[0])))
        elif callee_name == "__quantum__qis__sx__body":
            self.gates.append((QirInstructionId.SX, pyqir.ptr_id(call.args[0])))
        elif callee_name == "__quantum__qis__t__body":
            self.gates.append((QirInstructionId.T, pyqir.ptr_id(call.args[0])))
        elif callee_name == "__quantum__qis__t__adj":
            self.gates.append((QirInstructionId.TAdj, pyqir.ptr_id(call.args[0])))
        elif callee_name == "__quantum__qis__x__body":
            self.gates.append((QirInstructionId.X, pyqir.ptr_id(call.args[0])))
        elif callee_name == "__quantum__qis__y__body":
            self.gates.append((QirInstructionId.Y, pyqir.ptr_id(call.args[0])))
        elif callee_name == "__quantum__qis__z__body":
            self.gates.append((QirInstructionId.Z, pyqir.ptr_id(call.args[0])))
        elif callee_name == "__quantum__qis__m__body":
            self.gates.append(
                (
                    QirInstructionId.M,
                    pyqir.ptr_id(call.args[0]),
                    pyqir.ptr_id(call.args[1]),
                )
            )
        elif callee_name == "__quantum__qis__mx__body":
            self.gates.append(
                (
                    QirInstructionId.MX,
                    pyqir.ptr_id(call.args[0]),
                    pyqir.ptr_id(call.args[1]),
                )
            )
        elif callee_name == "__quantum__qis__my__body":
            self.gates.append(
                (
                    QirInstructionId.MY,
                    pyqir.ptr_id(call.args[0]),
                    pyqir.ptr_id(call.args[1]),
                )
            )
        elif callee_name == "__quantum__qis__mz__body":
            self.gates.append(
                (
                    QirInstructionId.MZ,
                    pyqir.ptr_id(call.args[0]),
                    pyqir.ptr_id(call.args[1]),
                )
            )
        elif callee_name == "__quantum__qis__mresetz__body":
            self.gates.append(
                (
                    QirInstructionId.MResetZ,
                    pyqir.ptr_id(call.args[0]),
                    pyqir.ptr_id(call.args[1]),
                )
            )
        elif callee_name == "__quantum__qis__mxx__body":
            self.gates.append(
                (
                    QirInstructionId.MXX,
                    pyqir.ptr_id(call.args[0]),
                    pyqir.ptr_id(call.args[1]),
                    pyqir.ptr_id(call.args[2]),
                )
            )
        elif callee_name == "__quantum__qis__myy__body":
            self.gates.append(
                (
                    QirInstructionId.MYY,
                    pyqir.ptr_id(call.args[0]),
                    pyqir.ptr_id(call.args[1]),
                    pyqir.ptr_id(call.args[2]),
                )
            )
        elif callee_name == "__quantum__qis__mzz__body":
            self.gates.append(
                (
                    QirInstructionId.MZZ,
                    pyqir.ptr_id(call.args[0]),
                    pyqir.ptr_id(call.args[1]),
                    pyqir.ptr_id(call.args[2]),
                )
            )
        elif callee_name == "__quantum__qis__mzy__body":
            self.gates.append(
                (
                    QirInstructionId.MZY,
                    pyqir.ptr_id(call.args[0]),
                    pyqir.ptr_id(call.args[1]),
                    pyqir.ptr_id(call.args[2]),
                )
            )
        elif callee_name == "__quantum__qis__reset__body":
            self.gates.append((QirInstructionId.RESET, pyqir.ptr_id(call.args[0])))
        elif callee_name == "__quantum__qis__move__body":
            self.gates.append(
                (
                    QirInstructionId.Move,
                    pyqir.ptr_id(call.args[0]),
                )
            )
        elif callee_name == "__quantum__rt__readout_noise":
            p_zero_as_one = cast(FloatConstant, call.args[0]).value
            p_one_as_zero = cast(FloatConstant, call.args[1]).value
            self.gates.append(
                (
                    QirInstructionId.ReadoutNoise,
                    p_zero_as_one,
                    p_one_as_zero,
                    pyqir.ptr_id(call.args[2]),
                )
            )
        elif callee_name == "__quantum__rt__result_record_output":
            tag = self._get_value_as_string(call.args[1])
            self.gates.append(
                (
                    QirInstructionId.ResultRecordOutput,
                    str(pyqir.ptr_id(call.args[0])),
                    tag,
                )
            )
        elif callee_name == "__quantum__rt__tuple_record_output":
            tag = self._get_value_as_string(call.args[1])
            value = cast(IntConstant, call.args[0]).value
            self.gates.append(
                (
                    QirInstructionId.TupleRecordOutput,
                    str(value),
                    tag,
                )
            )
        elif callee_name == "__quantum__rt__array_record_output":
            tag = self._get_value_as_string(call.args[1])
            value = cast(IntConstant, call.args[0]).value
            self.gates.append(
                (
                    QirInstructionId.ArrayRecordOutput,
                    str(value),
                    tag,
                )
            )
        elif (
            callee_name == "__quantum__rt__initialize"
            or callee_name == "__quantum__rt__begin_parallel"
            or callee_name == "__quantum__rt__end_parallel"
            or callee_name == "__quantum__qis__barrier__body"
        ):
            pass
        elif "qdk_noise" in cast(Function, call.callee).attributes.func:
            validate_qubit_arguments(call)
        else:
            raise ValueError(f"Unsupported call instruction: {callee_name}")


class CorrelatedNoisePass(AggregateGatesPass):
    """
    This pass replaces the QIR intrinsics that are in the provided NoiseConfig
    by correlated noise instructions that the simulator understands.
    """

    def __init__(self, noise_config: NoiseConfig):
        super().__init__()
        self.noise_intrinsics_table = noise_config.intrinsics

    def _on_call_instr(self, call: Call) -> None:
        callee_name = call.callee.name
        if callee_name in self.noise_intrinsics_table:
            validate_qubit_arguments(call)
            self.gates.append(
                (
                    QirInstructionId.CorrelatedNoise,
                    self.noise_intrinsics_table.get_intrinsic_id(callee_name),
                    [pyqir.ptr_id(arg) for arg in call.args],
                )
            )
        elif "qdk_noise" in cast(Function, call.callee).attributes.func:
            # If we are running a noisy simulation, we treat
            # missing noise intrinsics as an error.
            raise ValueError(f"Missing noise intrinsic: {callee_name}")
        else:
            super()._on_call_instr(call)


class GpuCorrelatedNoisePass(AggregateGatesPass):
    """
    A special case of the CorrelatedNoisePass that uses data loaded
    directly from rust instead of a NoiseConfig object to detect the
    correlated noise intrinsics.
    """

    def __init__(self, noise_table: List[Tuple[int, str, int]]):
        super().__init__()
        self.noise_table = dict()
        for table_id, name, _count in noise_table:
            self.noise_table[name] = table_id

    def _on_call_instr(self, call: Call) -> None:
        callee_name = call.callee.name
        if callee_name in self.noise_table:
            validate_qubit_arguments(call)
            self.gates.append(
                (
                    QirInstructionId.CorrelatedNoise,
                    int(self.noise_table[callee_name]),  # Noise table ID
                    [pyqir.ptr_id(qubit) for qubit in call.args],  # qubit args
                )
            )
        elif "qdk_noise" in cast(Function, call.callee).attributes.func:
            # If we are running a noisy simulation, we treat
            # missing noise intrinsics as an error.
            raise ValueError(f"Missing noise intrinsic: {callee_name}")
        else:
            super()._on_call_instr(call)


class OutputRecordingPass(pyqir.QirModuleVisitor):
    def __init__(self) -> None:
        super().__init__()
        self._output_str = ""
        self._closers: List[str] = []
        self._counters: List[int] = []
        self._process_fn: Optional[Callable[[List[object]], object]] = None
        # Running index into the per-shot ordered output record values (`v`)
        # supplied to `process_output`. Incremented for each leaf record output
        # (result / bool / int / double) so measurement results and classical
        # records are addressed uniformly.
        self._record_index = 0

    def process_output(self, records: List[object]) -> object:
        if self._process_fn:
            return self._process_fn(records)
        # No output recording in the program: fall back to reporting the raw
        # measurement results as a string ('0'/'1'/'L').
        return "".join(
            "0" if r == Result.Zero else "1" if r == Result.One else "L"
            for r in records
        )

    def _on_function(self, function: Function) -> None:
        if pyqir.is_entry_point(function):
            super()._on_function(function)
            while len(self._closers) > 0:
                self._output_str += self._closers.pop()
                self._counters.pop()
            if len(self._output_str) != 0:
                # ``v`` holds every recorded output value (measurement results
                # and classical records alike) in the order they were recorded
                # during the shot.
                self._process_fn = eval(f"lambda v: {self._output_str}")

    def _record_leaf(self, expr: str) -> None:
        """Append a leaf value expression and close any containers it completes."""
        self._output_str += expr
        while len(self._counters) > 0:
            self._output_str += ","
            self._counters[-1] -= 1
            if self._counters[-1] == 0:
                self._output_str += self._closers[-1]
                self._closers.pop()
                self._counters.pop()
            else:
                break

    def _record_next_value(self) -> None:
        """Record the next ordered output value, whatever its type."""
        self._record_leaf(f"v[{self._record_index}]")
        self._record_index += 1

    def _on_rt_result_record_output(
        self, call: Call, result: Value, target: Value
    ) -> None:
        self._record_next_value()

    def _on_rt_bool_record_output(
        self, call: Call, value: Value, target: Value
    ) -> None:
        self._record_next_value()

    def _on_rt_int_record_output(self, call: Call, value: Value, target: Value) -> None:
        self._record_next_value()

    def _on_rt_double_record_output(
        self, call: Call, value: Value, target: Value
    ) -> None:
        self._record_next_value()

    def _on_rt_array_record_output(
        self, call: Call, value: Value, target: Value
    ) -> None:
        assert isinstance(value, IntConstant)
        if value.value == 0:
            self._record_leaf("[]")
            return
        self._output_str += "["
        self._closers.append("]")
        # if len(self._counters) > 0:
        #     self._counters[-1] -= 1
        self._counters.append(cast(IntConstant, value).value)

    def _on_rt_tuple_record_output(
        self, call: Call, value: Value, target: Value
    ) -> None:
        assert isinstance(value, IntConstant)
        if value.value == 0:
            self._record_leaf("()")
            return
        self._output_str += "("
        self._closers.append(")")
        # if len(self._counters) > 0:
        #     self._counters[-1] -= 1
        self._counters.append(cast(IntConstant, value).value)


class DecomposeCcxPass(pyqir.QirModuleVisitor):
    h_func: Function
    t_func: Function
    tadj_func: Function
    cz_func: Function

    def __init__(self) -> None:
        super().__init__()

    def _on_module(self, module: Module) -> None:
        void = Type.void(module.context)
        qubit_ty = PointerType(Type.void(module.context))

        # Find or create all the needed functions.
        for func in module.functions:
            match func.name:
                case "__quantum__qis__h__body":
                    self.h_func = func
                case "__quantum__qis__t__body":
                    self.t_func = func
                case "__quantum__qis__t__adj":
                    self.tadj_func = func
                case "__quantum__qis__cz__body":
                    self.cz_func = func
        if not hasattr(self, "h_func"):
            self.h_func = Function(
                FunctionType(void, [qubit_ty]),
                Linkage.EXTERNAL,
                "__quantum__qis__h__body",
                module,
            )
        if not hasattr(self, "t_func"):
            self.t_func = Function(
                FunctionType(void, [qubit_ty]),
                Linkage.EXTERNAL,
                "__quantum__qis__t__body",
                module,
            )
        if not hasattr(self, "tadj_func"):
            self.tadj_func = Function(
                FunctionType(void, [qubit_ty]),
                Linkage.EXTERNAL,
                "__quantum__qis__t__adj",
                module,
            )
        if not hasattr(self, "cz_func"):
            self.cz_func = Function(
                FunctionType(void, [qubit_ty, qubit_ty]),
                Linkage.EXTERNAL,
                "__quantum__qis__cz__body",
                module,
            )
        super()._on_module(module)

    def _on_qis_ccx(
        self,
        call: Call,
        ctrl1: Value,
        ctrl2: Value,
        target: Value,
    ) -> None:
        validate_qubit_arguments(call)
        self.builder.insert_before(call)
        self.builder.call(self.h_func, [target])
        self.builder.call(self.tadj_func, [ctrl1])
        self.builder.call(self.tadj_func, [ctrl2])
        self.builder.call(self.h_func, [ctrl1])
        self.builder.call(self.cz_func, [target, ctrl1])
        self.builder.call(self.h_func, [ctrl1])
        self.builder.call(self.t_func, [ctrl1])
        self.builder.call(self.h_func, [target])
        self.builder.call(self.cz_func, [ctrl2, target])
        self.builder.call(self.h_func, [target])
        self.builder.call(self.h_func, [ctrl1])
        self.builder.call(self.cz_func, [ctrl2, ctrl1])
        self.builder.call(self.h_func, [ctrl1])
        self.builder.call(self.t_func, [target])
        self.builder.call(self.tadj_func, [ctrl1])
        self.builder.call(self.h_func, [target])
        self.builder.call(self.cz_func, [ctrl2, target])
        self.builder.call(self.h_func, [target])
        self.builder.call(self.h_func, [ctrl1])
        self.builder.call(self.cz_func, [target, ctrl1])
        self.builder.call(self.h_func, [ctrl1])
        self.builder.call(self.tadj_func, [target])
        self.builder.call(self.t_func, [ctrl1])
        self.builder.call(self.h_func, [ctrl1])
        self.builder.call(self.cz_func, [ctrl2, ctrl1])
        self.builder.call(self.h_func, [ctrl1])
        self.builder.call(self.h_func, [target])
        call.erase()


JOINT_MEASUREMENTS = [
    "__quantum__qis__mxx__body",
    "__quantum__qis__myy__body",
    "__quantum__qis__mzz__body",
    "__quantum__qis__mzy__body",
]


# Pass to decompose all measurements that are not natively supported by the GPU simulator.
# For now, GPU simulator does not support joint measurements.
class DecomposeMeasurementsPass(pyqir.QirModuleVisitor):
    h_func: Function
    s_func: Function
    sadj_func: Function
    mz_func: Function
    cx_func: Function
    cy_func: Function

    def __init__(self) -> None:
        super().__init__()

    def _on_module(self, module: Module) -> None:
        void = Type.void(module.context)
        qubit_ty = PointerType(Type.void(module.context))

        # Find or create all the needed functions.
        for func in module.functions:
            match func.name:
                case "__quantum__qis__h__body":
                    self.h_func = func
                case "__quantum__qis__s__body":
                    self.s_func = func
                case "__quantum__qis__s__adj":
                    self.sadj_func = func
                case "__quantum__qis__m__body":
                    self.mz_func = func
                case "__quantum__qis__cx__body":
                    self.cx_func = func
                case "__quantum__qis__cy__body":
                    self.cy_func = func
        if not hasattr(self, "h_func"):
            self.h_func = Function(
                FunctionType(void, [qubit_ty]),
                Linkage.EXTERNAL,
                "__quantum__qis__h__body",
                module,
            )
        if not hasattr(self, "s_func"):
            self.s_func = Function(
                FunctionType(void, [qubit_ty]),
                Linkage.EXTERNAL,
                "__quantum__qis__s__body",
                module,
            )
        if not hasattr(self, "sadj_func"):
            self.sadj_func = Function(
                FunctionType(void, [qubit_ty]),
                Linkage.EXTERNAL,
                "__quantum__qis__s__adj",
                module,
            )
        if not hasattr(self, "mz_func"):
            self.mz_func = Function(
                FunctionType(void, [qubit_ty, qubit_ty]),
                Linkage.EXTERNAL,
                "__quantum__qis__m__body",
                module,
            )
        if not hasattr(self, "cx_func"):
            self.cx_func = Function(
                FunctionType(void, [qubit_ty, qubit_ty]),
                Linkage.EXTERNAL,
                "__quantum__qis__cx__body",
                module,
            )
        if not hasattr(self, "cy_func"):
            self.cy_func = Function(
                FunctionType(void, [qubit_ty, qubit_ty]),
                Linkage.EXTERNAL,
                "__quantum__qis__cy__body",
                module,
            )
        super()._on_module(module)

    def _on_call_instr(self, call: Call) -> None:
        name = call.callee.name
        if name == "__quantum__qis__mx__body":
            self._on_qis_mx(call, call.args[0], call.args[1])
        elif name == "__quantum__qis__my__body":
            self._on_qis_my(call, call.args[0], call.args[1])
        elif name in JOINT_MEASUREMENTS:
            # Each joint measurement is measured on `qubit2`: the gates before the `mz` map the joint
            # observable onto Z of `qubit2`, and the gates after it undo that mapping, so both qubits keep
            # the post-measurement state of a native joint measurement. No ancilla is needed.
            # TODO(pjain): Handle noise for joint measurements
            match name:
                case "__quantum__qis__mxx__body":
                    self._on_qis_mxx(call, call.args[0], call.args[1], call.args[2])
                case "__quantum__qis__myy__body":
                    self._on_qis_myy(call, call.args[0], call.args[1], call.args[2])
                case "__quantum__qis__mzz__body":
                    self._on_qis_mzz(call, call.args[0], call.args[1], call.args[2])
                case "__quantum__qis__mzy__body":
                    self._on_qis_mzy(call, call.args[0], call.args[1], call.args[2])
        else:
            super()._on_call_instr(call)

    def _on_qis_mx(self, call: Call, target: Value, result: Value) -> None:
        self.builder.insert_before(call)
        self.builder.call(self.h_func, [target])
        self.builder.call(self.mz_func, [target, result])
        self.builder.call(self.h_func, [target])
        call.erase()

    def _on_qis_my(self, call: Call, target: Value, result: Value) -> None:
        self.builder.insert_before(call)
        self.builder.call(self.sadj_func, [target])
        self.builder.call(self.h_func, [target])
        self.builder.call(self.mz_func, [target, result])
        self.builder.call(self.h_func, [target])
        self.builder.call(self.s_func, [target])
        call.erase()

    def _on_qis_mxx(self, call: Call, q1: Value, q2: Value, result: Value) -> None:
        self.builder.insert_before(call)
        self.builder.call(self.cx_func, [q2, q1])
        self.builder.call(self.h_func, [q2])
        self.builder.call(self.mz_func, [q2, result])
        self.builder.call(self.h_func, [q2])
        self.builder.call(self.cx_func, [q2, q1])
        call.erase()

    def _on_qis_myy(self, call: Call, q1: Value, q2: Value, result: Value) -> None:
        self.builder.insert_before(call)
        self.builder.call(self.cy_func, [q2, q1])
        self.builder.call(self.sadj_func, [q2])
        self.builder.call(self.h_func, [q2])
        self.builder.call(self.mz_func, [q2, result])
        self.builder.call(self.h_func, [q2])
        self.builder.call(self.s_func, [q2])
        self.builder.call(self.cy_func, [q2, q1])
        call.erase()

    def _on_qis_mzz(self, call: Call, q1: Value, q2: Value, result: Value) -> None:
        self.builder.insert_before(call)
        self.builder.call(self.cx_func, [q1, q2])
        self.builder.call(self.mz_func, [q2, result])
        self.builder.call(self.cx_func, [q1, q2])
        call.erase()

    def _on_qis_mzy(self, call: Call, q1: Value, q2: Value, result: Value) -> None:
        self.builder.insert_before(call)
        self.builder.call(self.sadj_func, [q2])
        self.builder.call(self.h_func, [q2])
        self.builder.call(self.cx_func, [q1, q2])
        self.builder.call(self.mz_func, [q2, result])
        self.builder.call(self.cx_func, [q1, q2])
        self.builder.call(self.h_func, [q2])
        self.builder.call(self.s_func, [q2])
        call.erase()


Simulator: TypeAlias = Callable[
    [List[QirInstruction], int, int, int, NoiseConfig, int], str
]


def _validate_noise_intrinsics(mod: Module, noise: Optional[NoiseConfig]) -> None:
    if noise is None:
        return
    for function in mod.functions:
        if (
            function.name in noise.intrinsics
            and "qdk_noise" not in function.attributes.func
        ):
            raise ValueError(
                f"Noise table '{function.name}' does not name a noise intrinsic."
            )


def preprocess_simulation_input(
    input: Union[QirInputData, str, bytes],
    shots: Optional[int] = 1,
    noise: Optional[NoiseConfig] = None,
    seed: Optional[int] = None,
) -> tuple[Module, int, Optional[NoiseConfig], int]:
    if shots is None:
        shots = 1
    # If no seed specified, generate a random u32 to use
    if seed is None:
        seed = random.randint(0, 2**32 - 1)
    if isinstance(noise, tuple):
        raise ValueError(
            "Specifying Pauli noise via a tuple is not supported. Use a NoiseConfig instead."
        )

    context = Context()
    if isinstance(input, QirInputData):
        mod = Module.from_ir(context, str(input))
    elif isinstance(input, str):
        mod = Module.from_ir(context, input)
    else:
        mod = Module.from_bitcode(context, input)

    _validate_noise_intrinsics(mod, noise)

    return (mod, shots, noise, seed)


def is_adaptive(mod: Module) -> bool:
    """Check if the QIR module uses the Adaptive Profile."""
    entry = next(filter(pyqir.is_entry_point, mod.functions), None)
    if entry is None:
        return False
    func_attrs = entry.attributes.func
    if "qir_profiles" not in func_attrs:
        return False
    return func_attrs["qir_profiles"].string_value == "adaptive_profile"


def str_to_result(result: str):
    match result:
        case "0":
            return Result.Zero
        case "1":
            return Result.One
        case "L":
            return Result.Loss
        case _:
            raise ValueError(f"Invalid result {result}")


def run_base(
    rust_run_base_fn: Callable,
    mod: Module,
    shots: int,
    noise: Optional[NoiseConfig],
    seed: int,
):
    """
    Runs a base profile program given a rust simulator. Adds output recording logic.
    """
    if noise is None:
        gates, num_qubits, num_results = AggregateGatesPass().run_and_collect(mod)
    else:
        gates, num_qubits, num_results = CorrelatedNoisePass(noise).run_and_collect(mod)
    recorder = OutputRecordingPass()
    recorder.run(mod)
    return list(
        map(
            recorder.process_output,
            rust_run_base_fn(gates, num_qubits, num_results, shots, noise, seed),
        )
    )


def run_adaptive(
    rust_run_adaptive_fn: Callable,
    mod: Module,
    program: AdaptiveProgram,
    shots: int,
    noise: Optional[NoiseConfig],
    seed: int,
):
    """
    Runs an adaptive profile program given a rust simulator. Adds output recording logic.
    """
    results = rust_run_adaptive_fn(program.as_dict(), shots, noise, seed)
    recorder = OutputRecordingPass()
    recorder.run(mod)
    # Each shot result is the ordered list of that shot's recorded output values.
    return [recorder.process_output(records) for records in results]


def run_qir_clifford(
    input: Union[QirInputData, str, bytes],
    shots: Optional[int] = 1,
    noise: Optional[NoiseConfig] = None,
    seed: Optional[int] = None,
) -> List:
    mod, shots, noise, seed = preprocess_simulation_input(input, shots, noise, seed)
    DecomposeCcxPass().run(mod)
    _validate_noise_intrinsics(mod, noise)
    if is_adaptive(mod):
        program = AdaptiveProfilePass(Bytecode.Bit64).run(mod, noise)
        return run_adaptive(run_clifford_adaptive, mod, program, shots, noise, seed)
    else:
        return run_base(run_clifford, mod, shots, noise, seed)


def run_qir_clifford_and_get_tableau(
    input: Union[QirInputData, str, bytes],
    noise: Optional[NoiseConfig] = None,
    seed: Optional[int] = None,
) -> Optional[Tuple[List[str], List[str], List[Result]]]:
    """
    Testing hook: runs one shot of an adaptive profile QIR program on the stabilizer
    simulator and returns its final tableau and measurement record, as
    `(destabilizers, stabilizers, measurements)`, or `None` if the final state is not
    a stabilizer state.
    """
    mod, _, noise, seed = preprocess_simulation_input(input, 1, noise, seed)
    DecomposeCcxPass().run(mod)
    if not is_adaptive(mod):
        raise ValueError("expected an adaptive profile QIR program")
    program = AdaptiveProfilePass(Bytecode.Bit64).run(mod, noise)
    return run_clifford_adaptive_and_get_tableau(program.as_dict(), noise, seed)


def run_qir_cpu(
    input: Union[QirInputData, str, bytes],
    shots: Optional[int] = 1,
    noise: Optional[NoiseConfig] = None,
    seed: Optional[int] = None,
) -> List:
    mod, shots, noise, seed = preprocess_simulation_input(input, shots, noise, seed)
    DecomposeCcxPass().run(mod)
    _validate_noise_intrinsics(mod, noise)
    if is_adaptive(mod):
        program = AdaptiveProfilePass(Bytecode.Bit64).run(mod, noise)
        return run_adaptive(run_cpu_adaptive, mod, program, shots, noise, seed)
    else:
        return run_base(run_cpu_full_state, mod, shots, noise, seed)


def run_qir_gpu(
    input: Union[QirInputData, str, bytes],
    shots: Optional[int] = 1,
    noise: Optional[NoiseConfig] = None,
    seed: Optional[int] = None,
) -> List:
    mod, shots, noise, seed = preprocess_simulation_input(input, shots, noise, seed)
    # Ccx is not support in the GPU simulator, decompose it
    DecomposeCcxPass().run(mod)
    # The GPU has no native X/Y-basis measurement, so lower MX/MY to MZ.
    # This pass also throws an error if joint measurements are present in the module.
    DecomposeMeasurementsPass().run(mod)
    _validate_noise_intrinsics(mod, noise)
    if is_adaptive(mod):
        program = AdaptiveProfilePass(Bytecode.Bit32).run(mod, noise)
        return run_adaptive(
            run_adaptive_parallel_shots, mod, program, shots, noise, seed
        )
    else:
        return run_base(run_parallel_shots, mod, shots, noise, seed)


def prepare_qir_with_correlated_noise(
    input: Union[QirInputData, str, bytes],
    noise_tables: List[Tuple[int, str, int]],
) -> Tuple[List[QirInstruction | Tuple], int, int]:
    # Turn the input into a QIR module
    mod, _, _, _ = preprocess_simulation_input(input, None, None, None)

    # Ccx is not support in the GPU simulator, decompose it
    DecomposeCcxPass().run(mod)
    # The GPU has no native X/Y-basis measurement, so lower MX/MY to MZ.
    # This pass also throws an error if joint measurements are present in the module.
    DecomposeMeasurementsPass().run(mod)
    # Extract the gates including correlated noise instructions
    return GpuCorrelatedNoisePass(noise_tables).run_and_collect(mod)


class GpuSimulator:
    """
    Represents a GPU-based QIR simulator. This is a 'full state' simulator that can simulate
    quantum programs, including non-Clifford gates, up to a limit of 27 qubits.
    """

    def __init__(self):
        self.gpu_context = GpuContext()
        self._is_adaptive = False
        self._recorder: Optional[OutputRecordingPass] = None
        self.tables = None

    def load_noise_tables(
        self,
        noise_dir: str,
    ):
        """
        Loads noise tables from the specified directory path. For each .csv file found in the directory,
        the noise table is loaded and associated with a unique identifier. The name of the file (without the .csv extension)
        is used as the label for the noise table, which should match the QIR instruction that will apply noise using this table.

        If testing various noise models, you may load new noise models at any time by calling this method again
        with a different directory path. Previously loaded noise tables will be replaced. The program currently loaded
        into the simulator (if any) will remain loaded, but any subsequent calls to `run_shots` will use the newly loaded noise tables.

        Each line of the table should be of the format: "IXYZ,1.345e-4" where IXYZ is a string of Pauli operators
        representing the error on each qubit (Z applying to the first qubit argument, Y to the second, etc.), and the second value
        is the corresponding error probability for that specific Pauli string.

        Blank lines, lines starting with #, or lines that start with the string "pauli" (i.e., a column header) are ignored.
        """
        self.tables = self.gpu_context.load_noise_tables(noise_dir)

    def set_program(self, input: Union[QirInputData, str, bytes]):
        """
        Load the QIR program into the GPU simulator, preparing it for execution. You may load and run
        multiple programs sequentially by calling this method multiple times before calling `run_shots`
        without needing to create a new simulator instance or reloading noise tables.
        """
        # Parse the QIR module to detect profile
        mod, _, _, _ = preprocess_simulation_input(input, None, None, None)
        if is_adaptive(mod):
            self._is_adaptive = True
            # Ccx is not supported in the GPU simulator, decompose it
            DecomposeCcxPass().run(mod)
            # The GPU has no native X/Y-basis measurement, so lower MX/MY to MZ.
            # This pass also throws an error if joint measurements are present in the module.
            DecomposeMeasurementsPass().run(mod)
            # Build noise_intrinsics dict from loaded noise tables (if any)
            noise_intrinsics = None
            if self.tables is not None:
                noise_intrinsics = {name: table_id for table_id, name, _ in self.tables}
            program = AdaptiveProfilePass(Bytecode.Bit32).run(
                mod, noise_intrinsics=noise_intrinsics
            )
            self.gpu_context.set_adaptive_program(program.as_dict())
            # This is used later for output recording
            self._recorder = OutputRecordingPass()
            self._recorder.run(mod)
        else:
            self._is_adaptive = False
            self.gates, self.required_num_qubits, self.required_num_results = (
                prepare_qir_with_correlated_noise(
                    input, self.tables if not self.tables is None else []
                )
            )
            self.gpu_context.set_program(
                cast(List[QirInstruction], self.gates),
                self.required_num_qubits,
                self.required_num_results,
            )

    def run_shots(self, shots: int, seed: Optional[int] = None) -> "GpuShotResults":
        """
        Run the loaded QIR program for the specified number of shots, using an optional seed for reproducibility.
        If noise is to be applied, ensure that noise has been loaded prior to running shots.
        """
        seed = seed if seed is not None else random.randint(0, 2**32 - 1)
        if self._is_adaptive:
            assert self._recorder is not None
            results = self.gpu_context.run_adaptive_shots(shots, seed=seed)
            records = results.get("shot_output_records")
            for i, shot_ret_code in enumerate(results["shot_result_codes"]):
                if shot_ret_code == 0:
                    # If the ret_code was zero, we do an output recording pass
                    # over that shot's ordered record values.
                    shot_records = records[i] if records is not None else []
                    results["shot_results"][i] = self._recorder.process_output(
                        shot_records
                    )
                else:
                    # If the shot finished with a ret_code other than zero,
                    # we set the result to `None`.
                    results["shot_results"][i] = None
            return cast("GpuShotResults", results)
        return self.gpu_context.run_shots(shots, seed=seed)


def run_qir(
    input: Union[QirInputData, str, bytes],
    shots: Optional[int] = 1,
    noise: Optional[NoiseConfig] = None,
    seed: Optional[int] = None,
    type: Optional[Literal["stabilizer", "cpu", "gpu", "clifford"]] = None,
    *,
    qodec: Optional["Qodec"] = None,
    decoder: Optional["PrepareDecoder"] = None,
    on_shot_failure: Literal["discard", "raise", "retry"] = "discard",
    max_retries: int = 3,
) -> List:
    """
    Simulate the given QIR source.

    :param input: The QIR source to simulate.
    :param type: The type of simulator to use.
        Use ``"stabilizer"`` if your QIR only contains Clifford gates, a limited number of T gates, and measurements.
        Use ``"gpu"`` if you have a GPU available in your system.
        Use ``"cpu"`` as a fallback option if you don't have a GPU in your system.
        If ``None`` (default), the GPU simulator will be tried first, falling back to
        CPU if a suitable GPU device could not be located.
    :param shots: The number of shots to run.
    :param noise: A noise model to use in the simulation.
    :param seed: A seed for reproducibility.
    :param qodec: EXPERIMENTAL
        The Qodec used to build an error-correcting pipeline. Requires ``qdk[ec]``.
        Gadget equations are trusted as supplied. Use :func:`qdk.ec.audit` to
        check the declarations before execution; invalid equations may produce
        incorrect results or decoding failures.
        With a Qodec, ``None`` and ``"clifford"`` select the stabilizer backend,
        ``"cpu"`` selects the state-vector backend, and ``"gpu"`` is unsupported.
        A QIR call runs the instruction of the Qodec's top instruction set whose
        mnemonic is exactly the callee's name, so ``__quantum__qis__h__body``
        needs an instruction named ``__quantum__qis__h__body``, and a Q#
        ``body intrinsic`` operation ``foo`` runs ``foo``. A quantum
        ``__quantum__qis__`` call without such an instruction is an error.
        The last pointer arguments are results, which receive the instruction's
        outcomes and, when the call passes one per flag, its flags; the
        pointers before them bind its block operands, and other arguments bind
        its parameters in order.
        Each program qubit gets its own block; when a block encodes several
        logical qubits, the unused ones may be prepared and measured alongside it.
        A program qubit is prepared before its first use unless that use
        creates its block. Qubit preparation and restoring a destructively
        measured qubit use the instructions whose declared actions match. A
        raised flag the program does not receive fails the shot (see
        ``on_shot_failure``). Single-qubit Pauli decoder corrections, and
        gadget frame updates, are tracked in a noiseless Pauli frame rather
        than run as gates.
    :param decoder: EXPERIMENTAL
        A ``PrepareDecoder`` callable that prepares a decoder factory for
        each Qodec layer. ``None`` selects the built-in syndrome decoder.
        See :mod:`qdk.simulation.decoders` for built-in preparation functions and
        the optional :func:`~qdk.simulation.decoders.prepare_deq_decoder` adapter.
        The deq adapter derives connected gadget fault models
        from ``noise`` and uses bounded compositions with the selected deq
        coordinator (window by default) for supported non-adaptive Clifford
        programs, without changing the default QDK decoder. Its optional
        ``max_readout_score`` threshold uses this run's shot-failure policy
        for confidence-based selection without changing the output shape.
    :param on_shot_failure: EXPERIMENTAL
        Qodec shot policy: ``"discard"`` (default) returns only successes,
        ``"raise"`` stops on the first failure, and ``"retry"`` restarts failed shots.
        Discard and retry select accepted shots and can change the result distribution.
    :param max_retries: EXPERIMENTAL
        Additional attempts per Qodec shot under ``"retry"`` (default 3).
        Exhaustion re-raises the last failure without returning partial results.
    :return: A list of measurement results, in the order they happened during the simulation.
    :rtype: List
    :raises RuntimeError: If any GPU shot fails, including exceeding the eight-frame
        call-stack limit or the allocation limit. The error identifies the zero-based
        shot index and GPU error code. No partial results are returned.
    """
    if qodec is not None:
        from ._qodec._run import run_qir_with_qodec

        return run_qir_with_qodec(
            input,
            qodec,
            noise,
            shots,
            seed,
            decoder=decoder,
            type=type,
            on_shot_failure=on_shot_failure,
            max_retries=max_retries,
        )

    if decoder is not None:
        raise ValueError("A decoder requires a Qodec")

    if on_shot_failure != "discard" or max_retries != 3:
        raise ValueError("Shot failure options require a Qodec")

    if type is None:
        try:
            try_create_gpu_adapter()
            type = "gpu"
        except OSError:
            type = "cpu"

    match type:
        case "clifford" | "stabilizer":
            return run_qir_clifford(input, shots, noise, seed)
        case "cpu":
            return run_qir_cpu(input, shots, noise, seed)
        case "gpu":
            return run_qir_gpu(input, shots, noise, seed)
        case _:
            raise ValueError(f"Invalid simulator type: {type}")
