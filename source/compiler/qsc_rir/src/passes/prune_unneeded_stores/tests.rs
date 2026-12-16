// Copyright (c) Microsoft Corporation.
// Licensed under the MIT License.

use expect_test::expect;

use crate::rir::{
    Block, BlockId, CallableId, Instruction, Literal, Operand, Program, Variable, VariableId,
};

use super::prune_unneeded_stores;

#[test]
fn removes_store_without_use() {
    let mut program = Program::with_blocks(vec![(
        BlockId(0),
        Block(vec![
            Instruction::Store(
                Operand::Literal(Literal::Bool(true)),
                Variable::new_boolean(VariableId(0)),
            ),
            Instruction::Return(None),
        ]),
    )]);

    // Before
    expect![[r#"
        Block:
            Variable(0, Boolean) = Store Bool(true)
            Return"#]]
    .assert_eq(&program.get_block(BlockId(0)).to_string());

    prune_unneeded_stores(&mut program);

    // After
    expect![[r#"
        Block:
            Return"#]]
    .assert_eq(&program.get_block(BlockId(0)).to_string());
}

#[test]
fn propagates_literal_within_block() {
    let stored_var = Variable::new_boolean(VariableId(0));
    let mut program = Program::with_blocks(vec![(
        BlockId(0),
        Block(vec![
            Instruction::Store(Operand::Literal(Literal::Bool(false)), stored_var),
            Instruction::LogicalNot(
                Operand::Variable(stored_var),
                Variable::new_boolean(VariableId(1)),
            ),
            Instruction::Return(None),
        ]),
    )]);

    // Before
    expect![[r#"
        Block:
            Variable(0, Boolean) = Store Bool(false)
            Variable(1, Boolean) = LogicalNot Variable(0, Boolean)
            Return"#]]
    .assert_eq(&program.get_block(BlockId(0)).to_string());

    prune_unneeded_stores(&mut program);

    // After
    expect![[r#"
        Block:
            Variable(1, Boolean) = LogicalNot Bool(false)
            Return"#]]
    .assert_eq(&program.get_block(BlockId(0)).to_string());
}

#[test]
fn keeps_store_for_cross_block_use() {
    let stored_var = Variable::new_boolean(VariableId(0));
    let mut program = Program::with_blocks(vec![
        (
            BlockId(0),
            Block(vec![
                Instruction::Store(Operand::Literal(Literal::Bool(true)), stored_var),
                Instruction::Jump(BlockId(1)),
            ]),
        ),
        (
            BlockId(1),
            Block(vec![
                Instruction::LogicalNot(
                    Operand::Variable(stored_var),
                    Variable::new_boolean(VariableId(1)),
                ),
                Instruction::Return(None),
            ]),
        ),
    ]);

    // Before
    expect![[r#"
        Block:
            Variable(0, Boolean) = Store Bool(true)
            Jump(1)"#]]
    .assert_eq(&program.get_block(BlockId(0)).to_string());
    expect![[r#"
        Block:
            Variable(1, Boolean) = LogicalNot Variable(0, Boolean)
            Return"#]]
    .assert_eq(&program.get_block(BlockId(1)).to_string());

    prune_unneeded_stores(&mut program);

    // After
    expect![[r#"
        Block:
            Variable(0, Boolean) = Store Bool(true)
            Jump(1)"#]]
    .assert_eq(&program.get_block(BlockId(0)).to_string());

    expect![[r#"
        Block:
            Variable(1, Boolean) = LogicalNot Variable(0, Boolean)
            Return"#]]
    .assert_eq(&program.get_block(BlockId(1)).to_string());
}

#[test]
fn removes_overwritten_store_and_keeps_last_value() {
    let stored_var = Variable::new_boolean(VariableId(0));
    let mut program = Program::with_blocks(vec![(
        BlockId(0),
        Block(vec![
            Instruction::Store(Operand::Literal(Literal::Bool(true)), stored_var),
            Instruction::Store(Operand::Literal(Literal::Bool(false)), stored_var),
            Instruction::Call(
                CallableId(1),
                vec![Operand::Variable(stored_var)],
                None,
                None,
            ),
            Instruction::Return(None),
        ]),
    )]);

    // Before
    expect![[r#"
            Block:
                Variable(0, Boolean) = Store Bool(true)
                Variable(0, Boolean) = Store Bool(false)
                Call id(1), args( Variable(0, Boolean), )
                Return"#]]
    .assert_eq(&program.get_block(BlockId(0)).to_string());

    prune_unneeded_stores(&mut program);

    // After
    expect![[r#"
        Block:
            Call id(1), args( Bool(false), )
            Return"#]]
    .assert_eq(&program.get_block(BlockId(0)).to_string());
}

#[test]
fn propagates_chained_stores() {
    let source_var = Variable::new_boolean(VariableId(0));
    let alias_var = Variable::new_boolean(VariableId(1));
    let mut program = Program::with_blocks(vec![(
        BlockId(0),
        Block(vec![
            Instruction::Store(Operand::Literal(Literal::Bool(true)), source_var),
            Instruction::Store(Operand::Variable(source_var), alias_var),
            Instruction::Call(
                CallableId(1),
                vec![Operand::Variable(alias_var)],
                None,
                None,
            ),
            Instruction::Return(None),
        ]),
    )]);

    // Before
    expect![[r#"
            Block:
                Variable(0, Boolean) = Store Bool(true)
                Variable(1, Boolean) = Store Variable(0, Boolean)
                Call id(1), args( Variable(1, Boolean), )
                Return"#]]
    .assert_eq(&program.get_block(BlockId(0)).to_string());

    prune_unneeded_stores(&mut program);

    // After
    expect![[r#"
        Block:
            Call id(1), args( Bool(true), )
            Return"#]]
    .assert_eq(&program.get_block(BlockId(0)).to_string());
}

#[test]
fn keeps_store_for_value_return_operand() {
    let stored_var = Variable::new_integer(VariableId(0));
    let mut program = Program::with_blocks(vec![
        (
            BlockId(0),
            Block(vec![
                Instruction::Store(Operand::Literal(Literal::Integer(5)), stored_var),
                Instruction::Jump(BlockId(1)),
            ]),
        ),
        (
            BlockId(1),
            Block(vec![Instruction::Return(Some(Operand::Variable(
                stored_var,
            )))]),
        ),
    ]);

    // Before
    expect![[r#"
        Block:
            Variable(0, Integer) = Store Integer(5)
            Jump(1)"#]]
    .assert_eq(&program.get_block(BlockId(0)).to_string());
    expect![[r#"
        Block:
            Return Variable(0, Integer)"#]]
    .assert_eq(&program.get_block(BlockId(1)).to_string());

    prune_unneeded_stores(&mut program);

    // After: the store that defines the returned value must survive, and the
    // return operand must still reference the defined variable.
    expect![[r#"
        Block:
            Variable(0, Integer) = Store Integer(5)
            Jump(1)"#]]
    .assert_eq(&program.get_block(BlockId(0)).to_string());
    expect![[r#"
        Block:
            Return Variable(0, Integer)"#]]
    .assert_eq(&program.get_block(BlockId(1)).to_string());
}

#[test]
fn alias_of_copied_variable_keeps_value_when_copy_is_assigned_again() {
    let source = Variable::new_integer(VariableId(0));
    let copy = Variable::new_integer(VariableId(1));
    let alias = Variable::new_integer(VariableId(2));
    let sum = Variable::new_integer(VariableId(3));
    let mut program = Program::with_blocks(vec![
        (
            BlockId(0),
            Block(vec![
                Instruction::Store(Operand::Literal(Literal::Integer(4)), source),
                Instruction::Jump(BlockId(1)),
            ]),
        ),
        (
            BlockId(1),
            Block(vec![
                Instruction::Store(Operand::Variable(source), copy),
                Instruction::Store(Operand::Variable(copy), alias),
                Instruction::Add(
                    Operand::Variable(source),
                    Operand::Literal(Literal::Integer(1)),
                    sum,
                ),
                Instruction::Store(Operand::Variable(sum), source),
                Instruction::Store(Operand::Variable(source), copy),
                Instruction::Call(
                    CallableId(1),
                    vec![Operand::Variable(alias), Operand::Variable(copy)],
                    None,
                    None,
                ),
                Instruction::Return(None),
            ]),
        ),
    ]);

    prune_unneeded_stores(&mut program);

    // The second copy must define a new variable, so that the alias still reads the first one.
    expect![[r#"
        Block:
            Variable(1, Integer) = Load Variable(0, Integer)
            Variable(3, Integer) = Add Variable(0, Integer), Integer(1)
            Variable(0, Integer) = Store Variable(3, Integer)
            Variable(4, Integer) = Load Variable(0, Integer)
            Call id(1), args( Variable(1, Integer), Variable(4, Integer), )
            Return"#]]
    .assert_eq(&program.get_block(BlockId(1)).to_string());
}
