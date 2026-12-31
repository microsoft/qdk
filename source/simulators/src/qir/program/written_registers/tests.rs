// Copyright (c) Microsoft Corporation.
// Licensed under the MIT License.

//! Which registers a program's functions write, as building the program
//! learns them. That a return restores them is tested with the machine's
//! function calls (`machine/tests/control_flow.rs`).

use crate::bytecode::Function;
use crate::bytecode::encoding::{OP_ADD, OP_READ_RESULT, VOID_RETURN};
use crate::qir::QirProgram;
use crate::qir::test_utils::{
    binary, branch, call, call_return, copy_of, jump, program, read, ret, set,
};

/// Three functions on 16 registers. The entry block calls function 0 with
/// one argument, keeping its value in register 3, then with two. Function
/// 0, from block 1, has its parameters from register 10; it sets register
/// 7 and branches to block 2, which adds into register 8 and calls
/// function 1, keeping its value in register 5, or to block 3, which reads
/// a result into register 8. Function 1, at block 4, sets registers 12 and
/// 14. Block 5, which no function reaches, sets register 13 and jumps into
/// function 0; function 2, at block 5, is never called.
///
/// Function 0 writes 5, 7, 8, and its two parameter registers (the most a
/// call passes), 10 and 11: its span is 5–11, the lowest a kept value, the
/// highest a parameter. It holds neither the caller's 3, nor function 1's
/// 12 and 14, nor the unreached 13. Function 1's span is 12–14; function
/// 2's is empty.
#[test]
fn a_function_writes_its_parameters_and_what_the_blocks_it_reaches_write() {
    let mut bytecode = program(&[
        &[call(0, 1, 0, 3), call(0, 2, 0, VOID_RETURN), ret()],
        &[set(7, 1), branch(7, 2, 3)],
        &[binary(OP_ADD, 0, 8, 7, 7), call(1, 0, 0, 5), call_return(8)],
        &[read(OP_READ_RESULT, 8, 0), call_return(8)],
        &[set(12, 2), set(14, 3), call_return(12)],
        &[set(13, 0), jump(1)],
    ]);
    bytecode.num_registers = 16;
    bytecode.call_args = vec![0, 1];
    bytecode.function_table = vec![
        Function::from_tuple((1, 2, 10)),
        Function::from_tuple((4, 0, 0)),
        Function::from_tuple((5, 0, 0)),
    ];
    let program = QirProgram::new(copy_of(&bytecode)).expect("the program has no fault");
    let written = program.written_registers();
    assert_eq!(written.of(0), 5..12);
    assert_eq!(written.of(1), 12..15);
    assert_eq!(written.of(2).len(), 0, "function 2 is never called");
}
