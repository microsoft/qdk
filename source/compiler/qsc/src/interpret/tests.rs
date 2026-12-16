// Copyright (c) Microsoft Corporation.
// Licensed under the MIT License.

mod given_interpreter {
    use crate::interpret::{InterpretResult, Interpreter};
    use expect_test::Expect;
    use miette::Diagnostic;
    use qsc_data_structures::source::SourceMap;
    use qsc_data_structures::{language_features::LanguageFeatures, target::TargetCapabilityFlags};
    use qsc_eval::{output::CursorReceiver, val::Value};
    use qsc_passes::PackageType;
    use rustc_hash::FxHashMap;
    use std::{fmt::Write, io::Cursor, iter, rc::Rc, str::from_utf8};

    fn line(interpreter: &mut Interpreter, line: &str) -> (InterpretResult, String) {
        let mut cursor = Cursor::new(Vec::<u8>::new());
        let mut receiver = CursorReceiver::new(&mut cursor);
        (
            interpreter.eval_fragments(&mut receiver, line),
            receiver.dump(),
        )
    }

    fn run(interpreter: &mut Interpreter, expr: &str) -> (InterpretResult, String) {
        let mut cursor = Cursor::new(Vec::<u8>::new());
        let mut receiver = CursorReceiver::new(&mut cursor);
        let res = interpreter.run(
            &mut receiver,
            Some(expr),
            None,
            None,
            None,
            None,
            0,
            Default::default(),
        );
        (res, receiver.dump())
    }

    fn entry(interpreter: &mut Interpreter) -> (InterpretResult, String) {
        let mut cursor = Cursor::new(Vec::<u8>::new());
        let mut receiver = CursorReceiver::new(&mut cursor);
        (interpreter.eval_entry(&mut receiver), receiver.dump())
    }

    fn fragment(
        interpreter: &mut Interpreter,
        fragments: &str,
        package: crate::ast::Package,
    ) -> (InterpretResult, String) {
        let mut cursor = Cursor::new(Vec::<u8>::new());
        let mut receiver = CursorReceiver::new(&mut cursor);
        let result = interpreter.eval_ast_fragments(&mut receiver, fragments, package);
        (result, receiver.dump())
    }

    fn invoke(
        interpreter: &mut Interpreter,
        callable: &str,
        args: Value,
    ) -> (InterpretResult, String) {
        let mut cursor = Cursor::new(Vec::<u8>::new());
        let mut receiver = CursorReceiver::new(&mut cursor);
        let callable = match interpreter.eval_fragments(&mut receiver, callable) {
            Ok(val) => val,
            Err(e) => return (Err(e), receiver.dump()),
        };
        let result = interpreter.invoke(&mut receiver, callable, args);
        (result, receiver.dump())
    }

    mod without_sources {
        use std::rc::Rc;

        use expect_test::expect;
        use indoc::indoc;

        use crate::interpret::PackageGlobal;

        use super::*;

        mod without_stdlib {
            use qsc_data_structures::source::SourceMap;
            use qsc_passes::PackageType;

            use super::*;

            #[test]
            fn stdlib_members_should_be_unavailable() {
                let store = crate::PackageStore::new(crate::compile::core());
                let mut interpreter = Interpreter::new(
                    SourceMap::default(),
                    PackageType::Lib,
                    TargetCapabilityFlags::all(),
                    LanguageFeatures::default(),
                    store,
                    &[],
                    Default::default(),
                )
                .expect("interpreter should be created");

                let (result, output) = line(&mut interpreter, "Message(\"_\")");
                is_only_error(
                    &result,
                    &output,
                    &expect![[r#"
                        name error: `Message` not found
                           [line_0] [Message]
                    "#]],
                );
            }
        }

        #[test]
        fn stdlib_members_should_be_available() {
            let mut interpreter = get_interpreter();
            let (result, output) = line(&mut interpreter, "Message(\"_\")");
            is_unit_with_output(&result, &output, "_");
        }

        #[test]
        fn core_members_should_be_available() {
            let mut interpreter = get_interpreter();
            let (result, output) = line(&mut interpreter, "Length([1, 2, 3])");
            is_only_value(&result, &output, &Value::Int(3));
        }

        #[test]
        fn saved_generic_closure_preserves_body_only_type_context() {
            use qsc_eval::callable::TypeArgs;
            use qsc_fir::ty::{GenericArg, Prim, Ty};

            let mut interpreter = get_interpreter();
            let (result, _) = line(
                &mut interpreter,
                "function Bounce(read : Unit -> Int) : Int { read() }
                function Save<'T>(unused : 'T) : Unit -> Int {
                    let _ = Bounce(() -> 0);
                    () -> { let values : 'T[] = []; 42 }
                }
                Save(1)",
            );
            let Value::Closure(closure) = result.expect("factory should evaluate") else {
                panic!("expected closure");
            };
            assert!(closure.fixed_args.is_empty());
            let TypeArgs::Bound(binding) = &closure.type_args else {
                panic!("expected retained factory bindings");
            };
            assert_eq!(
                binding.args.as_ref(),
                &[GenericArg::Ty(Ty::Prim(Prim::Int))]
            );
            assert_ne!(binding.owner, closure.id);
            assert_eq!(
                closure.type_args.resolve_argument(
                    qsc_fir::ty::ParamId::from(0),
                    &mut qsc_eval::callable::TypeBudget::default(),
                ),
                Ok(GenericArg::Ty(Ty::Prim(Prim::Int))),
            );
        }

        #[test]
        fn nested_escaping_closure_retains_creator_type_context() {
            use qsc_eval::callable::TypeArgs;
            use qsc_fir::ty::{GenericArg, Prim, Ty};

            let mut interpreter = get_interpreter();
            let (result, _) = line(
                &mut interpreter,
                "function Save<'T>(unused : 'T) : Unit -> (Unit -> Int) {
                    () -> { () -> { let values : 'T[] = []; 42 } }
                }
                Save(true)()",
            );
            let Value::Closure(closure) = result.expect("nested factory should evaluate") else {
                panic!("expected closure");
            };
            let TypeArgs::Bound(binding) = &closure.type_args else {
                panic!("expected retained lexical bindings");
            };
            assert_eq!(
                binding.args.as_ref(),
                &[GenericArg::Ty(Ty::Prim(Prim::Bool))]
            );
            let mut out = Cursor::new(Vec::new());
            assert_eq!(
                interpreter
                    .invoke(
                        &mut CursorReceiver::new(&mut out),
                        Value::Closure(closure),
                        Value::unit(),
                    )
                    .expect("escaped closure should execute"),
                Value::Int(42),
            );
        }

        #[test]
        fn forwarding_generic_factory_preserves_scoped_templates() {
            use qsc_eval::callable::TypeArgs;
            use qsc_fir::ty::{GenericArg, ParamId, Prim, Ty};

            let mut interpreter = get_interpreter();
            let (result, _) = line(
                &mut interpreter,
                "function Save<'T>(unused : 'T) : Unit -> Int {
                    () -> { let values : 'T[] = []; 42 }
                }
                function Forward<'U>(value : 'U) : Unit -> Int { Save(value) }
                Forward(true)",
            );
            let Value::Closure(closure) = result.expect("forwarded factory should evaluate") else {
                panic!("expected closure");
            };
            let TypeArgs::Bound(binding) = &closure.type_args else {
                panic!("expected inner bindings");
            };
            let TypeArgs::Bound(parent) = &binding.context else {
                panic!("expected caller bindings");
            };
            assert_ne!(binding.owner, parent.owner);
            assert_eq!(
                binding.args.as_ref(),
                &[GenericArg::Ty(Ty::Param(ParamId::from(0)))],
            );
            assert_eq!(
                parent.args.as_ref(),
                &[GenericArg::Ty(Ty::Prim(Prim::Bool))]
            );
            assert_eq!(
                closure.type_args.resolve_argument(
                    ParamId::from(0),
                    &mut qsc_eval::callable::TypeBudget::default(),
                ),
                Ok(GenericArg::Ty(Ty::Prim(Prim::Bool))),
            );
        }

        #[test]
        fn type_growing_simulation_retains_linear_metadata() {
            use qsc_eval::callable::TypeArgs;
            use qsc_fir::ty::{GenericArg, ParamId, Prim, Ty};

            let mut interpreter = get_interpreter();
            let (result, _) = line(
                &mut interpreter,
                "function Grow<'T>(x : 'T, n : Int) : Unit -> Int {
                    if n == 0 {
                        () -> { let values : 'T[] = []; 30 }
                    } else {
                        Grow((x, x), n - 1)
                    }
                }
                Grow(1, 30)",
            );
            let Value::Closure(closure) = result.expect("finite recursion should simulate") else {
                panic!("expected closure");
            };
            let mut context = &closure.type_args;
            for _ in 0..30 {
                let TypeArgs::Bound(binding) = context else {
                    panic!("expected one compact binding per call");
                };
                assert_eq!(
                    binding.args.as_ref(),
                    &[GenericArg::Ty(Ty::Tuple(vec![
                        Ty::Param(ParamId::from(0)),
                        Ty::Param(ParamId::from(0)),
                    ]))],
                );
                context = &binding.context;
            }
            let TypeArgs::Bound(root) = context else {
                panic!("expected root instantiation");
            };
            assert_eq!(root.args.as_ref(), &[GenericArg::Ty(Ty::Prim(Prim::Int))]);
            assert_eq!(root.context, TypeArgs::Empty);
        }

        #[test]
        fn config_value_works() {
            let mut interpreter = get_interpreter_with_config(
                [
                    (Rc::from("int_config"), Value::Int(123)),
                    (Rc::from("bool_config"), Value::Bool(true)),
                    (
                        Rc::from("string_config"),
                        Value::String("value".to_string().into()),
                    ),
                    (Rc::from("double_config"), Value::Double(124.1)),
                ]
                .into_iter()
                .collect(),
            );

            // Integer config.
            let (result, output) =
                line(&mut interpreter, "Std.Core.ConfigValue(\"int_config\", 0)");
            is_only_value(&result, &output, &Value::Int(123));

            // Boolean config.
            let (result, output) = line(
                &mut interpreter,
                "Std.Core.ConfigValue(\"bool_config\", false)",
            );
            is_only_value(&result, &output, &Value::Bool(true));

            // String config.
            let (result, output) = line(
                &mut interpreter,
                "Std.Core.ConfigValue(\"string_config\", \"\")",
            );
            is_only_value(&result, &output, &Value::String("value".to_string().into()));

            // Double config.
            let (result, output) = line(
                &mut interpreter,
                "Std.Core.ConfigValue(\"double_config\", 0.0)",
            );
            is_only_value(&result, &output, &Value::Double(124.1));

            // Default value.
            let (result, output) = line(&mut interpreter, "Std.Core.ConfigValue(\"unknown\", 15)");
            is_only_value(&result, &output, &Value::Int(15));

            // ConfigValue can be used as an argument to another function.
            let (result, output) = line(
                &mut interpreter,
                "Std.Math.MaxI(1, Std.Core.ConfigValue(\"int_config\", 0))",
            );
            is_only_value(&result, &output, &Value::Int(123));
        }

        #[test]
        fn config_value_works_with_sources() {
            let source = indoc! { r#"
            namespace OptimizationConfig {
                function IsMinimizingQubits() : Bool {
                    Std.Core.ConfigValue("minimize_qubits", true)
                }
            }

            namespace Test {
                @EntryPoint()
                operation Main() : Bool {
                    OptimizationConfig.IsMinimizingQubits()
                }
            }
            "#};

            let sources =
                SourceMap::new([("test".into(), source.into())], Some("Test.Main()".into()));
            let (std_id, store) =
                crate::compile::package_store_with_stdlib(TargetCapabilityFlags::all());
            let mut interpreter = Interpreter::new(
                sources,
                PackageType::Exe,
                TargetCapabilityFlags::all(),
                LanguageFeatures::default(),
                store,
                &[(std_id, None)],
                [(Rc::from("minimize_qubits"), Value::Bool(false))]
                    .into_iter()
                    .collect(),
            )
            .expect("interpreter should be created");

            let (result, output) = entry(&mut interpreter);
            is_only_value(&result, &output, &Value::Bool(false));
        }

        #[test]
        #[allow(clippy::too_many_lines)]
        fn config_value_errors() {
            let mut interpreter = get_interpreter_with_config(
                [
                    (Rc::from("int_config"), Value::Int(123)),
                    (
                        Rc::from("result_config"),
                        Value::Result(qsc_eval::val::Result::Loss),
                    ),
                ]
                .into_iter()
                .collect(),
            );
            // Error when default type doesn't match stored config value.
            let (result, output) = line(
                &mut interpreter,
                "Std.Core.ConfigValue(\"int_config\", 20.0)",
            );
            is_only_error(
                &result,
                &output,
                &expect![[r#"
                    configuration value type does not match ConfigValue default value type
                       [line_0] [20.0]
                "#]],
            );

            // Error when key is not literal.
            let (result, output) = line(
                &mut interpreter,
                "Std.Core.ConfigValue(\"int_\" + \"config\", 20)",
            );
            is_only_error(
                &result,
                &output,
                &expect![[r#"
                    ConfigValue arguments must be literals
                       [line_1] ["int_" + "config"]
                "#]],
            );

            // Error when value is not literal.
            let (result, output) = line(
                &mut interpreter,
                "Std.Core.ConfigValue(\"int_config\", 10+10)",
            );
            is_only_error(
                &result,
                &output,
                &expect![[r#"
                    ConfigValue arguments must be literals
                       [line_2] [10+10]
                "#]],
            );

            // Error when value is a variable.
            let (result, output) = line(
                &mut interpreter,
                "let default=10; Std.Core.ConfigValue(\"int_config\", default)",
            );
            is_only_error(
                &result,
                &output,
                &expect![[r#"
                    ConfigValue arguments must be literals
                       [line_3] [default]
                "#]],
            );

            // Error when config contains value of unsupported type (same as default type).
            let (result, output) = line(
                &mut interpreter,
                "Std.Core.ConfigValue(\"result_config\", Zero)",
            );
            is_only_error(
                &result,
                &output,
                &expect![[r#"
                    unsupported configuration type
                       [line_4] [Zero]
                "#]],
            );

            // Error when config contains value of unsupported type (defferent than default type)
            let (result, output) = line(
                &mut interpreter,
                "Std.Core.ConfigValue(\"result_config\", 0.5)",
            );
            is_only_error(
                &result,
                &output,
                &expect![[r#"
                    unsupported configuration type
                       [line_5] [0.5]
                "#]],
            );

            // Error when config is missing and default type is unsupported.
            let (result, output) = line(
                &mut interpreter,
                "Std.Core.ConfigValue(\"bigint_config\", 10L)",
            );
            is_only_error(
                &result,
                &output,
                &expect![[r#"
                    unsupported configuration type
                       [line_6] [10L]
                "#]],
            );

            // Error when using ConfigValue not in a call.
            let (result, output) = line(
                &mut interpreter,
                "let f = Std.Core.ConfigValue; f(\"key\", 5)",
            );
            is_only_error(
                &result,
                &output,
                &expect![[r#"
                    ConfigValue must be called directly
                       [line_7] [Std.Core.ConfigValue]
                "#]],
            );
        }

        #[test]
        fn let_bindings_update_interpreter() {
            let mut interpreter = get_interpreter();
            line(&mut interpreter, "let y = 7;")
                .0
                .expect("line should succeed");
            let (result, output) = line(&mut interpreter, "y");
            is_only_value(&result, &output, &Value::Int(7));
        }

        #[test]
        fn let_bindings_can_be_shadowed() {
            let mut interpreter = get_interpreter();

            let (result, output) = line(&mut interpreter, "let y = 7;");
            is_only_value(&result, &output, &Value::unit());

            let (result, output) = line(&mut interpreter, "y");
            is_only_value(&result, &output, &Value::Int(7));

            let (result, output) = line(&mut interpreter, "let y = \"Hello\";");
            is_only_value(&result, &output, &Value::unit());

            let (result, output) = line(&mut interpreter, "y");
            is_only_value(&result, &output, &Value::String("Hello".to_string().into()));
        }

        #[test]
        fn invalid_statements_return_error() {
            let mut interpreter = get_interpreter();

            let (result, output) = line(&mut interpreter, "let y = 7");
            is_only_error(
                &result,
                &output,
                &expect![[r#"
                    syntax error: expected `;`, found EOF
                       [line_0] []
                "#]],
            );

            let (result, output) = line(&mut interpreter, "y");
            is_only_error(
                &result,
                &output,
                &expect![[r#"
                    name error: `y` not found
                       [line_1] [y]
                "#]],
            );
        }

        #[test]
        fn invalid_statements_and_unbound_vars_return_error_on_immutable_usage() {
            let mut interpreter = get_interpreter();

            let (result, output) = line(&mut interpreter, "let y = x;");
            is_only_error(
                &result,
                &output,
                &expect![[r#"
                    name error: `x` not found
                       [line_0] [x]
                    type error: insufficient type information to infer type
                       [line_0] [y]
                "#]],
            );

            let (result, output) = line(&mut interpreter, "y");
            is_only_error(
                &result,
                &output,
                &expect![[r#"
                    runtime error: name is not bound
                       [line_1] [y]
                "#]],
            );
        }

        #[test]
        fn invalid_statements_and_unbound_vars_return_error_on_mutable_update() {
            let mut interpreter = get_interpreter();

            let (result, output) = line(&mut interpreter, "mutable y = x;");
            is_only_error(
                &result,
                &output,
                &expect![[r#"
                    name error: `x` not found
                       [line_0] [x]
                    type error: insufficient type information to infer type
                       [line_0] [y]
                "#]],
            );

            let (result, output) = line(&mut interpreter, "y = 3");
            is_only_error(
                &result,
                &output,
                &expect![[r#"
                    cannot update immutable variable
                       [line_1] [y]
                "#]],
            );
        }

        #[test]
        fn runtime_fail_expr_and_unbound_vars_return_error_on_mutable_update() {
            let mut interpreter = get_interpreter();

            let (result, output) = line(&mut interpreter, "mutable y = 1 / 0;");
            is_only_error(
                &result,
                &output,
                &expect![[r#"
                    runtime error: division by zero
                      cannot divide by zero [line_0] [0]
                "#]],
            );

            let (result, output) = line(&mut interpreter, "y += 3");
            is_only_error(
                &result,
                &output,
                &expect![[r#"
                    runtime error: name is not bound
                       [line_1] [y]
                "#]],
            );
        }

        #[test]
        fn runtime_fail_expr_and_unbound_vars_return_error_on_mutable_array_index_update() {
            let mut interpreter = get_interpreter();

            let (result, output) = line(&mut interpreter, "mutable y = [1 / 0];");
            is_only_error(
                &result,
                &output,
                &expect![[r#"
                    runtime error: division by zero
                      cannot divide by zero [line_0] [0]
                "#]],
            );

            let (result, output) = line(&mut interpreter, "y[0] = 3");
            is_only_error(
                &result,
                &output,
                &expect![[r#"
                    runtime error: name is not bound
                       [line_1] [y]
                "#]],
            );
        }

        #[test]
        fn invalid_statements_and_unbound_vars_return_error_on_immutable_usage_with_rca() {
            let mut interpreter = get_interpreter_with_capabilities(TargetCapabilityFlags::empty());

            let (result, output) = line(&mut interpreter, "let y = x;");
            is_only_error(
                &result,
                &output,
                &expect![[r#"
                    name error: `x` not found
                       [line_0] [x]
                    type error: insufficient type information to infer type
                       [line_0] [y]
                "#]],
            );

            let (result, output) = line(&mut interpreter, "y");
            is_only_error(
                &result,
                &output,
                &expect![[r#"
                    runtime error: name is not bound
                       [line_1] [y]
                "#]],
            );
        }

        #[test]
        fn invalid_statements_and_unbound_vars_return_error_on_mutable_update_with_rca() {
            let mut interpreter = get_interpreter_with_capabilities(TargetCapabilityFlags::empty());

            let (result, output) = line(&mut interpreter, "mutable y = x;");
            is_only_error(
                &result,
                &output,
                &expect![[r#"
                    name error: `x` not found
                       [line_0] [x]
                    type error: insufficient type information to infer type
                       [line_0] [y]
                "#]],
            );

            let (result, output) = line(&mut interpreter, "y = 3");
            is_only_error(
                &result,
                &output,
                &expect![[r#"
                    cannot update immutable variable
                       [line_1] [y]
                "#]],
            );
        }

        #[test]
        fn failing_statements_return_early_error() {
            let mut interpreter = get_interpreter();
            let (result, output) = line(&mut interpreter, "let y = 7;y/0;y");
            is_only_error(
                &result,
                &output,
                &expect![[r#"
                    runtime error: division by zero
                      cannot divide by zero [line_0] [0]
                "#]],
            );
        }

        #[test]
        fn passes_are_run_on_incremental() {
            let mut interpreter = get_interpreter();
            let (result, output) = line(
                &mut interpreter,
                "within {Message(\"A\");} apply {Message(\"B\");}",
            );
            is_unit_with_output(&result, &output, "A\nB\nA");
        }

        #[test]
        fn declare_function() {
            let mut interpreter = get_interpreter();
            let (result, output) = line(&mut interpreter, "function Foo() : Int { 2 }");
            is_only_value(&result, &output, &Value::unit());
            let (result, output) = line(&mut interpreter, "Foo()");
            is_only_value(&result, &output, &Value::Int(2));
        }

        #[test]
        fn invalid_declare_function_and_unbound_call_return_error() {
            let mut interpreter = get_interpreter();
            let (result, output) = line(&mut interpreter, "function Foo() : Int { invalid }");
            is_only_error(
                &result,
                &output,
                &expect![[r#"
                    name error: `invalid` not found
                       [line_0] [invalid]
                "#]],
            );
            let (result, output) = line(&mut interpreter, "Foo()");
            is_only_error(
                &result,
                &output,
                &expect![[r#"
                    runtime error: name is not bound
                       [line_1] [Foo]
                "#]],
            );
        }

        #[test]
        fn declare_function_call_same_line() {
            let mut interpreter = get_interpreter();
            let (result, output) = line(&mut interpreter, "function Foo() : Int { 2 }; Foo()");
            is_only_value(&result, &output, &Value::Int(2));
        }

        #[test]
        fn let_binding_function_declaration_call_same_line() {
            let mut interpreter = get_interpreter();
            let (result, output) = line(
                &mut interpreter,
                "let x = 1; function Foo() : Int { 2 }; Foo() + 1",
            );
            is_only_value(&result, &output, &Value::Int(3));
        }

        #[test]
        fn nested_function() {
            let mut interpreter = get_interpreter();
            let (result, output) = line(
                &mut interpreter,
                "function Foo() : Int { function Bar() : Int { 1 }; Bar() + 1 }; Foo() + 1",
            );
            is_only_value(&result, &output, &Value::Int(3));
        }

        #[test]
        fn open_namespace() {
            let mut interpreter = get_interpreter();
            let (result, output) = line(&mut interpreter, "import Std.Diagnostics.*;");
            is_only_value(&result, &output, &Value::unit());
            let (result, output) = line(&mut interpreter, "DumpMachine()");
            is_unit_with_output(&result, &output, "STATE:\nNo qubits allocated");
        }

        #[test]
        fn open_namespace_call_same_line() {
            let mut interpreter = get_interpreter();
            let (result, output) = line(
                &mut interpreter,
                "open Microsoft.Quantum.Diagnostics; DumpMachine()",
            );
            is_unit_with_output(&result, &output, "STATE:\nNo qubits allocated");
        }

        #[test]
        fn declare_namespace_call() {
            let mut interpreter = get_interpreter();
            let (result, output) = line(
                &mut interpreter,
                "namespace Foo { function Bar() : Int { 5 } }",
            );
            is_only_value(&result, &output, &Value::unit());
            let (result, output) = line(&mut interpreter, "Foo.Bar()");
            is_only_value(&result, &output, &Value::Int(5));
        }

        #[test]
        fn declare_namespace_open_call() {
            let mut interpreter = get_interpreter();
            let (result, output) = line(
                &mut interpreter,
                "namespace Foo { function Bar() : Int { 5 } }",
            );
            is_only_value(&result, &output, &Value::unit());
            let (result, output) = line(&mut interpreter, "open Foo;");
            is_only_value(&result, &output, &Value::unit());
            let (result, output) = line(&mut interpreter, "Bar()");
            is_only_value(&result, &output, &Value::Int(5));
        }

        #[test]
        fn declare_namespace_open_call_same_line() {
            let mut interpreter = get_interpreter();
            let (result, output) = line(
                &mut interpreter,
                "namespace Foo { function Bar() : Int { 5 } } open Foo; Bar()",
            );
            is_only_value(&result, &output, &Value::Int(5));
        }

        #[test]
        fn mix_stmts_and_namespace_same_line() {
            let mut interpreter = get_interpreter();
            let (result, output) = line(
                &mut interpreter,
                "Message(\"before\"); namespace Foo { function Bar() : Int { 5 } } Message(\"after\")",
            );
            is_unit_with_output(&result, &output, "before\nafter");
        }

        #[test]
        fn assign_array_index_expr_eval_in_order() {
            let mut interpreter = get_interpreter();
            let (result, output) = line(
                &mut interpreter,
                "mutable arr = [[[0, 1], [2, 3]], [[4, 5], [6, 7]]];",
            );
            is_only_value(&result, &output, &Value::unit());
            let (result, output) = line(
                &mut interpreter,
                "arr[{ Message(\"First Index\"); 0 }][{ Message(\"Second Index\"); 1 }][{ Message(\"Third Index\"); 1 }] = 13;",
            );
            is_unit_with_output(&result, &output, "First Index\nSecond Index\nThird Index");
            let (result, output) = line(&mut interpreter, "arr");
            is_only_value(
                &result,
                &output,
                &Value::Array(Rc::new(vec![
                    Value::Array(Rc::new(vec![
                        Value::Array(Rc::new(vec![Value::Int(0), Value::Int(1)])),
                        Value::Array(Rc::new(vec![Value::Int(2), Value::Int(13)])),
                    ])),
                    Value::Array(Rc::new(vec![
                        Value::Array(Rc::new(vec![Value::Int(4), Value::Int(5)])),
                        Value::Array(Rc::new(vec![Value::Int(6), Value::Int(7)])),
                    ])),
                ])),
            );
        }

        #[test]
        fn global_qubits() {
            let mut interpreter = get_interpreter();
            let (result, output) = line(&mut interpreter, "import Std.Diagnostics.*;");
            is_only_value(&result, &output, &Value::unit());
            let (result, output) = line(&mut interpreter, "DumpMachine()");
            is_unit_with_output(&result, &output, "STATE:\nNo qubits allocated");
            let (result, output) = line(&mut interpreter, "use (q0, qs) = (Qubit(), Qubit[3]);");
            is_only_value(&result, &output, &Value::unit());
            let (result, output) = line(&mut interpreter, "DumpMachine()");
            is_unit_with_output(&result, &output, "STATE:\n|0000⟩: 1+0i");
            let (result, output) = line(&mut interpreter, "X(q0); X(qs[1]);");
            is_only_value(&result, &output, &Value::unit());
            let (result, output) = line(&mut interpreter, "DumpMachine()");
            is_unit_with_output(&result, &output, "STATE:\n|1010⟩: 1+0i");
        }

        #[test]
        fn ambiguous_type_error_in_top_level_stmts() {
            let mut interpreter = get_interpreter();
            let (result, output) = line(&mut interpreter, "let x = [];");
            is_only_error(
                &result,
                &output,
                &expect![[r#"
                    type error: insufficient type information to infer type
                       [line_0] [[]]
                "#]],
            );
            let (result, output) = line(&mut interpreter, "let x = []; let y = [0] + x;");
            is_only_value(&result, &output, &Value::unit());
            let (result, output) = line(&mut interpreter, "function Foo() : Unit { let x = []; }");
            is_only_error(
                &result,
                &output,
                &expect![[r#"
                    type error: insufficient type information to infer type
                       [line_2] [[]]
                "#]],
            );
        }

        #[test]
        fn resolved_type_persists_across_stmts() {
            let mut interpreter = get_interpreter();
            let (result, output) = line(&mut interpreter, "let x = []; let y = [0] + x;");
            is_only_value(&result, &output, &Value::unit());
            let (result, output) = line(&mut interpreter, "let z = [0.0] + x;");
            is_only_error(
                &result,
                &output,
                &expect![[r#"
                    type error: expected Double, found Int
                       [line_1] [x]
                "#]],
            );
        }

        #[test]
        fn incremental_lambas_work() {
            let mut interpreter = get_interpreter();
            let (result, output) = line(&mut interpreter, "let x = 1; let f = (y) -> x + y;");
            is_only_value(&result, &output, &Value::unit());
            let (result, output) = line(&mut interpreter, "f(1)");
            is_only_value(&result, &output, &Value::Int(2));
        }

        #[test]
        fn mutability_persists_across_stmts() {
            let mut interpreter = get_interpreter();
            let (result, output) = line(
                &mut interpreter,
                "mutable x : Int[] = []; let y : Int[] = [];",
            );
            is_only_value(&result, &output, &Value::unit());
            let (result, output) = line(&mut interpreter, "set x += [0];");
            is_only_value(&result, &output, &Value::unit());
            let (result, output) = line(&mut interpreter, "set y += [0];");
            is_only_error(
                &result,
                &output,
                &expect![[r#"
                    cannot update immutable variable
                       [line_2] [y]
                "#]],
            );
            let (result, output) = line(&mut interpreter, "let lam = () -> y + [0];");
            is_only_value(&result, &output, &Value::unit());
            let (result, output) = line(&mut interpreter, "let lam = () -> x + [0];");
            is_only_error(
                &result,
                &output,
                &expect![[r#"
                    lambdas cannot close over mutable variables
                       [line_4] [() -> x + [0]]
                "#]],
            );
        }

        #[test]
        fn runtime_error_across_lines() {
            let mut interpreter = get_interpreter();
            let (result, output) = line(
                &mut interpreter,
                "operation Main() : Unit { Microsoft.Quantum.Random.DrawRandomInt(2,1); }",
            );
            is_only_value(&result, &output, &Value::unit());
            let (result, output) = line(&mut interpreter, "Main()");
            is_only_error(
                &result,
                &output,
                &expect![[r#"
                    runtime error: empty range
                      the range cannot be empty [line_0] [(2,1)]
                "#]],
            );
        }

        #[test]
        fn compiler_error_across_lines() {
            let mut interpreter = get_interpreter();
            let (result, output) = line(
                &mut interpreter,
                "namespace Other { operation DumpMachine() : Unit { } }",
            );
            is_only_value(&result, &output, &Value::unit());
            let (result, output) = line(&mut interpreter, "open Other;");
            is_only_value(&result, &output, &Value::unit());
            let (result, output) = line(&mut interpreter, "import Std.Diagnostics.*;");
            is_only_value(&result, &output, &Value::unit());
            let (result, output) = line(&mut interpreter, "DumpMachine();");
            is_only_error(
                &result,
                &output,
                &expect![[r#"
                    name error: `DumpMachine` could refer to the item in `Other` or `Std.Diagnostics`
                      ambiguous name [line_3] [DumpMachine]
                      found in this namespace [line_1] [Other]
                      and also in this namespace [line_2] [Std.Diagnostics]
                "#]],
            );
        }

        #[test]
        fn runtime_error_from_stdlib() {
            let mut interpreter = get_interpreter();
            let (result, output) = line(&mut interpreter, "use q = Qubit(); CNOT(q,q)");
            is_only_error(
                &result,
                &output,
                &expect![[r#"
                    runtime error: qubits in invocation are not unique
                       [qsharp-library-source:Std/Intrinsic.qs] [(control, target)]
                "#]],
            );
        }

        #[test]
        fn items_usable_before_definition() {
            let mut interpreter = get_interpreter();
            let (result, output) = line(
                &mut interpreter,
                indoc! {r#"
                    function A() : Unit {
                        B();
                    }
                    function B() : Unit {}
                    A()
                "#},
            );
            is_only_value(&result, &output, &Value::unit());
        }

        #[test]
        fn items_usable_before_definition_top_level() {
            let mut interpreter = get_interpreter();
            let (result, output) = line(
                &mut interpreter,
                indoc! {r#"
                    B();
                    function B() : Unit {}
                "#},
            );
            is_only_value(&result, &output, &Value::unit());
        }

        #[test]
        fn interpreter_without_sources_has_no_items() {
            let interpreter = get_interpreter();
            let items = interpreter.source_globals();
            assert!(items.is_empty());
        }

        #[test]
        fn fragment_without_items_has_no_items() {
            let mut interpreter = get_interpreter();
            let (result, output) = line(&mut interpreter, "()");
            is_only_value(&result, &output, &Value::unit());
            let items = interpreter.user_globals();
            assert!(items.is_empty());
        }

        #[test]
        fn fragment_defining_items_has_items() {
            let mut interpreter = get_interpreter();
            let (result, output) = line(
                &mut interpreter,
                indoc! {r#"
                    function Foo() : Int { 2 }
                    function Bar() : Int { 3 }
                "#},
            );
            is_only_value(&result, &output, &Value::unit());
            let items = interpreter.user_globals();
            assert_eq!(items.len(), 2);
            // No namespace for top-level items
            assert_eq!(items[0].namespace, [] as [std::rc::Rc<str>; 0]);
            expect![[r#"
                "Foo"
            "#]]
            .assert_debug_eq(&items[0].name);
            // No namespace for top-level items
            assert_eq!(items[1].namespace, [] as [std::rc::Rc<str>; 0]);
            expect![[r#"
                "Bar"
            "#]]
            .assert_debug_eq(&items[1].name);
        }

        #[test]
        fn fragment_defining_items_with_namespace_has_items() {
            let mut interpreter = get_interpreter();
            let (result, output) = line(
                &mut interpreter,
                indoc! {r#"
                    namespace Foo {
                        function Bar() : Int { 3 }
                    }
                "#},
            );
            is_only_value(&result, &output, &Value::unit());
            let items = interpreter.user_globals();
            assert_eq!(items.len(), 1);
            expect![[r#"
                [
                    "Foo",
                ]
            "#]]
            .assert_debug_eq(&items[0].namespace);
            expect![[r#"
                "Bar"
            "#]]
            .assert_debug_eq(&items[0].name);
        }

        #[test]
        fn fragments_defining_items_add_to_existing_items() {
            let mut interpreter = get_interpreter();
            let (result, output) = line(
                &mut interpreter,
                indoc! {r#"
                    function Foo() : Int { 2 }
                    function Bar() : Int { 3 }
                "#},
            );
            is_only_value(&result, &output, &Value::unit());
            let items = interpreter.user_globals();
            assert_eq!(items.len(), 2);
            let (result, output) = line(
                &mut interpreter,
                indoc! {r#"
                    function Baz() : Int { 4 }
                    function Qux() : Int { 5 }
                "#},
            );
            is_only_value(&result, &output, &Value::unit());
            let items = interpreter.user_globals();
            assert_eq!(items.len(), 4);
            // No namespace for top-level items
            assert_eq!(items[0].namespace, [] as [std::rc::Rc<str>; 0]);
            expect![[r#"
                "Foo"
            "#]]
            .assert_debug_eq(&items[0].name);
            // No namespace for top-level items
            assert_eq!(items[1].namespace, [] as [std::rc::Rc<str>; 0]);
            expect![[r#"
                "Bar"
            "#]]
            .assert_debug_eq(&items[1].name);
            // No namespace for top-level items
            assert_eq!(items[2].namespace, [] as [std::rc::Rc<str>; 0]);
            expect![[r#"
                "Baz"
            "#]]
            .assert_debug_eq(&items[2].name);
            // No namespace for top-level items
            assert_eq!(items[3].namespace, [] as [std::rc::Rc<str>; 0]);
            expect![[r#"
                "Qux"
            "#]]
            .assert_debug_eq(&items[3].name);
        }

        #[test]
        fn invoke_callable_without_args_succeeds() {
            let mut interpreter = get_interpreter();
            let (result, output) = invoke(
                &mut interpreter,
                "Std.Diagnostics.DumpMachine",
                Value::unit(),
            );
            is_unit_with_output(&result, &output, "STATE:\nNo qubits allocated");
        }

        #[test]
        fn invoke_callable_with_args_succeeds() {
            let mut interpreter = get_interpreter();
            let (result, output) = invoke(
                &mut interpreter,
                "Message",
                Value::String("Hello, World!".to_string().into()),
            );
            is_unit_with_output(&result, &output, "Hello, World!");
        }

        #[test]
        fn invoke_lambda_with_capture_succeeds() {
            let mut interpreter = get_interpreter();
            let (result, output) = line(&mut interpreter, "let x = 1; let f = y -> x + y;");
            is_only_value(&result, &output, &Value::unit());
            let (result, output) = invoke(&mut interpreter, "f", Value::Int(2));
            is_only_value(&result, &output, &Value::Int(3));
        }

        #[test]
        fn invoke_lambda_with_capture_in_callable_expr_succeeds() {
            let mut interpreter = get_interpreter();
            let (result, output) = invoke(
                &mut interpreter,
                "{let x = 1; let f = y -> x + y; f}",
                Value::Int(2),
            );
            is_only_value(&result, &output, &Value::Int(3));
        }

        #[test]
        fn callables_failing_profile_validation_are_not_registered() {
            let mut interpreter =
                get_interpreter_with_capabilities(TargetCapabilityFlags::Adaptive);
            let (result, output) = line(
                &mut interpreter,
                indoc! {r#"
                    operation Foo() : Int { use q = Qubit(); mutable x = 1; if MResetZ(q) == One { set x = 2; } x }
                "#},
            );
            is_only_error(
                &result,
                &output,
                &expect![[r#"
                cannot use a dynamic integer value
                   [line_0] [set x = 2]
                cannot use a dynamic integer value
                   [line_0] [x]
            "#]],
            );
            // do something innocuous
            let (result, output) = line(&mut interpreter, indoc! {r#"Foo()"#});
            // since the callable wasn't registered, this will return an unbound name error.
            is_only_error(
                &result,
                &output,
                &expect![[r#"
                runtime error: name is not bound
                   [line_1] [Foo]
            "#]],
            );
        }

        #[test]
        fn callables_failing_profile_validation_also_fail_qir_generation() {
            let mut interpreter =
                get_interpreter_with_capabilities(TargetCapabilityFlags::Adaptive);
            let (result, output) = line(
                &mut interpreter,
                indoc! {r#"
                    operation Foo() : Int { use q = Qubit(); mutable x = 1; if MResetZ(q) == One { set x = 2; } x }
                "#},
            );
            is_only_error(
                &result,
                &output,
                &expect![[r#"
                cannot use a dynamic integer value
                   [line_0] [set x = 2]
                cannot use a dynamic integer value
                   [line_0] [x]
            "#]],
            );
            let res = interpreter.qirgen("{Foo();}").map(|result| result.qir);
            expect![[r#"
                Err(
                    [
                        PartialEvaluation(
                            WithSource {
                                sources: [
                                    Source {
                                        name: "<entry>",
                                        contents: "{Foo();}",
                                        offset: 97,
                                    },
                                ],
                                error: EvaluationFailed(
                                    "name is not bound",
                                    PackageSpan {
                                        package: PackageId(
                                            3,
                                        ),
                                        span: Span {
                                            lo: 98,
                                            hi: 101,
                                        },
                                    },
                                ),
                            },
                        ),
                    ],
                )
            "#]]
            .assert_debug_eq(&res);
        }

        #[test]
        fn once_rca_validation_fails_following_calls_do_not_fail() {
            let mut interpreter =
                get_interpreter_with_capabilities(TargetCapabilityFlags::Adaptive);
            let (result, output) = line(
                &mut interpreter,
                indoc! {r#"
                    operation Foo() : Int { use q = Qubit(); mutable x = 1; if MResetZ(q) == One { set x = 2; } x }
                "#},
            );
            is_only_error(
                &result,
                &output,
                &expect![[r#"
                cannot use a dynamic integer value
                   [line_0] [set x = 2]
                cannot use a dynamic integer value
                   [line_0] [x]
            "#]],
            );
            // do something innocuous
            let (result, output) = line(
                &mut interpreter,
                indoc! {r#"
                    let y = 7;
                "#},
            );
            is_only_value(&result, &output, &Value::unit());
        }

        #[test]
        fn export_and_namespaces_round_trip_and_survive_revert() {
            // The lowerer no longer emits namespace or export items into FIR, so
            // an incremental compile tracks fewer item ids. Declaring an export
            // and multiple namespaces across fragments must still round-trip,
            // and reverting a later increment must leave the earlier
            // declarations intact and callable.
            let mut interpreter =
                get_interpreter_with_capabilities(TargetCapabilityFlags::Adaptive);

            // Fragment 0: a namespace that exports one of its callables.
            let (result, output) = line(
                &mut interpreter,
                "namespace Foo { function Bar() : Int { 5 } export Bar; }",
            );
            is_only_value(&result, &output, &Value::unit());

            // Fragment 1: a second namespace that calls into the first.
            let (result, output) = line(
                &mut interpreter,
                "namespace Baz { function Qux() : Int { Foo.Bar() + 1 } }",
            );
            is_only_value(&result, &output, &Value::unit());

            // Both namespaces and the exported name resolve.
            let (result, output) = line(&mut interpreter, "Foo.Bar()");
            is_only_value(&result, &output, &Value::Int(5));
            let (result, output) = line(&mut interpreter, "Baz.Qux()");
            is_only_value(&result, &output, &Value::Int(6));

            // Fragment that fails profile validation, forcing the FIR increment
            // to be reverted.
            let (result, output) = line(
                &mut interpreter,
                "operation Dyn() : Int { use q = Qubit(); mutable x = 1; if MResetZ(q) == One { set x = 2; } x }",
            );
            is_only_error(
                &result,
                &output,
                &expect![[r#"
                    cannot use a dynamic integer value
                       [line_4] [set x = 2]
                    cannot use a dynamic integer value
                       [line_4] [x]
                "#]],
            );

            // After the revert, the earlier namespace/export declarations remain
            // consistent and callable.
            let (result, output) = line(&mut interpreter, "Foo.Bar()");
            is_only_value(&result, &output, &Value::Int(5));
            let (result, output) = line(&mut interpreter, "Baz.Qux()");
            is_only_value(&result, &output, &Value::Int(6));
        }

        #[test]
        fn namespace_usable_before_definition() {
            let mut interpreter = get_interpreter();
            let (result, output) = line(
                &mut interpreter,
                indoc! {r#"
                    A.B();
                    namespace A {
                        function B() : Unit {}
                    }
                "#},
            );
            is_only_value(&result, &output, &Value::unit());
        }

        #[test]
        fn mutually_recursive_namespaces_work() {
            let mut interpreter = get_interpreter();
            let (result, output) = line(
                &mut interpreter,
                indoc! {r#"
                    A.B();
                    namespace A {
                        open C;
                        function B() : Unit {
                            D();
                        }
                        function E() : Unit {}
                    }
                    namespace C {
                        open A;
                        function D() : Unit {
                            E();
                        }
                    }
                "#},
            );
            is_only_value(&result, &output, &Value::unit());
        }

        #[test]
        fn local_var_valid_after_item_definition() {
            let mut interpreter = get_interpreter_with_capabilities(TargetCapabilityFlags::empty());
            let (result, output) = line(&mut interpreter, "let a = 1;");
            is_only_value(&result, &output, &Value::unit());
            let (result, output) = line(&mut interpreter, "a");
            is_only_value(&result, &output, &Value::Int(1));
            let (result, output) = line(
                &mut interpreter,
                "function B() : Int { let inner_b = 3; inner_b }",
            );
            is_only_value(&result, &output, &Value::unit());
            let (result, output) = line(&mut interpreter, "B()");
            is_only_value(&result, &output, &Value::Int(3));
            let (result, output) = line(&mut interpreter, "let b = 2;");
            is_only_value(&result, &output, &Value::unit());
            let (result, output) = line(&mut interpreter, "b");
            is_only_value(&result, &output, &Value::Int(2));
            let (result, output) = line(&mut interpreter, "a");
            is_only_value(&result, &output, &Value::Int(1));
            let (result, output) = line(&mut interpreter, "B()");
            is_only_value(&result, &output, &Value::Int(3));
        }

        #[test]
        fn base_qirgen() {
            let mut interpreter = get_interpreter_with_capabilities(TargetCapabilityFlags::empty());
            let (result, output) = line(
                &mut interpreter,
                indoc! {"operation Foo() : Result { use q = Qubit(); let r = M(q); Reset(q); return r; } "},
            );
            is_only_value(&result, &output, &Value::unit());
            let res = interpreter
                .qirgen("Foo()")
                .map(|result| result.qir)
                .expect("expected success");
            expect![[r#"
                %Result = type opaque
                %Qubit = type opaque

                @0 = internal constant [4 x i8] c"0_r\00"

                define i64 @ENTRYPOINT__main() #0 {
                block_0:
                  call void @__quantum__rt__initialize(i8* null)
                  call void @__quantum__qis__m__body(%Qubit* inttoptr (i64 0 to %Qubit*), %Result* inttoptr (i64 0 to %Result*))
                  call void @__quantum__rt__result_record_output(%Result* inttoptr (i64 0 to %Result*), i8* getelementptr inbounds ([4 x i8], [4 x i8]* @0, i64 0, i64 0))
                  ret i64 0
                }

                declare void @__quantum__rt__initialize(i8*)

                declare void @__quantum__qis__m__body(%Qubit*, %Result*) #1

                declare void @__quantum__rt__result_record_output(%Result*, i8*)

                attributes #0 = { "entry_point" "output_labeling_schema" "qir_profiles"="base_profile" "required_num_qubits"="1" "required_num_results"="1" }
                attributes #1 = { "irreversible" }

                ; module flags

                !llvm.module.flags = !{!0, !1, !2, !3}

                !0 = !{i32 1, !"qir_major_version", i32 1}
                !1 = !{i32 7, !"qir_minor_version", i32 0}
                !2 = !{i32 1, !"dynamic_qubit_management", i1 false}
                !3 = !{i32 1, !"dynamic_result_management", i1 false}
            "#]].assert_eq(&res);
        }

        fn assert_qir_has_three_h_gates(qir: &str) {
            assert!(
                qir.contains("define i64 @ENTRYPOINT__main()"),
                "expected entry point in generated QIR, got:\n{qir}"
            );
            assert!(
                qir.contains(r#""required_num_qubits"="3""#),
                "expected three qubits in generated QIR, got:\n{qir}"
            );
            assert_eq!(
                qir.matches("call void @__quantum__qis__h__body").count(),
                3,
                "expected three H applications in generated QIR, got:\n{qir}"
            );
        }

        fn user_global(interpreter: &Interpreter, name: &str) -> Value {
            interpreter
                .user_globals()
                .into_iter()
                .find_map(
                    |PackageGlobal {
                         name: global_name,
                         value,
                         ..
                     }| { (global_name.as_ref() == name).then_some(value) },
                )
                .unwrap_or_else(|| panic!("{name} should be present in user globals"))
        }

        #[test]
        fn qirgen_does_not_corrupt_later_interpreter_eval_or_recompilation() {
            let mut interpreter = get_interpreter_with_capabilities(TargetCapabilityFlags::empty());
            let (result, output) = line(
                &mut interpreter,
                indoc! {"operation Foo() : Result { use q = Qubit(); let r = M(q); Reset(q); return r; } "},
            );
            is_only_value(&result, &output, &Value::unit());

            interpreter
                .qirgen("Foo()")
                .map(|result| result.qir)
                .expect("expected success");

            let (result, output) = line(&mut interpreter, "Foo()");
            is_only_value(
                &result,
                &output,
                &Value::Result(qsc_eval::val::Result::Val(false)),
            );

            let (result, output) = line(&mut interpreter, "operation Bar() : Result { Foo() }");
            is_only_value(&result, &output, &Value::unit());
            let (result, output) = line(&mut interpreter, "Bar()");
            is_only_value(
                &result,
                &output,
                &Value::Result(qsc_eval::val::Result::Val(false)),
            );
        }

        #[test]
        fn ordinary_restricted_entry_failure_reverts_increment() {
            let mut interpreter = get_interpreter_with_capabilities(
                qsc_data_structures::target::Profile::AdaptiveRI.into(),
            );
            let (result, output) = line(&mut interpreter, "function Prior() : Int { 7 }");
            is_only_value(&result, &output, &Value::unit());

            let errors = interpreter
                .compile_entry_expr(indoc! {r#"
                    {
                        operation Rejected() : Int {
                            use q = Qubit();
                            H(q);
                            if MResetZ(q) == One {
                                return 1;
                            }
                            return 2;
                        }
                        Rejected()
                    }
                "#})
                .expect_err("ordinary restricted entry should fail raw-FIR capability validation");
            assert!(
                errors
                    .iter()
                    .all(|error| matches!(error, crate::interpret::Error::Pass(_))),
                "expected capability-check pass errors, got {errors:?}"
            );
            assert!(
                errors
                    .iter()
                    .any(|error| format!("{error:?}").contains("ReturnWithinDynamicScope")),
                "expected a return-within-dynamic-scope diagnostic, got {errors:?}"
            );

            let (result, output) = line(&mut interpreter, "Prior()");
            is_only_value(&result, &output, &Value::Int(7));

            let (result, output) = line(&mut interpreter, "Rejected()");
            is_only_error(
                &result,
                &output,
                &expect![[r#"
                    name error: `Rejected` not found
                       [line_2] [Rejected]
                "#]],
            );
        }

        #[test]
        fn runtime_callable_arrow_preserves_public_signature() {
            let mut interpreter = get_interpreter_with_capabilities(TargetCapabilityFlags::empty());
            let (result, output) = line(
                &mut interpreter,
                r#"
                    operation Strong(q : Qubit) : Unit is Adj + Ctl { X(q); }
                    function Save(n : Int) : Qubit => Unit is Adj + Ctl {
                        q => { for _ in 1..n { Strong(q); } }
                    }
                    operation ReadAdjoint(op : Qubit => Unit is Adj) : Unit {
                        use q = Qubit(); Adjoint op(q); Reset(q);
                    }
                "#,
            );
            is_only_value(&result, &output, &Value::unit());
            for (expression, expected) in [
                ("Strong", "(Qubit => Unit is Adj + Ctl)"),
                ("Adjoint Strong", "(Qubit => Unit is Adj + Ctl)"),
                (
                    "Controlled Strong",
                    "((Qubit[], Qubit) => Unit is Adj + Ctl)",
                ),
                (
                    "Controlled Controlled (Save(2))",
                    "((Qubit[], (Qubit[], Qubit)) => Unit is Adj + Ctl)",
                ),
                ("Save(2)", "(Qubit => Unit is Adj + Ctl)"),
                ("Strong", "(Qubit => Unit is Adj + Ctl)"),
            ] {
                let (value, _) = line(&mut interpreter, expression);
                let arrow = interpreter
                    .callable_arrow(&value.expect("runtime callable"))
                    .expect("checked callable types")
                    .expect("callable metadata");
                assert_eq!(arrow.to_string(), expected, "{expression}");
            }
            let (value, _) = line(&mut interpreter, "ReadAdjoint");
            let arrow = interpreter
                .callable_arrow(&value.expect("reader"))
                .expect("checked reader types")
                .expect("reader metadata");
            let qsc_hir::ty::Ty::Arrow(input) = arrow.input.into_inner() else {
                panic!("reader input should remain an arrow");
            };
            assert_eq!(
                input.functors.borrow().expect_value("declared bound"),
                qsc_hir::ty::FunctorSetValue::Adj,
            );
        }

        #[test]
        fn qirgen_twice_on_shared_interpreter_store_is_byte_identical() {
            // The FIR transform pipeline mutates every reachable package in
            // place, including std, so codegen must run on a throwaway clone of
            // the interpreter's long-lived `fir_store`. This entry point calls
            // the std operation `ApplyToEach` cross-package, so the first
            // `qirgen` destructively transforms std in its clone. If a future
            // change ran the pipeline on the shared store instead, the second
            // `qirgen` would see an already-transformed std and diverge or
            // panic. Two identical calls must produce identical QIR.
            let mut interpreter = get_interpreter_with_capabilities(TargetCapabilityFlags::empty());
            let (result, output) = line(
                &mut interpreter,
                indoc! {"
                    operation Foo() : Result {
                        use qs = Qubit[3];
                        Std.Canon.ApplyToEach(H, qs);
                        let r = M(qs[0]);
                        for q in qs {
                            Reset(q);
                        }
                        return r;
                    }
                "},
            );
            is_only_value(&result, &output, &Value::unit());

            let first = interpreter
                .qirgen("Foo()")
                .map(|result| result.qir)
                .expect("first qirgen should succeed");
            let second = interpreter
                .qirgen("Foo()")
                .map(|result| result.qir)
                .expect("second qirgen should succeed");
            assert_eq!(
                first, second,
                "two qirgen calls on the same interpreter must produce byte-identical \
                 QIR; divergence means the FIR transform pipeline corrupted the shared \
                 (non-disposable) store on the first call"
            );
        }

        #[test]
        fn qirgen_from_callable_user_global_succeeds_after_fresh_lowering() {
            let mut interpreter = get_interpreter_with_capabilities(TargetCapabilityFlags::empty());
            let (result, output) = line(
                &mut interpreter,
                indoc! {"operation Foo() : Result { use q = Qubit(); let r = M(q); Reset(q); return r; } "},
            );
            is_only_value(&result, &output, &Value::unit());

            let callable = user_global(&interpreter, "Foo");

            let res = interpreter
                .qirgen_from_callable(&callable, Value::unit())
                .map(|result| result.qir)
                .expect("expected success");

            expect![[r#"
                %Result = type opaque
                %Qubit = type opaque

                @0 = internal constant [4 x i8] c"0_r\00"

                define i64 @ENTRYPOINT__main() #0 {
                block_0:
                  call void @__quantum__rt__initialize(i8* null)
                  call void @__quantum__qis__m__body(%Qubit* inttoptr (i64 0 to %Qubit*), %Result* inttoptr (i64 0 to %Result*))
                  call void @__quantum__rt__result_record_output(%Result* inttoptr (i64 0 to %Result*), i8* getelementptr inbounds ([4 x i8], [4 x i8]* @0, i64 0, i64 0))
                  ret i64 0
                }

                declare void @__quantum__rt__initialize(i8*)

                declare void @__quantum__qis__m__body(%Qubit*, %Result*) #1

                declare void @__quantum__rt__result_record_output(%Result*, i8*)

                attributes #0 = { "entry_point" "output_labeling_schema" "qir_profiles"="base_profile" "required_num_qubits"="1" "required_num_results"="1" }
                attributes #1 = { "irreversible" }

                ; module flags

                !llvm.module.flags = !{!0, !1, !2, !3}

                !0 = !{i32 1, !"qir_major_version", i32 1}
                !1 = !{i32 7, !"qir_minor_version", i32 0}
                !2 = !{i32 1, !"dynamic_qubit_management", i1 false}
                !3 = !{i32 1, !"dynamic_result_management", i1 false}
            "#]]
            .assert_eq(&res);
        }

        #[test]
        fn qirgen_from_callable_with_global_callable_arg_succeeds() {
            let mut interpreter = get_interpreter_with_capabilities(TargetCapabilityFlags::empty());
            let (result, output) = line(
                &mut interpreter,
                indoc! {r#"
                    open Std.Canon;

                    operation InvokeWithQubits(nQubits : Int, f : Qubit[] => Unit) : Unit {
                        use qs = Qubit[nQubits];
                        f(qs);
                    }

                    operation AllH(qs : Qubit[]) : Unit {
                        struct Point3d { X : Double, Y : Double, Z : Double }

                        let point = new Point3d { X = 1.0, Y = 2.0, Z = 3.0 };
                        let point2 = new Point3d { ...point, Z = 4.0 };
                        let should_apply = point2.X == 1.0;
                        if should_apply {
                            ApplyToEach(H, qs);
                        }
                    }

                    operation UnusedIntOutput() : Int {
                        1
                    }
                "#},
            );
            is_only_value(&result, &output, &Value::unit());

            let invoke_with_qubits = user_global(&interpreter, "InvokeWithQubits");
            let all_h = user_global(&interpreter, "AllH");

            let qir = interpreter
                .qirgen_from_callable(
                    &invoke_with_qubits,
                    Value::tuple(vec![Value::Int(3), all_h].into(), None),
                )
                .map(|result| result.qir)
                .expect("expected success");

            assert_qir_has_three_h_gates(&qir);
        }

        #[test]
        fn qirgen_from_callable_with_closure_arg_succeeds() {
            let mut interpreter = get_interpreter_with_capabilities(TargetCapabilityFlags::empty());
            let (result, output) = line(
                &mut interpreter,
                indoc! {r#"
                    open Std.Canon;

                    operation InvokeWithQubits(nQubits : Int, f : Qubit[] => Unit) : Unit {
                        use qs = Qubit[nQubits];
                        f(qs);
                    }
                "#},
            );
            is_only_value(&result, &output, &Value::unit());

            let invoke_with_qubits = user_global(&interpreter, "InvokeWithQubits");

            let (closure_result, closure_output) = line(&mut interpreter, "ApplyToEach(H, _)");
            assert!(
                closure_output.is_empty(),
                "unexpected output while creating closure: {closure_output}"
            );
            let apply_h = closure_result.expect("expected closure value");

            let qir = interpreter
                .qirgen_from_callable(
                    &invoke_with_qubits,
                    Value::tuple(vec![Value::Int(3), apply_h].into(), None),
                )
                .map(|result| result.qir)
                .expect("expected success");

            assert_qir_has_three_h_gates(&qir);
        }

        #[test]
        fn qirgen_from_callable_with_nested_closure_arg_generates_inner_effect() {
            let mut interpreter = get_interpreter_with_capabilities(TargetCapabilityFlags::empty());
            let (result, output) = line(
                &mut interpreter,
                indoc! {r#"
                    operation InvokeOne(op : Qubit => Unit) : Unit {
                        use q = Qubit();
                        op(q);
                    }

                    function MakeRz(theta : Double) : Qubit => Unit {
                        Rz(theta, _)
                    }

                    function MakeOuter(inner : Qubit => Unit) : Qubit => Unit {
                        inner(_)
                    }
                "#},
            );
            is_only_value(&result, &output, &Value::unit());

            let invoke_one = user_global(&interpreter, "InvokeOne");

            let (closure_result, closure_output) = line(
                &mut interpreter,
                "let inner = MakeRz(4.0); MakeOuter(inner)",
            );
            assert!(
                closure_output.is_empty(),
                "unexpected output while creating nested closure: {closure_output}"
            );
            let outer = closure_result.expect("expected nested closure value");

            let qir = interpreter
                .qirgen_from_callable(&invoke_one, outer)
                .map(|result| result.qir)
                .expect("expected success");

            assert_eq!(
                qir.matches("call void @__quantum__qis__rz__body(double 4.0,")
                    .count(),
                1,
                "expected one inner captured rotation in QIR:\n{qir}"
            );
        }

        #[test]
        fn qirgen_from_callable_with_arrow_input_reports_runtime_capability_errors() {
            let mut interpreter = get_interpreter_with_capabilities(
                TargetCapabilityFlags::Adaptive | TargetCapabilityFlags::IntegerComputations,
            );
            let (result, output) = line(
                &mut interpreter,
                indoc! {r#"
                    import Std.Convert.*;

                    operation InvokeWithMeasuredInt(f : (Int, Qubit) => Unit) : Unit {
                        use q = Qubit();
                        let i = if MResetZ(q) == One { 1 } else { 0 };
                        f(i, q);
                    }

                    operation RotateByInt(i : Int, q : Qubit) : Unit {
                        Rx(IntAsDouble(i), q);
                    }
                "#},
            );
            is_only_value(&result, &output, &Value::unit());

            let invoke_with_measured_int = user_global(&interpreter, "InvokeWithMeasuredInt");
            let rotate_by_int = user_global(&interpreter, "RotateByInt");

            let errors = interpreter
                .qirgen_from_callable(&invoke_with_measured_int, rotate_by_int)
                .map(|result| result.qir)
                .expect_err("expected runtime capability error");

            assert!(
                errors
                    .iter()
                    .all(|error| matches!(error, crate::interpret::Error::Pass(_))),
                "expected capability-check pass errors, got {errors:?}"
            );
            assert!(
                errors
                    .iter()
                    .any(|error| format!("{error:?}").contains("UseOfDynamicDouble")),
                "expected a dynamic double capability diagnostic, got {errors:?}"
            );
        }

        #[test]
        fn qirgen_from_callable_chosen_by_dynamic_if_expr_succeeds_when_unused_after_fir_transforms()
         {
            let mut interpreter = get_interpreter_with_capabilities(
                TargetCapabilityFlags::Adaptive | TargetCapabilityFlags::IntegerComputations,
            );
            let (result, output) = line(
                &mut interpreter,
                indoc! {r#"
                    operation Main() : Result {
                        use (q, c) = (Qubit(), Qubit());
                        X(c);
                        let r = MResetZ(c);
                        let f = if r == One { q => X(q) } else { q => Z(q) };
                        let g = { X(q); f };
                        g(q);
                        MResetZ(q)
                    }
                "#},
            );
            is_only_value(&result, &output, &Value::unit());

            let main = user_global(&interpreter, "Main");

            let qir = interpreter
                .qirgen_from_callable(&main, Value::unit())
                .map(|result| result.qir)
                .expect("expected success");

            assert_eq!(
                qir.matches("call void @__quantum__qis__z__body(").count(),
                1,
                "expected one inner captured rotation in QIR:\n{qir}"
            );
        }

        #[test]
        fn qirgen_from_callable_dynamically_chosen_by_if_expr_and_invoked_through_struct_closure_errors()
         {
            let mut interpreter = get_interpreter_with_capabilities(
                TargetCapabilityFlags::Adaptive
                    | TargetCapabilityFlags::IntegerComputations
                    | TargetCapabilityFlags::FloatingPointComputations
                    | TargetCapabilityFlags::BackwardsBranching
                    | TargetCapabilityFlags::StaticSizedArrays,
            );
            let (result, output) = line(
                &mut interpreter,
                indoc! {r#"
                struct Box { F : (Qubit => Unit) }
                operation ApplyAll(ops : (Qubit => Unit)[], q : Qubit) : Unit { for op in ops { op(q); } }
                operation Main() : Result {
                    use (q, c) = (Qubit(), Qubit());
                    X(c);
                    let r = MResetZ(c);
                    let arr : (Qubit => Unit)[] = [q => X(q), q => Z(q)];
                    let f = if r == One { arr[1] } else { arr[0] };
                    let ops : (Qubit => Unit)[] = [f, q => H(q)];
                    let b = new Box { F = ApplyAll(ops, _) };
                    b.F(q);
                    MResetZ(q)
                }
                "#},
            );
            is_only_value(&result, &output, &Value::unit());

            let main = user_global(&interpreter, "Main");

            let errors = interpreter
                .qirgen_from_callable(&main, Value::unit())
                .map(|result| result.qir)
                .expect_err("expected partial eval error");
            assert!(
                errors
                    .iter()
                    .any(|error| format!("{error:?}").contains("call to dynamic callee")),
                "expected a partial eval error, got {errors:?}"
            );
        }

        #[test]
        fn qirgen_from_callable_dynamically_chosen_by_dynamic_index_expr_and_invoked_through_struct_closure_errors()
         {
            let mut interpreter = get_interpreter_with_capabilities(
                TargetCapabilityFlags::Adaptive
                    | TargetCapabilityFlags::IntegerComputations
                    | TargetCapabilityFlags::FloatingPointComputations
                    | TargetCapabilityFlags::BackwardsBranching
                    | TargetCapabilityFlags::StaticSizedArrays,
            );
            let (result, output) = line(
                &mut interpreter,
                indoc! {r#"
                struct Box { F : (Qubit => Unit) }
                operation ApplyAll(ops : (Qubit => Unit)[], q : Qubit) : Unit { for op in ops { op(q); } }
                operation Main() : Result {
                    use (q, c) = (Qubit(), Qubit());
                    X(c);
                    let r = MResetZ(c);
                    let arr : (Qubit => Unit)[] = [q => X(q), q => Z(q)];
                    let f = arr[if r == One { 1 } else { 0 }];
                    let ops : (Qubit => Unit)[] = [f, q => H(q)];
                    let b = new Box { F = ApplyAll(ops, _) };
                    b.F(q);
                    MResetZ(q)
                }
                "#},
            );
            is_only_value(&result, &output, &Value::unit());

            let main = user_global(&interpreter, "Main");

            let errors = interpreter
                .qirgen_from_callable(&main, Value::unit())
                .map(|result| result.qir)
                .expect_err("expected partial eval error");
            assert!(
                errors
                    .iter()
                    .any(|error| format!("{error:?}").contains("call to dynamic callee")),
                "expected a partial eval error, got {errors:?}"
            );
        }

        #[test]
        fn qirgen_from_callable_profile_incompatible_outputs_report_callable_scoped_errors() {
            let mut interpreter = get_interpreter_with_capabilities(TargetCapabilityFlags::empty());
            let (result, output) = line(
                &mut interpreter,
                indoc! {r#"
                    operation ReturnInt() : Int {
                        1
                    }

                    operation ReturnDouble() : Double {
                        1.0
                    }

                    operation ReturnBool() : Bool {
                        true
                    }

                    operation ReturnString() : String {
                        "hello"
                    }
                "#},
            );
            is_only_value(&result, &output, &Value::unit());

            let int_errors = interpreter
                .qirgen_from_callable(&user_global(&interpreter, "ReturnInt"), Value::unit())
                .map(|result| result.qir)
                .expect_err("expected integer output rejection");
            is_error(
                &int_errors,
                &expect![[r#"
                    cannot use an integer value as an output
                       [line_0] [ReturnInt]
                "#]],
            );

            let double_errors = interpreter
                .qirgen_from_callable(&user_global(&interpreter, "ReturnDouble"), Value::unit())
                .map(|result| result.qir)
                .expect_err("expected double output rejection");
            is_error(
                &double_errors,
                &expect![[r#"
                    cannot use a double value as an output
                       [line_0] [ReturnDouble]
                "#]],
            );

            let bool_errors = interpreter
                .qirgen_from_callable(&user_global(&interpreter, "ReturnBool"), Value::unit())
                .map(|result| result.qir)
                .expect_err("expected bool output rejection");
            is_error(
                &bool_errors,
                &expect![[r#"
                    cannot use a bool value as an output
                       [line_0] [ReturnBool]
                "#]],
            );

            let advanced_errors = interpreter
                .qirgen_from_callable(&user_global(&interpreter, "ReturnString"), Value::unit())
                .map(|result| result.qir)
                .expect_err("expected advanced output rejection");
            is_error(
                &advanced_errors,
                &expect![[r#"
                    cannot use value with advanced type as an output
                       [line_0] [ReturnString]
                "#]],
            );
        }

        #[test]
        fn qirgen_from_callable_does_not_corrupt_later_interpreter_eval_or_recompilation() {
            let mut interpreter = get_interpreter_with_capabilities(TargetCapabilityFlags::empty());
            let (result, output) = line(
                &mut interpreter,
                indoc! {"operation Foo() : Result { use q = Qubit(); let r = M(q); Reset(q); return r; } "},
            );
            is_only_value(&result, &output, &Value::unit());

            let callable = user_global(&interpreter, "Foo");

            interpreter
                .qirgen_from_callable(&callable, Value::unit())
                .map(|result| result.qir)
                .expect("expected success");

            let mut cursor = Cursor::new(Vec::<u8>::new());
            let mut receiver = CursorReceiver::new(&mut cursor);
            let result = interpreter.invoke(&mut receiver, callable.clone(), Value::unit());
            let output = receiver.dump();
            is_only_value(
                &result,
                &output,
                &Value::Result(qsc_eval::val::Result::Val(false)),
            );

            let (result, output) = line(&mut interpreter, "operation Bar() : Result { Foo() }");
            is_only_value(&result, &output, &Value::unit());
            let (result, output) = line(&mut interpreter, "Bar()");
            is_only_value(
                &result,
                &output,
                &Value::Result(qsc_eval::val::Result::Val(false)),
            );
        }

        #[test]
        fn qirgen_folds_get_config_values() {
            let source = indoc! {"
                operation Main() : Unit {
                    use q = Qubit[3];
                    Rx(Std.Core.ConfigValue(\"angle1\", 0.1), q[0]);
                    Ry(Std.Core.ConfigValue(\"angle2\", 0.2), q[1]);
                    let loop_iterations = Std.Core.ConfigValue(\"loop_iterations\", 0);
                    for i in 1..loop_iterations {
                        X(q[2]);
                    }
                }
            "};

            let mut interpreter = get_interpreter_with_capabilities_and_config(
                TargetCapabilityFlags::empty(),
                [
                    (Rc::from("angle1"), Value::Double(0.6)),
                    (Rc::from("loop_iterations"), Value::Int(3)),
                ]
                .into_iter()
                .collect(),
            );
            _ = line(&mut interpreter, source);

            let qir = interpreter
                .qirgen("Main()")
                .map(|result| result.qir)
                .expect("expected success");
            expect![[r#"
                %Result = type opaque
                %Qubit = type opaque

                @0 = internal constant [4 x i8] c"0_t\00"

                define i64 @ENTRYPOINT__main() #0 {
                block_0:
                  call void @__quantum__rt__initialize(i8* null)
                  call void @__quantum__qis__rx__body(double 0.6, %Qubit* inttoptr (i64 0 to %Qubit*))
                  call void @__quantum__qis__ry__body(double 0.2, %Qubit* inttoptr (i64 1 to %Qubit*))
                  call void @__quantum__qis__x__body(%Qubit* inttoptr (i64 2 to %Qubit*))
                  call void @__quantum__qis__x__body(%Qubit* inttoptr (i64 2 to %Qubit*))
                  call void @__quantum__qis__x__body(%Qubit* inttoptr (i64 2 to %Qubit*))
                  call void @__quantum__rt__tuple_record_output(i64 0, i8* getelementptr inbounds ([4 x i8], [4 x i8]* @0, i64 0, i64 0))
                  ret i64 0
                }

                declare void @__quantum__rt__initialize(i8*)

                declare void @__quantum__qis__rx__body(double, %Qubit*)

                declare void @__quantum__qis__ry__body(double, %Qubit*)

                declare void @__quantum__qis__x__body(%Qubit*)

                declare void @__quantum__rt__tuple_record_output(i64, i8*)

                attributes #0 = { "entry_point" "output_labeling_schema" "qir_profiles"="base_profile" "required_num_qubits"="3" "required_num_results"="0" }
                attributes #1 = { "irreversible" }

                ; module flags

                !llvm.module.flags = !{!0, !1, !2, !3}

                !0 = !{i32 1, !"qir_major_version", i32 1}
                !1 = !{i32 7, !"qir_minor_version", i32 0}
                !2 = !{i32 1, !"dynamic_qubit_management", i1 false}
                !3 = !{i32 1, !"dynamic_result_management", i1 false}
            "#]]
            .assert_eq(&qir);
        }

        #[test]
        fn adaptive_qirgen() {
            let mut interpreter = get_interpreter_with_capabilities(
                TargetCapabilityFlags::Adaptive | TargetCapabilityFlags::IntegerComputations,
            );
            let (result, output) = line(
                &mut interpreter,
                indoc! {r#"
                namespace Test {
                    import Std.Math.*;
                    open QIR.Intrinsic;
                    @EntryPoint()
                    operation Main() : Result {
                        use q = Qubit();
                        let pi_over_2 = 4.0 / 2.0;
                        __quantum__qis__rz__body(pi_over_2, q);
                        mutable some_angle = ArcSin(0.0);
                        __quantum__qis__rz__body(some_angle, q);
                        set some_angle = ArcCos(-1.0) / PI();
                        __quantum__qis__rz__body(some_angle, q);
                        __quantum__qis__mresetz__body(q)
                    }
                }"#
                },
            );
            is_only_value(&result, &output, &Value::unit());
            let res = interpreter
                .qirgen("Test.Main()")
                .map(|result| result.qir)
                .expect("expected success");
            expect![[r#"
                %Result = type opaque
                %Qubit = type opaque

                @0 = internal constant [4 x i8] c"0_r\00"

                define i64 @ENTRYPOINT__main() #0 {
                block_0:
                  call void @__quantum__rt__initialize(i8* null)
                  call void @__quantum__qis__rz__body(double 2.0, %Qubit* inttoptr (i64 0 to %Qubit*))
                  call void @__quantum__qis__rz__body(double 0.0, %Qubit* inttoptr (i64 0 to %Qubit*))
                  call void @__quantum__qis__rz__body(double 1.0, %Qubit* inttoptr (i64 0 to %Qubit*))
                  call void @__quantum__qis__mresetz__body(%Qubit* inttoptr (i64 0 to %Qubit*), %Result* inttoptr (i64 0 to %Result*))
                  call void @__quantum__rt__result_record_output(%Result* inttoptr (i64 0 to %Result*), i8* getelementptr inbounds ([4 x i8], [4 x i8]* @0, i64 0, i64 0))
                  ret i64 0
                }

                declare void @__quantum__rt__initialize(i8*)

                declare void @__quantum__qis__rz__body(double, %Qubit*)

                declare void @__quantum__qis__mresetz__body(%Qubit*, %Result*) #1

                declare void @__quantum__rt__result_record_output(%Result*, i8*)

                attributes #0 = { "entry_point" "output_labeling_schema" "qir_profiles"="adaptive_profile" "required_num_qubits"="1" "required_num_results"="1" }
                attributes #1 = { "irreversible" }

                ; module flags

                !llvm.module.flags = !{!0, !1, !2, !3, !4}

                !0 = !{i32 1, !"qir_major_version", i32 1}
                !1 = !{i32 7, !"qir_minor_version", i32 0}
                !2 = !{i32 1, !"dynamic_qubit_management", i1 false}
                !3 = !{i32 1, !"dynamic_result_management", i1 false}
                !4 = !{i32 5, !"int_computations", !{!"i64"}}
            "#]]
            .assert_eq(&res);
        }

        #[test]
        fn base_get_rir() {
            let mut interpreter = get_interpreter_with_capabilities(TargetCapabilityFlags::empty());
            let (result, output) = line(
                &mut interpreter,
                indoc! {"operation Foo() : Result { use q = Qubit(); let r = M(q); Reset(q); return r; } "},
            );
            is_only_value(&result, &output, &Value::unit());
            let res = interpreter.get_rir("Foo()").expect("expected success");
            // get_rir returns the raw RIR and the SSA-transformed RIR. The full
            // dump embeds source offsets in its debug metadata, so assert on the
            // stable structure rather than snapshotting the whole program.
            assert_eq!(res.len(), 2);
            let ssa = &res[1];
            assert!(ssa.contains("Program:"), "{ssa}");
            assert!(ssa.contains("capabilities: Base"), "{ssa}");
            assert!(ssa.contains("num_results: 1"), "{ssa}");
            assert!(ssa.contains("call_type: Measurement"), "{ssa}");
        }

        #[test]
        fn adaptive_get_rir() {
            let mut interpreter = get_interpreter_with_capabilities(
                TargetCapabilityFlags::Adaptive | TargetCapabilityFlags::IntegerComputations,
            );
            let (result, output) = line(
                &mut interpreter,
                indoc! {r#"
                namespace Test {
                    import Std.Math.*;
                    open QIR.Intrinsic;
                    @EntryPoint()
                    operation Main() : Result {
                        use q = Qubit();
                        let pi_over_2 = 4.0 / 2.0;
                        __quantum__qis__rz__body(pi_over_2, q);
                        __quantum__qis__mresetz__body(q)
                    }
                }"#
                },
            );
            is_only_value(&result, &output, &Value::unit());
            let res = interpreter
                .get_rir("Test.Main()")
                .expect("expected success");
            assert_eq!(res.len(), 2);
            let ssa = &res[1];
            assert!(ssa.contains("Program:"), "{ssa}");
            assert!(ssa.contains("Adaptive"), "{ssa}");
            assert!(ssa.contains("num_results: 1"), "{ssa}");
            assert!(ssa.contains("call_type: Measurement"), "{ssa}");
        }

        #[test]
        fn get_rir_fails_for_unrestricted_profile() {
            let mut interpreter = get_interpreter_with_capabilities(TargetCapabilityFlags::all());
            let (result, output) = line(
                &mut interpreter,
                indoc! {"operation Foo() : Result { use q = Qubit(); let r = M(q); Reset(q); return r; } "},
            );
            is_only_value(&result, &output, &Value::unit());
            let res = interpreter
                .get_rir("Foo()")
                .expect_err("expected get_rir to fail for the unrestricted profile");
            expect!["[UnsupportedRuntimeCapabilities]"].assert_eq(&format!("{res:?}"));
        }

        #[test]
        fn adaptive_qirgen_source_entrypoint_uses_fresh_lowering() {
            let mut interpreter = get_interpreter_with_capabilities(
                TargetCapabilityFlags::Adaptive | TargetCapabilityFlags::IntegerComputations,
            );
            let (result, output) = line(
                &mut interpreter,
                indoc! {r#"
                namespace Test {
                    import Std.Intrinsic.*;
                    import Std.Math.*;
                    import Std.Measurement.*;

                    @EntryPoint()
                    operation Main() : ((Result[], Int), Bool) {
                        use registerA = Qubit[3];
                        if true {
                            X(registerA[0]);
                            if true {
                                X(registerA[1]);
                                if false {
                                    X(registerA[2]);
                                }
                            }
                        }
                        let registerAMeasurements = MeasureEachZ(registerA);

                        mutable a = 0;
                        if registerAMeasurements[0] == Zero {
                            if registerAMeasurements[1] == Zero and registerAMeasurements[2] == Zero {
                                set a = 0;
                            } elif registerAMeasurements[1] == Zero and registerAMeasurements[2] == One {
                                set a = 1;
                            } elif registerAMeasurements[1] == One and registerAMeasurements[2] == Zero {
                                set a = 2;
                            } else {
                                set a = 3;
                            }
                        } else {
                            if registerAMeasurements[1] == Zero and registerAMeasurements[2] == Zero {
                                set a = 4;
                            } elif registerAMeasurements[1] == Zero and registerAMeasurements[2] == One {
                                set a = 5;
                            } elif registerAMeasurements[1] == One and registerAMeasurements[2] == Zero {
                                set a = 6;
                            } else {
                                set a = 7;
                            }
                        }
                        ResetAll(registerA);

                        use q = Qubit();
                        ((registerAMeasurements, a), MResetZ(q) == One)
                    }
                }"#
                },
            );
            is_only_value(&result, &output, &Value::unit());

            let qir = interpreter
                .qirgen("Test.Main()")
                .map(|result| result.qir)
                .expect("expected success");

            assert!(
                qir.contains("call void @__quantum__rt__int_record_output(i64 %var_"),
                "expected dynamic integer output to be recorded from an SSA value, got:\n{qir}"
            );
            assert!(
                !qir.contains("call void @__quantum__rt__int_record_output(i64 0,"),
                "expected source entrypoint QIR generation to avoid stale literal outputs, got:\n{qir}"
            );
        }

        #[test]
        fn adaptive_qirgen_source_entrypoint_supports_measurement_comparisons() {
            let mut interpreter = get_interpreter_with_capabilities(
                TargetCapabilityFlags::Adaptive | TargetCapabilityFlags::IntegerComputations,
            );
            let (result, output) = line(
                &mut interpreter,
                indoc! {r#"
                namespace Test {
                    import Std.Intrinsic.*;

                    @EntryPoint()
                    operation Main() : (Bool, Bool, Bool, Bool) {
                        use (q0, q1) = (Qubit(), Qubit());
                        X(q0);
                        CNOT(q0, q1);
                        let (r0, r1) = (M(q0), M(q1));
                        Reset(q0);
                        Reset(q1);
                        return (r0 == One, r1 == Zero, r0 == r1, r0 == Zero ? false | true);
                    }
                }"#
                },
            );
            is_only_value(&result, &output, &Value::unit());

            let qir = interpreter
                .qirgen("Test.Main()")
                .map(|result| result.qir)
                .expect("expected success");

            assert!(
                qir.contains(
                    "call zeroext i1 @__quantum__rt__read_result(%Result* inttoptr (i64 0 to %Result*))"
                ),
                "expected measurement comparisons to lower through read_result, got:\n{qir}"
            );
            assert!(
                qir.contains("icmp eq i1 %var_7, %var_8"),
                "expected result-to-result equality to lower to an i1 comparison, got:\n{qir}"
            );
        }

        #[test]
        fn adaptive_qirgen_nested_output_types() {
            let mut interpreter =
                get_interpreter_with_capabilities(TargetCapabilityFlags::Adaptive);
            let (result, output) = line(
                &mut interpreter,
                indoc! {r#"
                namespace Test {
                    open QIR.Intrinsic;
                    @EntryPoint()
                    operation Main() : (Result, (Bool, Bool)) {
                        use q = Qubit();
                        let r = __quantum__qis__mresetz__body(q);
                        (r, (r == One, r == Zero))
                    }
                }"#
                },
            );
            is_only_value(&result, &output, &Value::unit());
            let res = interpreter
                .qirgen("Test.Main()")
                .map(|result| result.qir)
                .expect("expected success");
            expect![[r#"
                %Result = type opaque
                %Qubit = type opaque

                @0 = internal constant [4 x i8] c"0_t\00"
                @1 = internal constant [6 x i8] c"1_t0r\00"
                @2 = internal constant [6 x i8] c"2_t1t\00"
                @3 = internal constant [8 x i8] c"3_t1t0b\00"
                @4 = internal constant [8 x i8] c"4_t1t1b\00"

                define i64 @ENTRYPOINT__main() #0 {
                block_0:
                  call void @__quantum__rt__initialize(i8* null)
                  call void @__quantum__qis__mresetz__body(%Qubit* inttoptr (i64 0 to %Qubit*), %Result* inttoptr (i64 0 to %Result*))
                  %var_0 = call zeroext i1 @__quantum__rt__read_result(%Result* inttoptr (i64 0 to %Result*))
                  %var_3 = call zeroext i1 @__quantum__rt__read_result(%Result* inttoptr (i64 0 to %Result*))
                  %var_4 = icmp eq i1 %var_3, false
                  call void @__quantum__rt__tuple_record_output(i64 2, i8* getelementptr inbounds ([4 x i8], [4 x i8]* @0, i64 0, i64 0))
                  call void @__quantum__rt__result_record_output(%Result* inttoptr (i64 0 to %Result*), i8* getelementptr inbounds ([6 x i8], [6 x i8]* @1, i64 0, i64 0))
                  call void @__quantum__rt__tuple_record_output(i64 2, i8* getelementptr inbounds ([6 x i8], [6 x i8]* @2, i64 0, i64 0))
                  call void @__quantum__rt__bool_record_output(i1 zeroext %var_0, i8* getelementptr inbounds ([8 x i8], [8 x i8]* @3, i64 0, i64 0))
                  call void @__quantum__rt__bool_record_output(i1 zeroext %var_4, i8* getelementptr inbounds ([8 x i8], [8 x i8]* @4, i64 0, i64 0))
                  ret i64 0
                }

                declare void @__quantum__rt__initialize(i8*)

                declare void @__quantum__qis__mresetz__body(%Qubit*, %Result*) #1

                declare zeroext i1 @__quantum__rt__read_result(%Result*)

                declare void @__quantum__rt__tuple_record_output(i64, i8*)

                declare void @__quantum__rt__result_record_output(%Result*, i8*)

                declare void @__quantum__rt__bool_record_output(i1 zeroext, i8*)

                attributes #0 = { "entry_point" "output_labeling_schema" "qir_profiles"="adaptive_profile" "required_num_qubits"="1" "required_num_results"="1" }
                attributes #1 = { "irreversible" }

                ; module flags

                !llvm.module.flags = !{!0, !1, !2, !3}

                !0 = !{i32 1, !"qir_major_version", i32 1}
                !1 = !{i32 7, !"qir_minor_version", i32 0}
                !2 = !{i32 1, !"dynamic_qubit_management", i1 false}
                !3 = !{i32 1, !"dynamic_result_management", i1 false}
            "#]]
            .assert_eq(&res);
        }

        #[test]
        fn adaptive_qirgen_fails_when_entry_expr_does_not_match_profile() {
            let mut interpreter =
                get_interpreter_with_capabilities(TargetCapabilityFlags::Adaptive);
            let (result, output) = line(
                &mut interpreter,
                indoc! {r#"
                use q = Qubit();
                mutable x = 1;
                "#
                },
            );
            is_only_value(&result, &output, &Value::unit());
            let res = interpreter
                .qirgen("if M(q) == One { set x = 2; }")
                .map(|result| result.qir)
                .expect_err("expected error");
            is_error(
                &res,
                &expect![[r#"
                    cannot use a dynamic integer value
                       [<entry>] [set x = 2]
                "#]],
            );
        }

        #[test]
        fn qirgen_entry_expr_in_block() {
            let mut interpreter = get_interpreter_with_capabilities(TargetCapabilityFlags::empty());
            let (result, output) = line(
                &mut interpreter,
                indoc! {"operation Foo() : Result { use q = Qubit(); let r = M(q); Reset(q); return r; } "},
            );
            is_only_value(&result, &output, &Value::unit());
            let res = interpreter
                .qirgen("{Foo()}")
                .map(|result| result.qir)
                .expect("expected success");
            expect![[r#"
                %Result = type opaque
                %Qubit = type opaque

                @0 = internal constant [4 x i8] c"0_r\00"

                define i64 @ENTRYPOINT__main() #0 {
                block_0:
                  call void @__quantum__rt__initialize(i8* null)
                  call void @__quantum__qis__m__body(%Qubit* inttoptr (i64 0 to %Qubit*), %Result* inttoptr (i64 0 to %Result*))
                  call void @__quantum__rt__result_record_output(%Result* inttoptr (i64 0 to %Result*), i8* getelementptr inbounds ([4 x i8], [4 x i8]* @0, i64 0, i64 0))
                  ret i64 0
                }

                declare void @__quantum__rt__initialize(i8*)

                declare void @__quantum__qis__m__body(%Qubit*, %Result*) #1

                declare void @__quantum__rt__result_record_output(%Result*, i8*)

                attributes #0 = { "entry_point" "output_labeling_schema" "qir_profiles"="base_profile" "required_num_qubits"="1" "required_num_results"="1" }
                attributes #1 = { "irreversible" }

                ; module flags

                !llvm.module.flags = !{!0, !1, !2, !3}

                !0 = !{i32 1, !"qir_major_version", i32 1}
                !1 = !{i32 7, !"qir_minor_version", i32 0}
                !2 = !{i32 1, !"dynamic_qubit_management", i1 false}
                !3 = !{i32 1, !"dynamic_result_management", i1 false}
            "#]].assert_eq(&res);
        }

        #[test]
        fn adaptive_rif_qirgen_entry_expr_apply_to_each_sx() {
            let mut interpreter = get_interpreter_with_capabilities(
                TargetCapabilityFlags::Adaptive
                    | TargetCapabilityFlags::IntegerComputations
                    | TargetCapabilityFlags::FloatingPointComputations,
            );
            let (result, output) = line(&mut interpreter, indoc! {"open Std.Canon;"});
            is_only_value(&result, &output, &Value::unit());

            let res = interpreter
                .qirgen("{ use qs = Qubit[4]; ApplyToEach(SX, qs); }")
                .map(|result| result.qir)
                .expect("expected success");

            assert!(
                res.contains("declare void @__quantum__qis__sx__body(%Qubit*)"),
                "expected ApplyToEach(SX, qs) to generate SX calls, got:\n{res}"
            );
        }

        #[test]
        fn qirgen_entry_expr_defines_operation() {
            let mut interpreter = get_interpreter_with_capabilities(TargetCapabilityFlags::empty());

            let (result, output) = line(
                &mut interpreter,
                indoc! {"operation Foo() : Result { use q = Qubit(); let r = M(q); Reset(q); return r; } "},
            );
            is_only_value(&result, &output, &Value::unit());
            let res = interpreter
                .qirgen("{operation Bar() : Unit {}; Foo()}")
                .map(|result| result.qir)
                .expect("expected success");
            expect![[r#"
                %Result = type opaque
                %Qubit = type opaque

                @0 = internal constant [4 x i8] c"0_r\00"

                define i64 @ENTRYPOINT__main() #0 {
                block_0:
                  call void @__quantum__rt__initialize(i8* null)
                  call void @__quantum__qis__m__body(%Qubit* inttoptr (i64 0 to %Qubit*), %Result* inttoptr (i64 0 to %Result*))
                  call void @__quantum__rt__result_record_output(%Result* inttoptr (i64 0 to %Result*), i8* getelementptr inbounds ([4 x i8], [4 x i8]* @0, i64 0, i64 0))
                  ret i64 0
                }

                declare void @__quantum__rt__initialize(i8*)

                declare void @__quantum__qis__m__body(%Qubit*, %Result*) #1

                declare void @__quantum__rt__result_record_output(%Result*, i8*)

                attributes #0 = { "entry_point" "output_labeling_schema" "qir_profiles"="base_profile" "required_num_qubits"="1" "required_num_results"="1" }
                attributes #1 = { "irreversible" }

                ; module flags

                !llvm.module.flags = !{!0, !1, !2, !3}

                !0 = !{i32 1, !"qir_major_version", i32 1}
                !1 = !{i32 7, !"qir_minor_version", i32 0}
                !2 = !{i32 1, !"dynamic_qubit_management", i1 false}
                !3 = !{i32 1, !"dynamic_result_management", i1 false}
            "#]].assert_eq(&res);

            // Operation should not be visible from global scope
            let (result, output) = line(&mut interpreter, indoc! {"Bar()"});
            is_only_error(
                &result,
                &output,
                &expect![[r#"
                    name error: `Bar` not found
                       [line_1] [Bar]
                "#]],
            );
        }

        #[test]
        fn qirgen_multiple_exprs_parse_fail() {
            let mut interpreter = get_interpreter_with_capabilities(TargetCapabilityFlags::empty());
            let (result, output) = line(
                &mut interpreter,
                indoc! {"operation Foo() : Result { use q = Qubit(); let r = M(q); Reset(q); return r; } "},
            );
            is_only_value(&result, &output, &Value::unit());
            let res = interpreter
                .qirgen("Foo(); operation Bar() : Unit {}; Foo()")
                .map(|result| result.qir)
                .expect_err("expected error");
            is_error(
                &res,
                &expect![[r#"
                syntax error: expected EOF, found `;`
                   [<entry>] [;]
            "#]],
            );
        }

        #[test]
        fn qirgen_entry_expr_defines_operation_then_more_operations() {
            let mut interpreter = get_interpreter_with_capabilities(TargetCapabilityFlags::empty());
            let (result, output) = line(
                &mut interpreter,
                indoc! {"operation Foo() : Result { use q = Qubit(); let r = M(q); Reset(q); return r; } "},
            );
            is_only_value(&result, &output, &Value::unit());
            let res = interpreter
                .qirgen("{operation Bar() : Unit {}; Foo()}")
                .map(|result| result.qir)
                .expect("expected success");
            expect![[r#"
                %Result = type opaque
                %Qubit = type opaque

                @0 = internal constant [4 x i8] c"0_r\00"

                define i64 @ENTRYPOINT__main() #0 {
                block_0:
                  call void @__quantum__rt__initialize(i8* null)
                  call void @__quantum__qis__m__body(%Qubit* inttoptr (i64 0 to %Qubit*), %Result* inttoptr (i64 0 to %Result*))
                  call void @__quantum__rt__result_record_output(%Result* inttoptr (i64 0 to %Result*), i8* getelementptr inbounds ([4 x i8], [4 x i8]* @0, i64 0, i64 0))
                  ret i64 0
                }

                declare void @__quantum__rt__initialize(i8*)

                declare void @__quantum__qis__m__body(%Qubit*, %Result*) #1

                declare void @__quantum__rt__result_record_output(%Result*, i8*)

                attributes #0 = { "entry_point" "output_labeling_schema" "qir_profiles"="base_profile" "required_num_qubits"="1" "required_num_results"="1" }
                attributes #1 = { "irreversible" }

                ; module flags

                !llvm.module.flags = !{!0, !1, !2, !3}

                !0 = !{i32 1, !"qir_major_version", i32 1}
                !1 = !{i32 7, !"qir_minor_version", i32 0}
                !2 = !{i32 1, !"dynamic_qubit_management", i1 false}
                !3 = !{i32 1, !"dynamic_result_management", i1 false}
            "#]].assert_eq(&res);

            let (result, output) = line(
                &mut interpreter,
                indoc! {"operation Baz() : Result { use q = Qubit(); let r = M(q); Reset(q); return r; } "},
            );
            is_only_value(&result, &output, &Value::unit());

            let (result, output) = line(&mut interpreter, indoc! {"Bar()"});
            is_only_error(
                &result,
                &output,
                &expect![[r#"
                    name error: `Bar` not found
                       [line_2] [Bar]
                "#]],
            );
        }

        #[test]
        fn qirgen_define_operation_use_it() {
            let mut interpreter = get_interpreter_with_capabilities(TargetCapabilityFlags::empty());
            let res = interpreter
                .qirgen("{ operation Foo() : Result { use q = Qubit(); let r = M(q); Reset(q); return r; }; Foo() }").map(|result| result.qir)
                .expect("expected success");
            expect![[r#"
                %Result = type opaque
                %Qubit = type opaque

                @0 = internal constant [4 x i8] c"0_r\00"

                define i64 @ENTRYPOINT__main() #0 {
                block_0:
                  call void @__quantum__rt__initialize(i8* null)
                  call void @__quantum__qis__m__body(%Qubit* inttoptr (i64 0 to %Qubit*), %Result* inttoptr (i64 0 to %Result*))
                  call void @__quantum__rt__result_record_output(%Result* inttoptr (i64 0 to %Result*), i8* getelementptr inbounds ([4 x i8], [4 x i8]* @0, i64 0, i64 0))
                  ret i64 0
                }

                declare void @__quantum__rt__initialize(i8*)

                declare void @__quantum__qis__m__body(%Qubit*, %Result*) #1

                declare void @__quantum__rt__result_record_output(%Result*, i8*)

                attributes #0 = { "entry_point" "output_labeling_schema" "qir_profiles"="base_profile" "required_num_qubits"="1" "required_num_results"="1" }
                attributes #1 = { "irreversible" }

                ; module flags

                !llvm.module.flags = !{!0, !1, !2, !3}

                !0 = !{i32 1, !"qir_major_version", i32 1}
                !1 = !{i32 7, !"qir_minor_version", i32 0}
                !2 = !{i32 1, !"dynamic_qubit_management", i1 false}
                !3 = !{i32 1, !"dynamic_result_management", i1 false}
            "#]].assert_eq(&res);
        }

        #[test]
        fn qirgen_entry_expr_profile_incompatible() {
            let mut interpreter = get_interpreter_with_capabilities(TargetCapabilityFlags::empty());
            let res = interpreter
                .qirgen("1")
                .map(|result| result.qir)
                .expect_err("expected qirgen to fail");
            is_error(
                &res,
                &expect![[r#"
                    cannot use an integer value as an output
                       [<entry>] [1]
                "#]],
            );
        }

        #[test]
        fn adaptive_qirgen_custom_intrinsic_returning_bool() {
            let mut interpreter =
                get_interpreter_with_capabilities(TargetCapabilityFlags::Adaptive);
            let res = interpreter
                .qirgen("{ operation check_result(r : Result) : Bool { body intrinsic; }; operation Foo() : Bool { use q = Qubit(); let r = MResetZ(q); check_result(r) } Foo() }").map(|result| result.qir)
                .expect("expected success");
            expect![[r#"
                %Result = type opaque
                %Qubit = type opaque

                @0 = internal constant [4 x i8] c"0_b\00"

                define i64 @ENTRYPOINT__main() #0 {
                block_0:
                  call void @__quantum__rt__initialize(i8* null)
                  call void @__quantum__qis__mresetz__body(%Qubit* inttoptr (i64 0 to %Qubit*), %Result* inttoptr (i64 0 to %Result*))
                  %var_0 = call zeroext i1 @check_result(%Result* inttoptr (i64 0 to %Result*))
                  call void @__quantum__rt__bool_record_output(i1 zeroext %var_0, i8* getelementptr inbounds ([4 x i8], [4 x i8]* @0, i64 0, i64 0))
                  ret i64 0
                }

                declare void @__quantum__rt__initialize(i8*)

                declare void @__quantum__qis__mresetz__body(%Qubit*, %Result*) #1

                declare zeroext i1 @check_result(%Result*)

                declare void @__quantum__rt__bool_record_output(i1 zeroext, i8*)

                attributes #0 = { "entry_point" "output_labeling_schema" "qir_profiles"="adaptive_profile" "required_num_qubits"="1" "required_num_results"="1" }
                attributes #1 = { "irreversible" }

                ; module flags

                !llvm.module.flags = !{!0, !1, !2, !3}

                !0 = !{i32 1, !"qir_major_version", i32 1}
                !1 = !{i32 7, !"qir_minor_version", i32 0}
                !2 = !{i32 1, !"dynamic_qubit_management", i1 false}
                !3 = !{i32 1, !"dynamic_result_management", i1 false}
            "#]].assert_eq(&res);
        }

        #[test]
        fn run_with_shots() {
            let mut interpreter = get_interpreter();
            let (result, output) = line(
                &mut interpreter,
                "operation Foo(qs : Qubit[]) : Unit { Microsoft.Quantum.Diagnostics.DumpMachine(); }",
            );
            is_only_value(&result, &output, &Value::unit());
            for _ in 0..4 {
                let (results, output) = run(&mut interpreter, "{use qs = Qubit[2]; Foo(qs)}");
                is_unit_with_output(&results, &output, "STATE:\n|00⟩: 1+0i");
            }
        }

        #[test]
        fn run_parse_error() {
            let mut interpreter = get_interpreter();
            let (results, _) = run(&mut interpreter, "Foo)");
            results.expect_err("run() should fail");
        }

        #[test]
        fn run_compile_error() {
            let mut interpreter = get_interpreter();
            let (results, _) = run(&mut interpreter, "Foo()");
            results.expect_err("run() should fail");
        }

        #[test]
        fn run_multiple_statements_with_return_value() {
            let mut interpreter = get_interpreter();
            let (result, output) = line(&mut interpreter, "operation Foo() : Int { 1 }");
            is_only_value(&result, &output, &Value::unit());
            let (result, output) = line(&mut interpreter, "operation Bar() : Int { 2 }");
            is_only_value(&result, &output, &Value::unit());
            let (result, output) = run(&mut interpreter, "{ Foo(); Bar() }");
            is_only_value(&result, &output, &Value::Int(2));
        }

        #[test]
        fn generated_adjoint_preserves_empty_range_loops() {
            for range in ["0..2..-1", "0..-2..1"] {
                let mut interpreter = get_interpreter();
                let (result, output) = line(
                    &mut interpreter,
                    &format!(
                        "operation Foo(q : Qubit) : Unit is Adj {{ for _ in {range} {{ X(q); }} }}"
                    ),
                );
                is_only_value(&result, &output, &Value::unit());

                let (result, output) = run(
                    &mut interpreter,
                    "{ use q = Qubit(); Adjoint Foo(q); MResetZ(q) }",
                );
                is_only_value(
                    &result,
                    &output,
                    &Value::Result(qsc_eval::val::Result::Val(false)),
                );
            }
        }

        #[test]
        fn run_runtime_failure() {
            let mut interpreter = get_interpreter();
            let (result, output) = line(
                &mut interpreter,
                r#"operation Foo() : Int { fail "failed" }"#,
            );
            is_only_value(&result, &output, &Value::unit());
            for _ in 0..1 {
                let (result, output) = run(&mut interpreter, "Foo()");
                is_only_error(
                    &result,
                    &output,
                    &expect![[r#"
                        runtime error: program failed: failed
                          explicit fail [line_0] [fail "failed"]
                    "#]],
                );
            }
        }

        #[test]
        fn run_output_merged() {
            let mut interpreter = get_interpreter();
            let (result, output) = line(
                &mut interpreter,
                r#"operation Foo() : Unit { Message("hello!") }"#,
            );
            is_only_value(&result, &output, &Value::unit());
            for _ in 0..4 {
                let (result, output) = run(&mut interpreter, "Foo()");
                is_unit_with_output(&result, &output, "hello!");
            }
        }

        #[test]
        fn base_prof_non_result_return() {
            let mut interpreter = get_interpreter_with_capabilities(TargetCapabilityFlags::empty());
            let (result, output) = line(&mut interpreter, "123");
            is_only_value(&result, &output, &Value::Int(123));
        }

        #[test]
        fn assignment_discard_loads_and_runs_in_all_profiles() {
            for profile in qsc_data_structures::target::Profile::all() {
                let mut interpreter = get_interpreter_with_capabilities(profile.into());
                let (result, output) = line(
                    &mut interpreter,
                    "operation Main() : Int {
                        mutable a = 0;
                        set (_, a) = (1, 2);
                        a
                    }",
                );
                is_only_value(&result, &output, &Value::unit());

                let (result, output) = line(&mut interpreter, "Main()");
                is_only_value(&result, &output, &Value::Int(2));

                let (result, output) = run(&mut interpreter, "{ Main(); }");
                is_only_value(&result, &output, &Value::unit());
            }
        }
    }

    fn get_interpreter() -> Interpreter {
        get_interpreter_with_capabilities_and_config(
            TargetCapabilityFlags::all(),
            FxHashMap::default(),
        )
    }

    fn get_interpreter_with_config(qdk_config: FxHashMap<Rc<str>, Value>) -> Interpreter {
        get_interpreter_with_capabilities_and_config(TargetCapabilityFlags::all(), qdk_config)
    }

    fn get_interpreter_with_capabilities(capabilities: TargetCapabilityFlags) -> Interpreter {
        get_interpreter_with_capabilities_and_config(capabilities, FxHashMap::default())
    }

    fn get_interpreter_with_capabilities_and_config(
        capabilities: TargetCapabilityFlags,
        qdk_config: FxHashMap<Rc<str>, Value>,
    ) -> Interpreter {
        let (std_id, store) = crate::compile::package_store_with_stdlib(capabilities);
        let dependencies = &[(std_id, None)];
        Interpreter::new(
            SourceMap::default(),
            PackageType::Lib,
            capabilities,
            LanguageFeatures::default(),
            store,
            dependencies,
            qdk_config,
        )
        .expect("interpreter should be created")
    }

    fn is_only_value(result: &InterpretResult, output: &str, value: &Value) {
        assert_eq!("", output);

        match result {
            Ok(v) => assert_eq!(value, v),
            Err(e) => panic!("Expected {value:?}, got {e:?}"),
        }
    }

    fn is_unit_with_output_eval_entry(
        result: &InterpretResult,
        output: &str,
        expected_output: &str,
    ) {
        assert_eq!(expected_output, output);

        match result {
            Ok(value) => assert_eq!(Value::unit(), *value),
            Err(e) => panic!("Expected unit value, got {e:?}"),
        }
    }

    fn is_unit_with_output(result: &InterpretResult, output: &str, expected_output: &str) {
        match result {
            Ok(value) => assert_eq!(Value::unit(), *value),
            Err(e) => panic!("Expected unit value, got {e:?}"),
        }
        assert_eq!(expected_output, output);
    }

    fn is_only_error<E>(result: &Result<Value, Vec<E>>, output: &str, expected_errors: &Expect)
    where
        E: Diagnostic,
    {
        assert_eq!("", output);

        match result {
            Ok(value) => panic!("Expected error , got {value:?}"),
            Err(errors) => is_error(errors, expected_errors),
        }
    }

    fn is_error<E>(errors: &Vec<E>, expected_errors: &Expect)
    where
        E: Diagnostic,
    {
        let mut actual = String::new();
        for error in errors {
            write!(actual, "{error}").expect("writing should succeed");
            for s in iter::successors(error.source(), |&s| s.source()) {
                write!(actual, ": {s}").expect("writing should succeed");
            }
            for label in error.labels().into_iter().flatten() {
                let span = error
                    .source_code()
                    .expect("expected valid source code")
                    .read_span(label.inner(), 0, 0)
                    .expect("expected to be able to read span");

                write!(
                    actual,
                    "\n  {} [{}] [{}]",
                    label.label().unwrap_or(""),
                    span.name().expect("expected source file name"),
                    from_utf8(span.data()).expect("expected valid utf-8 string"),
                )
                .expect("writing should succeed");
            }
            writeln!(actual).expect("writing should succeed");
        }

        expected_errors.assert_eq(&actual);
    }

    #[cfg(test)]
    mod with_sources {
        use std::{sync::Arc, vec};

        use super::*;
        use crate::interpret::Debugger;
        use crate::line_column::Encoding;
        use expect_test::expect;
        use indoc::indoc;

        use qsc_ast::ast::{
            Expr, ExprKind, NodeId, Package, Path, PathKind, Stmt, StmtKind, TopLevelNode,
        };
        use qsc_data_structures::source::SourceMap;
        use qsc_data_structures::span::Span;
        use qsc_data_structures::target::Profile;
        use qsc_passes::PackageType;

        #[test]
        fn entry_expr_is_executed() {
            let source = indoc! { r#"
            namespace Test {
                @EntryPoint()
                operation Main() : Unit {
                    Message("hello there...")
                }
            }"#};

            let sources = SourceMap::new([("test".into(), source.into())], None);
            let (std_id, store) =
                crate::compile::package_store_with_stdlib(TargetCapabilityFlags::all());
            let mut interpreter = Interpreter::new(
                sources,
                PackageType::Exe,
                TargetCapabilityFlags::all(),
                LanguageFeatures::default(),
                store,
                &[(std_id, None)],
                Default::default(),
            )
            .expect("interpreter should be created");

            let (result, output) = entry(&mut interpreter);
            is_unit_with_output_eval_entry(&result, &output, "hello there...");
        }

        #[test]
        fn generated_generic_entry_reports_missing_type_arguments() {
            let source = "@EntryPoint() operation Main<'T>() : 'T { fail \"unreachable\" }";
            for profile in [Profile::Base, Profile::Unrestricted] {
                for package_type in [PackageType::Lib, PackageType::Exe] {
                    let (std_id, store) = crate::compile::package_store_with_stdlib(profile.into());
                    let errors = Interpreter::new(
                        SourceMap::new([("test".into(), source.into())], None),
                        package_type,
                        profile.into(),
                        LanguageFeatures::default(),
                        store,
                        &[(std_id, None)],
                        Default::default(),
                    )
                    .err()
                    .expect("generated generic entry must be rejected before evaluation");
                    assert_eq!(errors.len(), 1, "{profile:?}: {errors:?}");
                    assert_eq!(
                        errors[0].code().expect("diagnostic code").to_string(),
                        "Qdk.Qsc.EntryPoint.MissingTypeArguments"
                    );
                    let labels: Vec<_> = errors[0].labels().expect("entry source").collect();
                    assert_eq!(labels.len(), 1);
                    let span = labels[0].inner();
                    assert_eq!(&source[span.offset()..span.offset() + span.len()], "Main");
                    assert!(errors[0].source_code().is_some());
                }
            }
        }

        #[test]
        fn generated_nongeneric_entry_reports_source_located_user_failure() {
            let source = "@EntryPoint() operation Main() : Result { fail \"unreachable\"; }";
            for profile in [Profile::Base, Profile::Unrestricted] {
                for package_type in [PackageType::Lib, PackageType::Exe] {
                    let (std_id, store) = crate::compile::package_store_with_stdlib(profile.into());
                    let mut interpreter = Interpreter::new(
                        SourceMap::new([("test".into(), source.into())], None),
                        package_type,
                        profile.into(),
                        LanguageFeatures::default(),
                        store,
                        &[(std_id, None)],
                        Default::default(),
                    )
                    .unwrap_or_else(|errors| panic!("{profile:?}: {errors:?}"));
                    let (result, _) = entry(&mut interpreter);
                    let errors = result.expect_err("valid entry must reach its user failure");
                    assert!(
                        matches!(errors.as_slice(), [crate::interpret::Error::Eval(_)]),
                        "{profile:?}: {errors:?}"
                    );
                    assert_eq!(
                        errors[0].code().expect("diagnostic code").to_string(),
                        "Qdk.Qsc.Eval.UserFail"
                    );
                    let labels: Vec<_> = errors[0].labels().expect("failure source").collect();
                    assert_eq!(labels.len(), 1);
                    let contents = errors[0]
                        .source_code()
                        .expect("source-located failure")
                        .read_span(labels[0].inner(), 0, 0)
                        .expect("failure span");
                    assert!(
                        std::str::from_utf8(contents.data())
                            .expect("source text")
                            .contains("fail \"unreachable\"")
                    );
                }
            }
        }

        #[test]
        fn invalid_partial_application_should_fail_not_panic() {
            // Found via fuzzing, see #2363
            let source = "operation e(oracle:(w=>)){oracle=i(_)";
            let sources = SourceMap::new([("test".into(), source.into())], None);
            let (std_id, store) =
                crate::compile::package_store_with_stdlib(TargetCapabilityFlags::all());
            assert!(
                Interpreter::new(
                    sources,
                    PackageType::Exe,
                    TargetCapabilityFlags::all(),
                    LanguageFeatures::default(),
                    store,
                    &[(std_id, None)],
                    Default::default(),
                )
                .is_err(),
                "interpreter should fail with error"
            );
        }

        #[test]
        fn errors_returned_if_sources_do_not_match_profile() {
            let source = indoc! { r#"
            namespace A { operation Test() : Double { use q = Qubit(); mutable x = 1.0; if MResetZ(q) == One { set x = 2.0; } x } }"#};

            let sources = SourceMap::new([("test".into(), source.into())], Some("A.Test()".into()));
            let (std_id, store) =
                crate::compile::package_store_with_stdlib(TargetCapabilityFlags::all());
            let result = Interpreter::new(
                sources,
                PackageType::Exe,
                TargetCapabilityFlags::Adaptive | TargetCapabilityFlags::IntegerComputations,
                LanguageFeatures::default(),
                store,
                &[(std_id, None)],
                Default::default(),
            );

            match result {
                Ok(_) => panic!("Expected error, got interpreter."),
                Err(errors) => is_error(
                    &errors,
                    &expect![[r#"
                        cannot use a dynamic double value
                           [<entry>] [A.Test()]
                        cannot use a double value as an output
                           [<entry>] [A.Test()]
                        cannot use a dynamic double value
                           [test] [set x = 2.0]
                        cannot use a dynamic double value
                           [test] [x]
                    "#]],
                ),
            }
        }

        #[test]
        fn restricted_profile_struct_output_runs_after_fir_transforms() {
            // A struct/UDT output is only a valid restricted-profile output after
            // the FIR transform pipeline erases the UDT and decomposes it into a
            // tuple. The construction-time gate now validates the transformed
            // program (as codegen does), so this program must construct and run
            // without a false-positive `UseOfAdvancedOutput` rejection.
            let source = indoc! { r#"
            namespace Test {
                import Std.Intrinsic.*;
                import Std.Measurement.*;

                struct Data {
                    a : Result,
                    b : Int,
                }

                @EntryPoint()
                operation Main() : Data {
                    use q = Qubit();
                    H(q);
                    new Data { a = MResetZ(q), b = 3 }
                }
            }"#};

            let sources = SourceMap::new([("test".into(), source.into())], None);
            let (std_id, store) =
                crate::compile::package_store_with_stdlib(TargetCapabilityFlags::all());
            let mut interpreter = Interpreter::new(
                sources,
                PackageType::Exe,
                Profile::AdaptiveRI.into(),
                LanguageFeatures::default(),
                store,
                &[(std_id, None)],
                Default::default(),
            )
            .expect("interpreter should be created without a false-positive capability rejection");

            let (result, _output) = entry(&mut interpreter);
            match result {
                Ok(_) => {}
                Err(errors) => {
                    panic!("expected entry to run without a capability error, got {errors:?}")
                }
            }
        }

        #[test]
        fn restricted_profile_string_output_still_rejected() {
            // A String output is genuinely advanced and remains so after the FIR
            // transforms, so the construction-time gate must still reject it.
            let source = indoc! { r#"
            namespace Test {
                @EntryPoint()
                operation Main() : String {
                    "hello"
                }
            }"#};

            let sources = SourceMap::new([("test".into(), source.into())], None);
            let (std_id, store) =
                crate::compile::package_store_with_stdlib(TargetCapabilityFlags::all());
            let result = Interpreter::new(
                sources,
                PackageType::Exe,
                Profile::AdaptiveRI.into(),
                LanguageFeatures::default(),
                store,
                &[(std_id, None)],
                Default::default(),
            );

            match result {
                Ok(_) => panic!("expected a capability rejection for advanced String output"),
                Err(errors) => {
                    assert!(
                        errors
                            .iter()
                            .all(|error| matches!(error, crate::interpret::Error::Pass(_))),
                        "expected capability-check pass errors, got {errors:?}"
                    );
                    assert!(
                        errors
                            .iter()
                            .any(|error| format!("{error:?}").contains("UseOfAdvancedOutput")),
                        "expected an advanced-output capability diagnostic, got {errors:?}"
                    );
                }
            }
        }

        #[test]
        fn restricted_profile_resolvable_dynamic_callable_constructs_successfully() {
            // Construction runs transforms and capability analysis, not partial
            // evaluation. A loop-reassigned callable can remain unresolved at this
            // stage without rejecting the restricted AdaptiveRI program.
            let source = indoc! { r#"
            namespace Test {
                operation Foo(q : Qubit) : Unit {}
                operation Bar(q : Qubit) : Unit {}

                @EntryPoint()
                operation Main() : Unit {
                    use q = Qubit();
                    mutable f = Foo;
                    for _ in 0..2 {
                        f = Bar;
                    }
                    f(q);
                }
            }"#};

            let sources = SourceMap::new([("test".into(), source.into())], None);
            let (std_id, store) =
                crate::compile::package_store_with_stdlib(TargetCapabilityFlags::all());
            let result = Interpreter::new(
                sources,
                PackageType::Exe,
                Profile::AdaptiveRI.into(),
                LanguageFeatures::default(),
                store,
                &[(std_id, None)],
                Default::default(),
            );

            assert!(
                result.is_ok(),
                "expected the deferred, resolvable dynamic callable to construct cleanly, got {:?}",
                result.err()
            );
        }

        #[test]
        fn restricted_profile_entryless_library_does_not_panic() {
            // A PackageType::Lib package with no @EntryPoint/Main has no entry
            // expression. The FIR transform pipeline asserts (panics) on a missing
            // entry, so the construction-time gate must skip transforms and run RCA
            // on the original store. This path is reachable via the Python interop
            // layer, which constructs library interpreters under restricted targets.
            let source = indoc! { r#"
            namespace Test {
                import Std.Intrinsic.*;

                operation DoNothing() : Unit {
                    use q = Qubit();
                    H(q);
                }
            }"#};

            let sources = SourceMap::new([("test".into(), source.into())], None);
            let (std_id, store) =
                crate::compile::package_store_with_stdlib(TargetCapabilityFlags::all());
            let interpreter = Interpreter::new(
                sources,
                PackageType::Lib,
                Profile::AdaptiveRI.into(),
                LanguageFeatures::default(),
                store,
                &[(std_id, None)],
                Default::default(),
            );

            assert!(
                interpreter.is_ok(),
                "entry-less library construction should not panic and should pass RCA, got {:?}",
                interpreter.err()
            );
        }

        #[test]
        fn false_measured_guard_preserves_callable_and_skips_side_effects() {
            let mut interpreter = get_interpreter_with_capabilities(
                qsc_data_structures::target::Profile::AdaptiveRI.into(),
            );
            let (result, output) = line(
                &mut interpreter,
                r#"
                function Inc(n : Int) : Int { n + 1 }
                function Twice(n : Int) : Int { 2 * n }
                operation Main() : Int {
                    use q = Qubit();
                    mutable f = Inc;
                    let unused = (MResetZ(q) == One) and {
                        Message("must not execute"); set f = Twice; true
                    };
                    f(3)
                }
            "#,
            );
            is_only_value(&result, &output, &Value::unit());
            interpreter
                .qirgen("Main()")
                .map(|result| result.qir)
                .expect("inactive source QIR");
            interpreter.get_rir("Main()").expect("inactive RIR");
            let (result, output) = line(&mut interpreter, "Main()");
            is_only_value(&result, &output, &Value::Int(4));
        }

        #[test]
        fn entryless_library_accepts_measured_short_circuit_callable_reassignment() {
            let source = r#"
                namespace Test {
                    function Inc(n : Int) : Int { n + 1 }
                    function Twice(n : Int) : Int { 2 * n }
                    operation Select() : Int {
                        use q = Qubit();
                        X(q);
                        mutable f = Inc;
                        let unused = (MResetZ(q) == One) and {
                            Message("selected"); set f = Twice; true
                        };
                        f(3)
                    }
                }
            "#;
            let (std_id, store) =
                crate::compile::package_store_with_stdlib(TargetCapabilityFlags::all());
            let mut interpreter = Interpreter::new(
                SourceMap::new([("test".into(), source.into())], None),
                PackageType::Lib,
                Profile::AdaptiveRI.into(),
                LanguageFeatures::default(),
                store,
                &[(std_id, None)],
                Default::default(),
            )
            .unwrap_or_else(|errors| panic!("closed library callable: {errors:?}"));
            interpreter
                .qirgen("Test.Select()")
                .map(|result| result.qir)
                .expect("library QIR");
            let (result, output) = line(&mut interpreter, "Test.Select()");
            assert_eq!(result.expect("library simulation"), Value::Int(6));
            assert_eq!(output, "selected");
        }

        #[test]
        fn restricted_profile_entryless_library_reports_transform_removable_violation() {
            // Documents a known limitation of the entry-less path. An early `return`
            // inside a measurement-conditioned scope is a profile violation
            // (`ReturnWithinDynamicScope`) only before return-unification runs; once
            // an entry expression reaches this operation, the FIR transform pipeline
            // removes the violation and codegen accepts it. But an entry-less library
            // has no entry expression, so the construction-time gate cannot run the
            // transforms and instead runs RCA on the original store. The violation is
            // therefore reported as `Error::Pass` even though it would be removed once
            // the code is actually reachable.
            let source = indoc! { r#"
            namespace Test {
                import Std.Intrinsic.*;
                import Std.Measurement.*;

                operation DynBranch(q : Qubit) : Int {
                    use a = Qubit();
                    H(a);
                    if MResetZ(a) == One {
                        return 1;
                    }
                    return 2;
                }
            }"#};

            let sources = SourceMap::new([("test".into(), source.into())], None);
            let (std_id, store) =
                crate::compile::package_store_with_stdlib(TargetCapabilityFlags::all());
            let result = Interpreter::new(
                sources,
                PackageType::Lib,
                Profile::AdaptiveRI.into(),
                LanguageFeatures::default(),
                store,
                &[(std_id, None)],
                Default::default(),
            );

            match result {
                Ok(_) => panic!(
                    "expected the entry-less library to report the untransformed RCA violation"
                ),
                Err(errors) => {
                    assert!(
                        errors
                            .iter()
                            .all(|error| matches!(error, crate::interpret::Error::Pass(_))),
                        "expected capability-check pass errors, got {errors:?}"
                    );
                    assert!(
                        errors
                            .iter()
                            .any(|error| format!("{error:?}").contains("ReturnWithinDynamicScope")),
                        "expected a return-within-dynamic-scope diagnostic, got {errors:?}"
                    );
                }
            }
        }

        #[test]
        fn stdlib_members_can_be_accessed_from_sources() {
            let source = indoc! { r#"
            namespace Test {
                operation Main() : Unit {
                    Message("hello there...")
                }
            }"#};

            let sources = SourceMap::new([("test".into(), source.into())], None);
            let (std_id, store) =
                crate::compile::package_store_with_stdlib(TargetCapabilityFlags::all());
            let dependencies = &[(std_id, None)];
            let mut interpreter = Interpreter::new(
                sources,
                PackageType::Lib,
                TargetCapabilityFlags::all(),
                LanguageFeatures::default(),
                store,
                dependencies,
                Default::default(),
            )
            .expect("interpreter should be created");

            let (result, output) = line(&mut interpreter, "Test.Main()");
            is_unit_with_output(&result, &output, "hello there...");
        }

        #[test]
        fn members_from_namespaced_sources_are_in_context() {
            let source = indoc! { r#"
            namespace Test {
                function Hello() : String {
                    "hello there..."
                }

                operation Main() : String {
                    Hello()
                }
            }"#};

            let sources = SourceMap::new([("test".into(), source.into())], None);
            let store = crate::PackageStore::new(crate::compile::core());
            let mut interpreter = Interpreter::new(
                sources,
                PackageType::Lib,
                TargetCapabilityFlags::all(),
                LanguageFeatures::default(),
                store,
                &[],
                Default::default(),
            )
            .expect("interpreter should be created");

            let (result, output) = line(&mut interpreter, "Test.Hello()");
            is_only_value(
                &result,
                &output,
                &Value::String("hello there...".to_string().into()),
            );
            let (result, output) = line(&mut interpreter, "Test.Main()");
            is_only_value(
                &result,
                &output,
                &Value::String("hello there...".to_string().into()),
            );
        }

        #[test]
        fn multiple_files_are_loaded_from_sources_into_eval_context() {
            let sources: [(Arc<str>, Arc<str>); 2] = [
                (
                    "a.qs".into(),
                    r#"
            namespace Test {
                function Hello() : String {
                    "hello there..."
                }
            }"#
                    .into(),
                ),
                (
                    "b.qs".into(),
                    r#"
            namespace Test2 {
                open Test;
                @EntryPoint()
                operation Main() : String {
                    Hello();
                    Hello()
                }
            }"#
                    .into(),
                ),
            ];

            let sources = SourceMap::new(sources, None);
            let store = crate::PackageStore::new(crate::compile::core());
            let debugger = Debugger::new(
                sources,
                TargetCapabilityFlags::all(),
                Encoding::Utf8,
                LanguageFeatures::default(),
                store,
                &[],
            )
            .expect("debugger should be created");
            let bps = debugger.get_breakpoints("a.qs");
            assert_eq!(1, bps.len());
            let bps = debugger.get_breakpoints("b.qs");
            assert_eq!(2, bps.len());
        }

        #[test]
        fn debugger_simple_execution_succeeds() {
            let source = indoc! { r#"
            namespace Test {
                function Hello() : Unit {
                    Message("hello there...");
                }

                @EntryPoint()
                operation Main() : Unit {
                    Hello()
                }
            }"#};

            let sources = SourceMap::new([("test".into(), source.into())], None);
            let (std_id, store) =
                crate::compile::package_store_with_stdlib(TargetCapabilityFlags::all());
            let mut debugger = Debugger::new(
                sources,
                TargetCapabilityFlags::all(),
                Encoding::Utf8,
                LanguageFeatures::default(),
                store,
                &[(std_id, None)],
            )
            .expect("debugger should be created");
            let (result, output) = entry(&mut debugger.interpreter);
            is_unit_with_output_eval_entry(&result, &output, "hello there...");
        }

        #[test]
        fn debugger_execution_with_call_to_library_succeeds() {
            let source = indoc! { r#"
            namespace Test {
                import Std.Math.*;
                @EntryPoint()
                operation Main() : Int {
                    Binom(31, 7)
                }
            }"#};

            let sources = SourceMap::new([("test".into(), source.into())], None);
            let (std_id, store) =
                crate::compile::package_store_with_stdlib(TargetCapabilityFlags::all());
            let mut debugger = Debugger::new(
                sources,
                TargetCapabilityFlags::all(),
                Encoding::Utf8,
                LanguageFeatures::default(),
                store,
                &[(std_id, None)],
            )
            .expect("debugger should be created");
            let (result, output) = entry(&mut debugger.interpreter);
            is_only_value(&result, &output, &Value::Int(2_629_575));
        }

        #[test]
        fn debugger_execution_with_early_return_succeeds() {
            let source = indoc! { r#"
            namespace Test {
                import Std.Arrays.*;

                operation Max20(i : Int) : Int {
                    if (i > 20) {
                        return 20;
                    }
                    return i;
                }

                @EntryPoint()
                operation Main() : Int[] {
                    ForEach(Max20, [10, 20, 30, 40, 50])
                }
            }"#};

            let sources = SourceMap::new([("test".into(), source.into())], None);
            let (std_id, store) =
                crate::compile::package_store_with_stdlib(TargetCapabilityFlags::all());
            let mut debugger = Debugger::new(
                sources,
                TargetCapabilityFlags::all(),
                Encoding::Utf8,
                LanguageFeatures::default(),
                store,
                &[(std_id, None)],
            )
            .expect("debugger should be created");

            let (result, output) = entry(&mut debugger.interpreter);
            is_only_value(
                &result,
                &output,
                &Value::Array(
                    vec![
                        Value::Int(10),
                        Value::Int(20),
                        Value::Int(20),
                        Value::Int(20),
                        Value::Int(20),
                    ]
                    .into(),
                ),
            );
        }

        #[test]
        fn multiple_namespaces_are_loaded_from_sources_into_eval_context() {
            let source = indoc! { r#"
            namespace Test {
                function Hello() : String {
                    "hello there..."
                }
            }
            namespace Test2 {
                open Test;
                operation Main() : String {
                    Hello()
                }
            }"#};

            let sources = SourceMap::new([("test".into(), source.into())], None);
            let store = crate::PackageStore::new(crate::compile::core());
            let mut interpreter = Interpreter::new(
                sources,
                PackageType::Lib,
                TargetCapabilityFlags::all(),
                LanguageFeatures::default(),
                store,
                &[],
                Default::default(),
            )
            .expect("interpreter should be created");
            let (result, output) = line(&mut interpreter, "Test.Hello()");
            is_only_value(
                &result,
                &output,
                &Value::String("hello there...".to_string().into()),
            );
            let (result, output) = line(&mut interpreter, "Test2.Main()");
            is_only_value(
                &result,
                &output,
                &Value::String("hello there...".to_string().into()),
            );
        }

        #[test]
        fn runtime_error_from_stdlib() {
            let sources = SourceMap::new(
                [(
                    "test".into(),
                    "namespace Foo {
                        operation Bar(): Unit {
                            let x = -1;
                            use qs = Qubit[x];
                        }
                    }
                    "
                    .into(),
                )],
                Some("Foo.Bar()".into()),
            );

            let store = crate::PackageStore::new(crate::compile::core());
            let mut interpreter = Interpreter::new(
                sources,
                PackageType::Lib,
                TargetCapabilityFlags::all(),
                LanguageFeatures::default(),
                store,
                &[],
                Default::default(),
            )
            .expect("interpreter should be created");

            let (result, output) = entry(&mut interpreter);
            is_only_error(
                &result,
                &output,
                &expect![[r#"
                    runtime error: program failed: Cannot allocate qubit array with a negative length
                      explicit fail [qsharp-library-source:core/qir.qs] [fail "Cannot allocate qubit array with a negative length"]
                "#]],
            );
        }

        #[test]
        fn interpreter_returns_items_from_source() {
            let sources = SourceMap::new(
                [(
                    "test".into(),
                    "namespace A {
                        operation B(): Unit { }
                    }
                    "
                    .into(),
                )],
                Some("A.B()".into()),
            );

            let (std_id, store) =
                crate::compile::package_store_with_stdlib(TargetCapabilityFlags::all());
            let interpreter = Interpreter::new(
                sources,
                PackageType::Lib,
                TargetCapabilityFlags::all(),
                LanguageFeatures::default(),
                store,
                &[(std_id, None)],
                Default::default(),
            )
            .expect("interpreter should be created");

            let items = interpreter.source_globals();
            assert_eq!(1, items.len());
            expect![[r#"
                [
                    "A",
                ]
            "#]]
            .assert_debug_eq(&items[0].namespace);
            expect![[r#"
                "B"
            "#]]
            .assert_debug_eq(&items[0].name);
        }

        #[test]
        fn interpreter_can_be_created_from_ast() {
            let sources = SourceMap::new(
                [(
                    "test".into(),
                    "namespace A {
                        operation B(): Result {
                            use qs = Qubit[2];
                            X(qs[0]);
                            CNOT(qs[0], qs[1]);
                            let res = Measure([PauliZ, PauliZ], qs[...1]);
                            ResetAll(qs);
                            res
                        }
                    }
                    "
                    .into(),
                )],
                Some("A.B()".into()),
            );

            let (package_type, capabilities, language_features) = (
                PackageType::Lib,
                TargetCapabilityFlags::all(),
                LanguageFeatures::default(),
            );

            let mut store = crate::PackageStore::new(crate::compile::core());
            let dependencies = vec![(
                store.insert(crate::compile::std(&store, capabilities)),
                None,
            )];

            let (mut unit, errors) = crate::compile::compile(
                &store,
                &dependencies,
                sources,
                package_type,
                capabilities,
                language_features,
            );
            unit.expose();
            for e in &errors {
                eprintln!("{e:?}");
            }
            assert!(errors.is_empty(), "compilation failed: {}", errors[0]);
            let package_id = store.insert(unit);

            let mut interpreter = Interpreter::with_package_store(
                false,
                store,
                package_id,
                capabilities,
                language_features,
                &dependencies,
            )
            .expect("interpreter should be created");
            let (result, output) = entry(&mut interpreter);
            is_only_value(
                &result,
                &output,
                &Value::Result(qsc_eval::val::Result::Val(false)),
            );
        }

        #[test]
        fn ast_fragments_can_be_evaluated() {
            let sources = SourceMap::new(
                [(
                    "test".into(),
                    "namespace A {
                        operation B(): Result {
                            use qs = Qubit[2];
                            X(qs[0]);
                            CNOT(qs[0], qs[1]);
                            let res = Measure([PauliZ, PauliZ], qs[...1]);
                            ResetAll(qs);
                            res
                        }
                    }
                    "
                    .into(),
                )],
                None,
            );
            let (std_id, store) =
                crate::compile::package_store_with_stdlib(TargetCapabilityFlags::all());
            let mut interpreter = Interpreter::new(
                sources,
                PackageType::Lib,
                TargetCapabilityFlags::all(),
                LanguageFeatures::default(),
                store,
                &[(std_id, None)],
                Default::default(),
            )
            .expect("interpreter should be created");

            let package = get_package_for_call("A", "B");
            let (result, output) = fragment(&mut interpreter, "A.B()", package);
            is_only_value(
                &result,
                &output,
                &Value::Result(qsc_eval::val::Result::Val(false)),
            );
        }

        #[test]
        fn ast_fragments_evaluation_returns_runtime_errors() {
            let sources = SourceMap::new(
                [(
                    "test".into(),
                    "namespace A {
                        operation B(): Int {
                            42 / 0
                        }
                    }
                    "
                    .into(),
                )],
                None,
            );
            let (std_id, store) =
                crate::compile::package_store_with_stdlib(TargetCapabilityFlags::all());
            let mut interpreter = Interpreter::new(
                sources,
                PackageType::Lib,
                TargetCapabilityFlags::all(),
                LanguageFeatures::default(),
                store,
                &[(std_id, None)],
                Default::default(),
            )
            .expect("interpreter should be created");

            let package = get_package_for_call("A", "B");
            let (result, output) = fragment(&mut interpreter, "A.B()", package);
            is_only_error(
                &result,
                &output,
                &expect![[r#"
                    runtime error: division by zero
                      cannot divide by zero [test] [0]
                "#]],
            );
        }

        fn get_package_for_call(ns: &str, name: &str) -> crate::ast::Package {
            let args = Expr {
                id: NodeId::default(),
                span: Span::default(),
                kind: Box::new(ExprKind::Tuple(Box::new([]))),
            };
            let path = Path {
                id: NodeId::default(),
                span: Span::default(),
                segments: Some(
                    std::iter::once(qsc_ast::ast::Ident {
                        id: NodeId::default(),
                        span: Span::default(),
                        name: ns.into(),
                    })
                    .collect(),
                ),
                name: Box::new(qsc_ast::ast::Ident {
                    id: NodeId::default(),
                    span: Span::default(),
                    name: name.into(),
                }),
            };
            let path_expr = Expr {
                id: NodeId::default(),
                span: Span::default(),
                kind: Box::new(ExprKind::Path(PathKind::Ok(Box::new(path)))),
            };
            let expr = Expr {
                id: NodeId::default(),
                span: Span::default(),
                kind: Box::new(ExprKind::Call(Box::new(path_expr), Box::new(args))),
            };
            let stmt = Stmt {
                id: NodeId::default(),
                span: Span::default(),
                kind: Box::new(StmtKind::Expr(Box::new(expr))),
            };
            let top_level = TopLevelNode::Stmt(Box::new(stmt));
            Package {
                id: NodeId::default(),
                nodes: vec![top_level].into_boxed_slice(),
                entry: None,
            }
        }

        #[test]
        fn name_resolution_from_source_named_main_should_succeed() {
            let sources = SourceMap::new(
                [(
                    "Main".into(),
                    r#"function Foo() : Unit { Message("hello there..."); }"#.into(),
                )],
                None,
            );
            let (std_id, store) =
                crate::compile::package_store_with_stdlib(TargetCapabilityFlags::all());
            let mut interpreter = Interpreter::new(
                sources,
                PackageType::Lib,
                TargetCapabilityFlags::all(),
                LanguageFeatures::default(),
                store,
                &[(std_id, None)],
                Default::default(),
            )
            .expect("interpreter should be created");

            // Operations defined in Main.qs should also be visible with Main qualifier.
            let (result, output) = line(&mut interpreter, "Main.Foo()");
            is_unit_with_output(&result, &output, "hello there...");

            // Operations defined in Main.qs should be importable with fully qualified name.
            let (result, output) = line(&mut interpreter, "import Main.Foo;");
            is_only_value(&result, &output, &Value::unit());

            // After import the operation can be invoked without Main qualifier.
            let (result, output) = line(&mut interpreter, "Foo()");
            is_unit_with_output(&result, &output, "hello there...");
        }

        #[test]
        fn name_resolution_from_source_named_main_without_full_path_or_import_should_fail() {
            let sources = SourceMap::new(
                [(
                    "Main".into(),
                    r#"function Foo() : Unit { Message("hello there..."); }"#.into(),
                )],
                None,
            );
            let (std_id, store) =
                crate::compile::package_store_with_stdlib(TargetCapabilityFlags::all());
            let mut interpreter = Interpreter::new(
                sources,
                PackageType::Lib,
                TargetCapabilityFlags::all(),
                LanguageFeatures::default(),
                store,
                &[(std_id, None)],
                Default::default(),
            )
            .expect("interpreter should be created");

            // Operations defined in Main.qs should also be visible with Main qualifier.
            let (errors, _) = line(&mut interpreter, "Foo()");
            is_error(
                &errors.expect_err("line invocation should fail with error"),
                &expect![[r#"
                    name error: `Foo` not found
                       [line_0] [Foo]
                "#]],
            );
        }

        /// Found via fuzzing, see #2426 <https://github.com/microsoft/qdk/issues/2426>
        #[test]
        fn recursive_type_constraint_should_fail() {
            let sources = SourceMap::new(
                [(
                    "test".into(),
                    r#"operation a(){(foo,bar)->foo+bar=foo->foo"#.into(),
                )],
                None,
            );
            let (std_id, store) =
                crate::compile::package_store_with_stdlib(TargetCapabilityFlags::all());
            match Interpreter::new(
                sources,
                PackageType::Lib,
                TargetCapabilityFlags::all(),
                LanguageFeatures::default(),
                store,
                &[(std_id, None)],
                Default::default(),
            ) {
                Ok(_) => panic!("interpreter should fail with error"),
                Err(errors) => {
                    is_error(
                        &errors,
                        &expect![[r#"
                            syntax error: expected `:`, found `{`
                               [test] [{]
                            syntax error: expected `}`, found EOF
                               [test] []
                            type error: unsupported recursive type constraint
                               [test] [(foo,bar)->foo+bar]
                            type error: insufficient type information to infer type
                               [test] [foo+bar]
                        "#]],
                    );
                }
            }
        }

        /// Regression test for `MutableClosure` false positive compilation error which can happen
        /// if the same `PassContext` is reused to compile sources and for interactive compilation.
        #[test]
        fn valid_lambda_in_second_compilation_should_not_error() {
            let source = String::from(
                r#"
                    namespace Test {
                        function Add(a : Int, b : Int) : Int { a + b }
                        operation Seed() : Int {mutable m1 = 1; 0 }
                    }
                "#,
            );

            let sources = SourceMap::new([("test".into(), source.into())], None);
            let (std_id, store) =
                crate::compile::package_store_with_stdlib(TargetCapabilityFlags::all());
            let mut interpreter = Interpreter::new(
                sources,
                PackageType::Lib,
                TargetCapabilityFlags::all(),
                LanguageFeatures::default(),
                store,
                &[(std_id, None)],
                Default::default(),
            )
            .expect("interpreter should be created");

            let (result, output) = line(
                &mut interpreter,
                indoc! {r#"
                    operation Run() : Int {
                        let x = 1;
                        let f = r -> Test.Add(x, _)(r[0]);
                        f([1])
                    }
                "#},
            );
            is_only_value(&result, &output, &Value::unit());

            let (result, output) = line(&mut interpreter, "Run()");
            is_only_value(&result, &output, &Value::Int(2));
        }
    }

    // End-to-end evaluation of `break`/`continue` in every loop form, plus qubit
    // release regressions. These run the full default-pass pipeline, which
    // includes the loop normalization and unification desugar, and then simulate
    // the program, so each test exercises the flag desugar all the way to a
    // concrete runtime value. The qubit tests confirm that the desugar, which
    // introduces no real early exit, leaves natural end-of-block qubit release
    // intact for every `break`/`continue` configuration.
    mod loops_with_break_continue {
        use super::*;
        use expect_test::expect;
        use indoc::indoc;

        #[test]
        fn nested_ancestor_break_preserves_order_and_skips_consumer() {
            let mut interpreter = get_interpreter();
            let (result, output) = line(
                &mut interpreter,
                indoc! {"
                    function Identity(value : Int) : Int { value }
                    operation NestedAncestorBreak() : Int {
                        mutable trace = 0;
                        while true {
                            ({ trace = trace * 10 + 1; Identity })(
                                if true { trace = trace * 10 + 2; break } else { 3 }
                            );
                            trace = trace * 10 + 9;
                        }
                        trace
                    }
                "},
            );
            is_only_value(&result, &output, &Value::unit());
            let (result, output) = run(&mut interpreter, "NestedAncestorBreak()");
            is_only_value(&result, &output, &Value::Int(12));
        }

        #[test]
        fn nested_ancestor_continue_preserves_order_and_runs_next_iteration() {
            let mut interpreter = get_interpreter();
            let (result, output) = line(
                &mut interpreter,
                indoc! {"
                    function Identity(value : Int) : Int { value }
                    operation NestedAncestorContinue() : Int {
                        mutable trace = 0;
                        mutable iteration = 0;
                        while iteration < 2 {
                            iteration += 1;
                            ({ trace = trace * 10 + 1; Identity })(
                                if iteration == 1 { trace = trace * 10 + 2; continue } else { 3 }
                            );
                            trace = trace * 10 + 3;
                        }
                        trace
                    }
                "},
            );
            is_only_value(&result, &output, &Value::unit());
            let (result, output) = run(&mut interpreter, "NestedAncestorContinue()");
            is_only_value(&result, &output, &Value::Int(1213));
        }

        #[test]
        fn nested_candidate_in_untaken_branch_remains_conditional() {
            let mut interpreter = get_interpreter();
            let (result, output) = line(
                &mut interpreter,
                indoc! {"
                    function Identity(value : Int) : Int { value }
                    operation UntakenNestedCandidate() : Int {
                        mutable trace = 1;
                        while true {
                            Identity(if false {
                                trace = trace * 10 + 9;
                                if true { break } else { 2 }
                            } else { 3 });
                            break;
                        }
                        trace
                    }
                "},
            );
            is_only_value(&result, &output, &Value::unit());
            let (result, output) = run(&mut interpreter, "UntakenNestedCandidate()");
            is_only_value(&result, &output, &Value::Int(1));
        }

        #[test]
        fn range_struct_and_string_prefixes_preserve_runtime_order() {
            let mut interpreter = get_interpreter();
            let (result, output) = line(
                &mut interpreter,
                indoc! {r#"
                    struct Pair { First : Int, Second : Int }
                    operation ProjectedPrefixes() : Int {
                        mutable trace = 0;
                        mutable cond = false;
                        while true {
                            let range = { trace = trace * 10 + 1; 1 }
                                ..{ trace = trace * 10 + 2; 1 }
                                ..(if cond { break } else { 3 });
                            let pair = new Pair {
                                First = { trace = trace * 10 + 4; range.Start },
                                Second = if cond { break } else { 5 }
                            };
                            let text = $"{trace}:{pair.Second}";
                            if text == "124:5" { break; }
                        }
                        trace
                    }
                "#},
            );
            is_only_value(&result, &output, &Value::unit());
            let (result, output) = run(&mut interpreter, "ProjectedPrefixes()");
            is_only_value(&result, &output, &Value::Int(124));
        }

        #[test]
        fn break_in_qubit_initializer_skips_later_initializers() {
            let mut interpreter = get_interpreter();
            let (result, output) = line(
                &mut interpreter,
                indoc! {"
                    operation BreakInQubitInitializer() : Int {
                        mutable effects = 0;
                        for _ in 0..1 {
                            use (first, second) = (
                                Qubit[if true { break } else { 1 }],
                                Qubit[{ effects += 1; 1 }]
                            );
                        }
                        effects
                    }
                "},
            );
            is_only_value(&result, &output, &Value::unit());
            let (result, output) = run(&mut interpreter, "BreakInQubitInitializer()");
            is_only_value(&result, &output, &Value::Int(0));
        }

        #[test]
        fn continue_in_borrow_initializer_skips_later_initializers() {
            let mut interpreter = get_interpreter();
            let (result, output) = line(
                &mut interpreter,
                indoc! {"
                    operation ContinueInBorrowInitializer() : Int {
                        mutable effects = 0;
                        for i in 0..2 {
                            borrow (first, second) = (
                                Qubit[if i == 1 { continue } else { 1 }],
                                Qubit[{ effects += 2 ^ i; 1 }]
                            );
                        }
                        effects
                    }
                "},
            );
            is_only_value(&result, &output, &Value::unit());
            let (result, output) = run(&mut interpreter, "ContinueInBorrowInitializer()");
            is_only_value(&result, &output, &Value::Int(0b101));
        }

        #[test]
        fn for_range_accumulates_until_break() {
            let mut interpreter = get_interpreter();
            let (result, output) = line(
                &mut interpreter,
                indoc! {"
                    operation ForRangeBreak() : Int {
                        mutable total = 0;
                        for i in 0..10 {
                            if i == 5 {
                                break;
                            }
                            total += i;
                        }
                        total
                    }
                "},
            );
            is_only_value(&result, &output, &Value::unit());
            // Iterations i = 0..4 run before `break` at i == 5: 0+1+2+3+4 = 10.
            let (result, output) = run(&mut interpreter, "ForRangeBreak()");
            is_only_value(&result, &output, &Value::Int(10));
        }

        #[test]
        fn descending_for_range_break_stops_without_stepping() {
            let mut interpreter = get_interpreter();
            let (result, output) = line(
                &mut interpreter,
                indoc! {"
                    operation DescendingRangeBreak() : Int {
                        mutable total = 0;
                        for i in 5..-1..0 {
                            if i == 3 {
                                break;
                            }
                            total = total * 10 + i;
                        }
                        total
                    }
                "},
            );
            is_only_value(&result, &output, &Value::unit());
            let (result, output) = run(&mut interpreter, "DescendingRangeBreak()");
            is_only_value(&result, &output, &Value::Int(54));
        }

        #[test]
        fn descending_for_range_continue_still_steps() {
            let mut interpreter = get_interpreter();
            let (result, output) = line(
                &mut interpreter,
                indoc! {"
                    operation DescendingRangeContinue() : Int {
                        mutable total = 0;
                        for i in 5..-1..0 {
                            if i == 3 {
                                continue;
                            }
                            total = total * 10 + i;
                        }
                        total
                    }
                "},
            );
            is_only_value(&result, &output, &Value::unit());
            let (result, output) = run(&mut interpreter, "DescendingRangeContinue()");
            is_only_value(&result, &output, &Value::Int(54_210));
        }

        #[test]
        fn for_array_skips_with_continue() {
            let mut interpreter = get_interpreter();
            let (result, output) = line(
                &mut interpreter,
                indoc! {"
                    operation ForArrayContinue() : Int {
                        mutable total = 0;
                        for x in [1, 2, 3, 4, 5] {
                            if x % 2 == 0 {
                                continue;
                            }
                            total += x;
                        }
                        total
                    }
                "},
            );
            is_only_value(&result, &output, &Value::unit());
            // `continue` skips the even elements: 1 + 3 + 5 = 9.
            let (result, output) = run(&mut interpreter, "ForArrayContinue()");
            is_only_value(&result, &output, &Value::Int(9));
        }

        #[test]
        fn for_array_stops_with_break() {
            let mut interpreter = get_interpreter();
            let (result, output) = line(
                &mut interpreter,
                indoc! {"
                    operation ForArrayBreak() : Int {
                        mutable total = 0;
                        for x in [1, 2, 3, 4, 5] {
                            if x == 3 {
                                break;
                            }
                            total = total * 10 + x;
                        }
                        total
                    }
                "},
            );
            is_only_value(&result, &output, &Value::unit());
            let (result, output) = run(&mut interpreter, "ForArrayBreak()");
            is_only_value(&result, &output, &Value::Int(12));
        }

        #[test]
        fn while_counter_with_break() {
            let mut interpreter = get_interpreter();
            let (result, output) = line(
                &mut interpreter,
                indoc! {"
                    operation WhileBreak() : Int {
                        mutable i = 0;
                        mutable total = 0;
                        while i < 100 {
                            if total > 10 {
                                break;
                            }
                            total += i;
                            i += 1;
                        }
                        total
                    }
                "},
            );
            is_only_value(&result, &output, &Value::unit());
            // total grows 0,1,3,6,10,15; once it exceeds 10, at 15, the loop breaks.
            let (result, output) = run(&mut interpreter, "WhileBreak()");
            is_only_value(&result, &output, &Value::Int(15));
        }

        #[test]
        fn while_continue_rechecks_condition() {
            let mut interpreter = get_interpreter();
            let (result, output) = line(
                &mut interpreter,
                indoc! {"
                    operation WhileContinue() : Int {
                        mutable i = 0;
                        mutable total = 0;
                        while i < 5 {
                            i += 1;
                            if i % 2 == 0 {
                                continue;
                            }
                            total += i;
                        }
                        total
                    }
                "},
            );
            is_only_value(&result, &output, &Value::unit());
            let (result, output) = run(&mut interpreter, "WhileContinue()");
            is_only_value(&result, &output, &Value::Int(9));
        }

        #[test]
        fn repeat_until_with_continue_is_do_while() {
            let mut interpreter = get_interpreter();
            let (result, output) = line(
                &mut interpreter,
                indoc! {"
                    operation RepeatContinue() : Int {
                        mutable i = 0;
                        mutable total = 0;
                        repeat {
                            i += 1;
                            if i % 2 == 0 {
                                continue;
                            }
                            total += i;
                        } until i >= 5;
                        total
                    }
                "},
            );
            is_only_value(&result, &output, &Value::unit());
            // `continue` in `repeat` proceeds to the `until` check, like a do-while.
            // The odd values 1, 3, 5 accumulate before `until i >= 5` is satisfied.
            let (result, output) = run(&mut interpreter, "RepeatContinue()");
            is_only_value(&result, &output, &Value::Int(9));
        }

        #[test]
        fn repeat_break_skips_condition_and_fixup() {
            let mut interpreter = get_interpreter();
            let (result, output) = line(
                &mut interpreter,
                indoc! {"
                    operation RepeatBreak() : Int {
                        mutable i = 0;
                        mutable fixups = 0;
                        repeat {
                            i += 1;
                            if i == 3 {
                                break;
                            }
                        } until false
                        fixup {
                            fixups += 1;
                        }
                        i * 10 + fixups
                    }
                "},
            );
            is_only_value(&result, &output, &Value::unit());
            let (result, output) = run(&mut interpreter, "RepeatBreak()");
            is_only_value(&result, &output, &Value::Int(32));
        }

        #[test]
        fn nested_loops_break_affects_inner_only() {
            let mut interpreter = get_interpreter();
            let (result, output) = line(
                &mut interpreter,
                indoc! {"
                    operation NestedBreakInner() : Int {
                        mutable total = 0;
                        for i in 1..3 {
                            for j in 1..10 {
                                if j == 3 {
                                    break;
                                }
                                total += j;
                            }
                            total += 100;
                        }
                        total
                    }
                "},
            );
            is_only_value(&result, &output, &Value::unit());
            // The inner `break` exits only the inner loop: each of the 3 outer
            // iterations adds (1 + 2) + 100 = 103, so 3 * 103 = 309.
            let (result, output) = run(&mut interpreter, "NestedBreakInner()");
            is_only_value(&result, &output, &Value::Int(309));
        }

        #[test]
        fn mixed_nested_loops_keep_independent_control_targets() {
            let mut interpreter = get_interpreter();
            let (result, output) = line(
                &mut interpreter,
                indoc! {"
                    operation MixedNestedControl() : Int {
                        mutable outer = 0;
                        mutable total = 0;
                        while outer < 3 {
                            outer += 1;
                            for inner in 1..4 {
                                if inner == 2 {
                                    continue;
                                }
                                if inner == 4 {
                                    break;
                                }
                                total += inner;
                            }
                            if outer == 2 {
                                continue;
                            }
                            total += 10;
                        }
                        total
                    }
                "},
            );
            is_only_value(&result, &output, &Value::unit());
            let (result, output) = run(&mut interpreter, "MixedNestedControl()");
            is_only_value(&result, &output, &Value::Int(32));
        }

        #[test]
        fn outer_break_after_inner_loop_exits_outer_loop() {
            let mut interpreter = get_interpreter();
            let (result, output) = line(
                &mut interpreter,
                indoc! {"
                    operation OuterBreakAfterInner() : Int {
                        mutable outer = 0;
                        mutable total = 0;
                        while outer < 5 {
                            outer += 1;
                            for inner in 1..3 {
                                if inner == 2 {
                                    break;
                                }
                                total += inner;
                            }
                            if outer == 2 {
                                break;
                            }
                            total += 10;
                        }
                        total
                    }
                "},
            );
            is_only_value(&result, &output, &Value::unit());
            let (result, output) = run(&mut interpreter, "OuterBreakAfterInner()");
            is_only_value(&result, &output, &Value::Int(12));
        }

        #[test]
        fn nested_repeat_control_preserves_until_and_fixup_semantics() {
            let mut interpreter = get_interpreter();
            let (result, output) = line(
                &mut interpreter,
                indoc! {"
                    operation NestedRepeatControl() : Int {
                        mutable total = 0;
                        mutable fixups = 0;
                        for outer in 1..2 {
                            mutable inner = 0;
                            repeat {
                                inner += 1;
                                if outer == 1 and inner == 2 {
                                    continue;
                                }
                                if outer == 2 and inner == 2 {
                                    break;
                                }
                                total += 1;
                            } until inner >= 3
                            fixup {
                                fixups += 1;
                            }
                        }
                        total * 10 + fixups
                    }
                "},
            );
            is_only_value(&result, &output, &Value::unit());
            let (result, output) = run(&mut interpreter, "NestedRepeatControl()");
            is_only_value(&result, &output, &Value::Int(33));
        }

        #[test]
        fn nested_array_loops_keep_independent_indices_and_flags() {
            let mut interpreter = get_interpreter();
            let (result, output) = line(
                &mut interpreter,
                indoc! {"
                    operation NestedArrayControl() : Int {
                        mutable total = 0;
                        for outer in [1, 2, 3] {
                            for inner in [1, 2, 3, 4] {
                                if inner == 2 {
                                    continue;
                                }
                                if inner == 4 {
                                    break;
                                }
                                total += inner;
                            }
                            if outer == 2 {
                                break;
                            }
                            total += 100;
                        }
                        total
                    }
                "},
            );
            is_only_value(&result, &output, &Value::unit());
            let (result, output) = run(&mut interpreter, "NestedArrayControl()");
            is_only_value(&result, &output, &Value::Int(108));
        }

        #[test]
        fn three_level_nested_control_targets_each_owning_loop() {
            let mut interpreter = get_interpreter();
            let (result, output) = line(
                &mut interpreter,
                indoc! {"
                    operation ThreeLevelNestedControl() : Int {
                        mutable outer = 0;
                        mutable total = 0;
                        while outer < 4 {
                            outer += 1;
                            for middle in 1..3 {
                                mutable inner = 0;
                                repeat {
                                    inner += 1;
                                    if inner == 2 {
                                        continue;
                                    }
                                    if inner == 3 {
                                        break;
                                    }
                                    total += 1;
                                } until false;
                                if middle == 2 {
                                    continue;
                                }
                                if middle == 3 {
                                    break;
                                }
                                total += 10;
                            }
                            if outer == 2 {
                                continue;
                            }
                            if outer == 3 {
                                break;
                            }
                            total += 100;
                        }
                        total
                    }
                "},
            );
            is_only_value(&result, &output, &Value::unit());
            let (result, output) = run(&mut interpreter, "ThreeLevelNestedControl()");
            is_only_value(&result, &output, &Value::Int(139));
        }

        #[test]
        fn loop_mixing_return_and_break() {
            let mut interpreter = get_interpreter();
            let (result, output) = line(
                &mut interpreter,
                indoc! {"
                    operation ReturnAndBreak(threshold : Int) : Int {
                        mutable total = 0;
                        for i in 0..10 {
                            if i == 8 {
                                break;
                            }
                            total += i;
                            if total > threshold {
                                return total;
                            }
                        }
                        total
                    }
                "},
            );
            is_only_value(&result, &output, &Value::unit());
            // High threshold: `return` never fires, `break` at i == 8 leaves
            // total = 0+1+...+7 = 28, returned by the trailing expression.
            let (result, output) = run(&mut interpreter, "ReturnAndBreak(100)");
            is_only_value(&result, &output, &Value::Int(28));
            // Low threshold: `return` fires first, with total = 6 > 5 at i == 3.
            let (result, output) = run(&mut interpreter, "ReturnAndBreak(5)");
            is_only_value(&result, &output, &Value::Int(6));
        }

        #[test]
        fn break_skips_remaining_body_statements() {
            let mut interpreter = get_interpreter();
            let (result, output) = line(
                &mut interpreter,
                indoc! {"
                    operation BreakSkipsRest() : Int {
                        mutable total = 0;
                        for i in 0..10 {
                            total += 1;
                            if i == 3 {
                                break;
                            }
                            total += 100;
                        }
                        total
                    }
                "},
            );
            is_only_value(&result, &output, &Value::unit());
            // i = 0,1,2 each add 1 + 100 = 101; i = 3 adds 1 then breaks before the
            // guarded `set total += 100`, so 3*101 + 1 = 304.
            let (result, output) = run(&mut interpreter, "BreakSkipsRest()");
            is_only_value(&result, &output, &Value::Int(304));
        }

        #[test]
        fn continue_runs_loop_step_and_skips_rest() {
            let mut interpreter = get_interpreter();
            let (result, output) = line(
                &mut interpreter,
                indoc! {"
                    operation ContinueSkipsRest() : Int {
                        mutable total = 0;
                        for i in 0..4 {
                            total += 1;
                            if i % 2 == 0 {
                                continue;
                            }
                            total += 100;
                        }
                        total
                    }
                "},
            );
            is_only_value(&result, &output, &Value::unit());
            // All 5 iterations run `set total += 1`, since the loop step always
            // advances, but `continue` on even i skips `set total += 100`; it runs
            // only for i = 1 and i = 3: 5 + 2*100 = 205.
            let (result, output) = run(&mut interpreter, "ContinueSkipsRest()");
            is_only_value(&result, &output, &Value::Int(205));
        }

        #[test]
        fn qubit_use_inside_loop_body_with_break_releases() {
            let mut interpreter = get_interpreter();
            let (result, output) = line(
                &mut interpreter,
                indoc! {"
                    operation UseQInLoopBreak() : Int {
                        mutable count = 0;
                        for i in 0..5 {
                            use q = Qubit();
                            X(q);
                            Reset(q);
                            if i == 2 {
                                break;
                            }
                            count += 1;
                        }
                        count
                    }
                "},
            );
            is_only_value(&result, &output, &Value::unit());
            // Each iteration allocates, uses, resets, and releases its own qubit.
            // A clean run to 2 proves no double-release and no leak across `break`.
            let (result, output) = run(&mut interpreter, "UseQInLoopBreak()");
            is_only_value(&result, &output, &Value::Int(2));
        }

        #[test]
        fn qubit_use_inside_loop_body_with_continue_releases() {
            let mut interpreter = get_interpreter();
            let (result, output) = line(
                &mut interpreter,
                indoc! {"
                    operation UseQInLoopContinue() : Int {
                        mutable count = 0;
                        for i in 0..5 {
                            use q = Qubit();
                            X(q);
                            Reset(q);
                            if i % 2 == 0 {
                                continue;
                            }
                            count += 1;
                        }
                        count
                    }
                "},
            );
            is_only_value(&result, &output, &Value::unit());
            // All 6 iterations allocate/reset/release their qubit; `continue` skips
            // only the counter bump, incremented for odd i = 1,3,5 -> 3.
            let (result, output) = run(&mut interpreter, "UseQInLoopContinue()");
            is_only_value(&result, &output, &Value::Int(3));
        }

        #[test]
        fn qubit_use_outside_loop_with_break_releases() {
            let mut interpreter = get_interpreter();
            let (result, output) = line(
                &mut interpreter,
                indoc! {"
                    operation UseQOutsideLoopBreak() : Int {
                        use q = Qubit();
                        mutable steps = 0;
                        for x in 0..10 {
                            if x == 3 {
                                break;
                            }
                            steps += 1;
                        }
                        X(q);
                        let r = MResetZ(q);
                        steps + (r == One ? 100 | 0)
                    }
                "},
            );
            is_only_value(&result, &output, &Value::unit());
            // The loop breaks at x == 3, with steps = 3, and falls through to the
            // enclosing block; the outer qubit is used and released only after the
            // loop. Clean run: 3 + 100 = 103.
            let (result, output) = run(&mut interpreter, "UseQOutsideLoopBreak()");
            is_only_value(&result, &output, &Value::Int(103));
        }

        #[test]
        fn qubit_borrow_inside_loop_with_break_releases() {
            let mut interpreter = get_interpreter();
            let (result, output) = line(
                &mut interpreter,
                indoc! {"
                    operation BorrowInLoopBreak() : Int {
                        mutable count = 0;
                        for i in 0..5 {
                            borrow b = Qubit();
                            if i == 2 {
                                break;
                            }
                            count += 1;
                        }
                        count
                    }
                "},
            );
            is_only_value(&result, &output, &Value::unit());
            // The borrowed qubit is returned at the end of each loop body even on
            // the `break` iteration. Clean run to 2.
            let (result, output) = run(&mut interpreter, "BorrowInLoopBreak()");
            is_only_value(&result, &output, &Value::Int(2));
        }

        #[test]
        fn break_path_still_releases_qubit() {
            let mut interpreter = get_interpreter();
            let (result, output) = line(
                &mut interpreter,
                indoc! {"
                    operation BreakLeavesQubitDirty() : Unit {
                        for i in 0..5 {
                            use q = Qubit();
                            X(q);
                            if i == 2 {
                                break;
                            }
                            Reset(q);
                        }
                    }
                "},
            );
            is_only_value(&result, &output, &Value::unit());
            // On the `break` iteration the guarded `Reset(q)` is skipped, so the
            // qubit is still in |1> when end-of-block release fires. The release
            // therefore reports a non-zero qubit, proving release runs on the
            // `break` path rather than leaking the qubit.
            let (result, output) = run(&mut interpreter, "BreakLeavesQubitDirty()");
            is_only_error(
                &result,
                &output,
                &expect![[r#"
                    runtime error: Qubit0 released while not in |0⟩ state
                      Qubit0 [line_0] [use q = Qubit();]
                "#]],
            );
        }

        #[test]
        fn runtime_error_in_guarded_statement_points_at_user_statement() {
            let mut interpreter = get_interpreter();
            let (result, output) = line(
                &mut interpreter,
                indoc! {"
                    operation GuardedRuntimeError() : Int {
                        let data = [1, 2, 3];
                        mutable total = 0;
                        for i in 0..10 {
                            if i == 0 {
                                continue;
                            }
                            total = total + data[i];
                        }
                        total
                    }
                "},
            );
            is_only_value(&result, &output, &Value::unit());
            // `set total = total + data[i]` runs guarded after `continue`. At i == 3
            // the index is out of range; the runtime error points at the user
            // expression `data[i]`, not at the synthetic guard, which has no span.
            let (result, output) = run(&mut interpreter, "GuardedRuntimeError()");
            is_only_error(
                &result,
                &output,
                &expect![[r#"
                    runtime error: index out of range: 3
                      out of range [line_0] [i]
                "#]],
            );
        }

        #[test]
        fn operand_block_break_qubit_array_backed_is_sound() {
            let mut interpreter = get_interpreter();
            let (result, output) = line(
                &mut interpreter,
                indoc! {"
                    operation Foo(q : Qubit) : Int { 5 }
                    operation OperandBreakQubit() : Int {
                        use q = Qubit();
                        mutable total = 0;
                        for i in 0..10 {
                            total += Foo(if i == 2 { break } else { q });
                        }
                        total
                    }
                "},
            );
            is_only_value(&result, &output, &Value::unit());
            // The operand `if i == 2 { break } else { q }` is `Qubit`-typed and has
            // no classical default, so it is array-backed as `Qubit[]`. On i = 0, 1
            // it yields `q`, so `Foo(q) = 5` accumulates to 10. On i == 2 the break
            // fires: the temp holds the empty-array default `[]`, but the guarded
            // read `.operand_tmp_<id>[0]` is never evaluated, so no index-out-of-range
            // error occurs and the loop exits with total = 10. An unsound, unguarded
            // read would instead fault on `[][0]`.
            let (result, output) = run(&mut interpreter, "OperandBreakQubit()");
            is_only_value(&result, &output, &Value::Int(10));
        }

        #[test]
        fn operand_block_break_arrow_array_backed_is_sound() {
            let mut interpreter = get_interpreter();
            let (result, output) = line(
                &mut interpreter,
                indoc! {"
                    operation Flip(q : Qubit) : Unit { X(q); }
                    operation OperandBreakArrow() : Int {
                        use q = Qubit();
                        mutable count = 0;
                        for i in 0..10 {
                            (if i == 3 { break } else { Flip })(q);
                            Reset(q);
                            count += 1;
                        }
                        count
                    }
                "},
            );
            is_only_value(&result, &output, &Value::unit());
            // The callee operand `if i == 3 { break } else { Flip }` is arrow-typed
            // (`Qubit => Unit`), which has no classical default; it is array-backed
            // as `(Qubit => Unit)[]`. On i = 0, 1, 2 the operation runs and count
            // reaches 3; on i == 3 the break fires and the guarded call
            // `.operand_tmp_<id>[0](q)` on the empty-array temp is never evaluated,
            // so the loop exits with count = 3.
            let (result, output) = run(&mut interpreter, "OperandBreakArrow()");
            is_only_value(&result, &output, &Value::Int(3));
        }

        #[test]
        fn operand_block_break_udt_array_backed_is_sound() {
            let mut interpreter = get_interpreter();
            let (result, output) = line(
                &mut interpreter,
                indoc! {"
                    struct Boxed { Value : Int }
                    function Unbox(b : Boxed) : Int { b.Value }
                    operation OperandBreakUdt() : Int {
                        mutable total = 0;
                        for i in 0..10 {
                            total += Unbox(if i == 2 { break } else { new Boxed { Value = i + 1 } });
                        }
                        total
                    }
                "},
            );
            is_only_value(&result, &output, &Value::unit());
            // The operand `if i == 2 { break } else { new Boxed { Value = i + 1 } }`
            // is a user-defined type with no classical default; it is array-backed as
            // `Boxed[]`. On i = 0, 1 it unwraps to 1 and 2, so total = 3; on i == 2 the
            // break fires and the guarded read `.operand_tmp_<id>[0]` on the empty-array
            // temp is never evaluated, so the loop exits with total = 3.
            let (result, output) = run(&mut interpreter, "OperandBreakUdt()");
            is_only_value(&result, &output, &Value::Int(3));
        }

        #[test]
        fn operand_bare_break_skips_eager_consumer() {
            let mut interpreter = get_interpreter();
            let (result, output) = line(
                &mut interpreter,
                indoc! {r#"
                    operation Sink(x : Int) : Int { Message("BUG"); x }
                    operation BareOperandBreak() : Int {
                        mutable total = 0;
                        for i in 0..10 {
                            total += i;
                            if i == 2 {
                                total += Sink(break);
                            }
                        }
                        total
                    }
                "#},
            );
            is_only_value(&result, &output, &Value::unit());
            // The divergent operand `break` is hoisted out of `Sink(break)`, so the
            // eager consumer `Sink` never runs: iterations i = 0, 1, 2 accumulate
            // 0 + 1 + 2 = 3 before the break at i == 2 fires, and the guarded
            // `set total += Sink(...)`, which would emit "BUG", is skipped. An
            // unguarded rewrite would instead call `Sink(0)`, printing "BUG", and
            // leave total = 3 + 0. The empty output asserts `Sink` did not run.
            let (result, output) = run(&mut interpreter, "BareOperandBreak()");
            is_only_value(&result, &output, &Value::Int(3));
        }

        #[test]
        fn operand_bare_continue_skips_eager_consumer() {
            let mut interpreter = get_interpreter();
            let (result, output) = line(
                &mut interpreter,
                indoc! {r#"
                    operation Sink(x : Int) : Int { Message("BUG"); x }
                    operation BareOperandContinue() : Int {
                        mutable total = 0;
                        for i in 0..3 {
                            if i == 2 {
                                total += Sink(continue);
                            }
                            total += i;
                        }
                        total
                    }
                "#},
            );
            is_only_value(&result, &output, &Value::unit());
            // The divergent operand `continue` is hoisted out of `Sink(continue)`,
            // so `Sink` never runs. The inclusive range `0..3` iterates i = 0, 1,
            // 2, 3. On i == 2 the continue skips the rest of that iteration, both
            // the guarded `set total += Sink(...)` and the trailing `set total +=
            // i`, but does not exit the loop, so `set total += i` runs for i = 0,
            // 1, 3 -> 0 + 1 + 3 = 4. Unlike the break analogue, which would stop
            // the loop at total = 1, the loop continues. The empty output asserts
            // `Sink` did not run.
            let (result, output) = run(&mut interpreter, "BareOperandContinue()");
            is_only_value(&result, &output, &Value::Int(4));
        }

        #[test]
        fn operand_tuple_element_break_skips_consumer() {
            let mut interpreter = get_interpreter();
            let (result, output) = line(
                &mut interpreter,
                indoc! {r#"
                    operation Sink(x : Int) : Int { Message("BUG"); x }
                    operation TupleOperandBreak() : Int {
                        mutable total = 0;
                        for i in 0..10 {
                            total += i;
                            if i == 2 {
                                let (a, _) = (Sink(break), 0);
                                total += a;
                            }
                        }
                        total
                    }
                "#},
            );
            is_only_value(&result, &output, &Value::unit());
            // The `break` is buried in a tuple-element operand, `(Sink(break),
            // 0)`, whose value is destructured. The N-ary tuple lift hoists the
            // divergent operand, so the eager consumer `Sink` never runs and the
            // tuple is never built: iterations i = 0, 1, 2 accumulate 0 + 1 + 2 =
            // 3 before the break fires, and the guarded binding and its use are
            // skipped. The empty output asserts `Sink` did not run.
            let (result, output) = run(&mut interpreter, "TupleOperandBreak()");
            is_only_value(&result, &output, &Value::Int(3));
        }

        #[test]
        fn operand_array_element_continue_skips_consumer() {
            let mut interpreter = get_interpreter();
            let (result, output) = line(
                &mut interpreter,
                indoc! {r#"
                    operation Sink(x : Int) : Int { Message("BUG"); x }
                    operation ArrayOperandContinue() : Int {
                        mutable total = 0;
                        for i in 0..3 {
                            if i == 2 {
                                total += [Sink(continue), 0][0];
                            }
                            total += i;
                        }
                        total
                    }
                "#},
            );
            is_only_value(&result, &output, &Value::unit());
            // The `continue` is buried in an array-element operand nested inside
            // an index, `[Sink(continue), 0][0]`. The N-ary array lift hoists the
            // divergent operand, so `Sink` never runs and the array is never
            // built. On i == 2 the continue skips the rest of that iteration but
            // does not exit the loop, so `set total += i` runs for i = 0, 1, 3 ->
            // 0 + 1 + 3 = 4. The empty output asserts `Sink` did not run.
            let (result, output) = run(&mut interpreter, "ArrayOperandContinue()");
            is_only_value(&result, &output, &Value::Int(4));
        }

        #[test]
        fn operand_assign_break_retains_prior_value() {
            let mut interpreter = get_interpreter();
            let (result, output) = line(
                &mut interpreter,
                indoc! {"
                    operation AssignOperandBreak() : Int {
                        mutable x = 0;
                        for i in 0..10 {
                            x = i * 10;
                            if i == 2 {
                                x = break;
                            }
                        }
                        x
                    }
                "},
            );
            is_only_value(&result, &output, &Value::unit());
            // `set x = break` is hoisted so the assignment is guarded away on the
            // break iteration: x holds its pre-break value 20, from `set x = i * 10`
            // at i == 2, when the loop exits. An unguarded rewrite would assign the
            // classical default `set x = 0`, yielding 0 instead of 20.
            let (result, output) = run(&mut interpreter, "AssignOperandBreak()");
            is_only_value(&result, &output, &Value::Int(20));
        }

        #[test]
        fn operand_index_break_avoids_out_of_range() {
            let mut interpreter = get_interpreter();
            let (result, output) = line(
                &mut interpreter,
                indoc! {"
                    operation IndexOperandBreak() : Int {
                        let arr = [10, 20, 30];
                        mutable total = 0;
                        for i in 0..10 {
                            total += i;
                            if i == 2 {
                                total += arr[break];
                            }
                        }
                        total
                    }
                "},
            );
            is_only_value(&result, &output, &Value::unit());
            // `arr[break]` is only reached at i == 2, where the divergent index
            // `break` is hoisted so the array is never indexed: no out-of-range
            // read occurs regardless of `arr`'s contents. Iterations i = 0, 1, 2
            // accumulate 0 + 1 + 2 = 3 before the break, and the guarded
            // `set total += arr[break]` is skipped. (A bare `let y = arr[break];`
            // is instead an `AmbiguousTy` type error because the divergent index
            // result is unconstrained, so the index is exercised in a typed operand
            // slot here.)
            let (result, output) = run(&mut interpreter, "IndexOperandBreak()");
            is_only_value(&result, &output, &Value::Int(3));
        }

        #[test]
        fn operand_short_circuit_or_rhs_break_skips_consumer() {
            let mut interpreter = get_interpreter();
            let (result, output) = line(
                &mut interpreter,
                indoc! {r#"
                    operation SinkB(x : Int) : Bool { Message("BUG"); true }
                    operation ShortCircuitOrBreak() : Int {
                        mutable total = 0;
                        for i in 0..10 {
                            total += i;
                            if i == 2 {
                                if false or SinkB(break) {
                                    total += 1000;
                                }
                            }
                        }
                        total
                    }
                "#},
            );
            is_only_value(&result, &output, &Value::unit());
            // The `or` left operand is `false`, so the short-circuit reaches the
            // right operand `SinkB(break)`. The buried `break` is hoisted, since the
            // compound RHS is reshaped from `false or rhs` to `if false { true } else
            // { rhs }`, so it fires before `SinkB` runs. Iterations i = 0, 1, 2
            // accumulate 0 + 1 + 2 = 3, and the guarded `set total += 1000` is
            // skipped. A rewrite that evaluated the RHS eagerly would call `SinkB`,
            // printing "BUG"; the empty output asserts it did not run.
            let (result, output) = run(&mut interpreter, "ShortCircuitOrBreak()");
            is_only_value(&result, &output, &Value::Int(3));
        }

        #[test]
        fn operand_short_circuit_and_rhs_continue_skips_consumer() {
            let mut interpreter = get_interpreter();
            let (result, output) = line(
                &mut interpreter,
                indoc! {r#"
                    operation SinkB(x : Int) : Bool { Message("BUG"); true }
                    operation ShortCircuitAndContinue() : Int {
                        mutable total = 0;
                        for i in 0..3 {
                            if i == 2 {
                                if true and SinkB(continue) {
                                    total += 1000;
                                }
                            }
                            total += i;
                        }
                        total
                    }
                "#},
            );
            is_only_value(&result, &output, &Value::unit());
            // The `and` left operand is `true`, so the short-circuit reaches the
            // right operand `SinkB(continue)`. The buried `continue` is hoisted,
            // since the compound RHS is reshaped from `true and rhs` to
            // `if true { rhs } else { false }`, so it fires before `SinkB` runs. The
            // inclusive range `0..3` iterates i = 0, 1, 2, 3. On i == 2 the continue
            // skips the rest of that iteration, both the guarded `set total += 1000`
            // and the trailing `set total += i`, but does not exit the loop, so
            // `set total += i` runs for i = 0, 1, 3 -> 0 + 1 + 3 = 4. The empty
            // output asserts `SinkB` did not run.
            let (result, output) = run(&mut interpreter, "ShortCircuitAndContinue()");
            is_only_value(&result, &output, &Value::Int(4));
        }

        #[test]
        fn operand_return_nested_break_exits_loop() {
            let mut interpreter = get_interpreter();
            let (result, output) = line(
                &mut interpreter,
                indoc! {"
                    operation ReturnNestedBreak() : Int {
                        mutable total = 0;
                        for i in 0..10 {
                            total += i;
                            if i == 2 {
                                return { if i == 2 { break } else { 999 } };
                            }
                        }
                        total
                    }
                "},
            );
            is_only_value(&result, &output, &Value::unit());
            // The `break` is buried in a `return` operand. It is hoisted so it exits
            // the loop and falls through to the trailing `total`, rather than the
            // operation returning the block's else value 999. Iterations i = 0, 1, 2
            // accumulate 0 + 1 + 2 = 3 before the break at i == 2, so the operation
            // returns the post-loop total 3, not 999.
            let (result, output) = run(&mut interpreter, "ReturnNestedBreak()");
            is_only_value(&result, &output, &Value::Int(3));
        }

        #[test]
        fn operand_for_iterable_break_binds_to_outer_loop() {
            let mut interpreter = get_interpreter();
            let (result, output) = line(
                &mut interpreter,
                indoc! {r#"
                    operation SinkArr() : Int { Message("BUG"); 0 }
                    function Combine(head : Int[], tag : Int) : Int[] { head }
                    operation ForIterableBreak() : Int {
                        mutable total = 0;
                        for i in 0..10 {
                            total += i;
                            if i == 2 {
                                for j in Combine(if i == 2 { break } else { [10, 20, 30] }, SinkArr()) {
                                    total += 1000;
                                }
                            }
                        }
                        total
                    }
                "#},
            );
            is_only_value(&result, &output, &Value::unit());
            // The `break` is buried in the inner `for`'s iterable, which is evaluated
            // in the outer loop's scope, so the break binds to the outer loop. The
            // iterable's operands evaluate left to right: the hoisted `break` fires
            // before the sibling `SinkArr()` operand runs, so `SinkArr` (which would
            // print "BUG") never executes and the inner loop body never runs.
            // Iterations i = 0, 1, 2 accumulate 0 + 1 + 2 = 3 before the break exits
            // the outer loop. The empty output asserts `SinkArr` did not run.
            let (result, output) = run(&mut interpreter, "ForIterableBreak()");
            is_only_value(&result, &output, &Value::Int(3));
        }

        #[test]
        fn operand_core_udt_break_array_backed() {
            let mut interpreter = get_interpreter();
            let (result, output) = line(
                &mut interpreter,
                indoc! {"
                    function Fields(c : Complex) : Int {
                        (c.Real == 1.0 and c.Imag == 2.0) ? 1 | 0
                    }
                    operation CoreUdtOperandBreak() : Int {
                        mutable total = 0;
                        for i in 0..10 {
                            total += Fields(if i == 2 { break } else { Complex(1.0, 2.0) });
                        }
                        total
                    }
                "},
            );
            is_only_value(&result, &output, &Value::unit());
            // `Complex` is a core-library UDT defined in a different package, read
            // via the `c.Real` and `c.Imag` fields. The call-argument operand
            // `if i == 2 { break } else { Complex(1.0, 2.0) }` has no classical
            // default and is array-backed as `Complex[]`; array-backing needs only
            // the universal `[]` default, never a default of the foreign type, so
            // the cross-package operand is representable rather than rejected with
            // `UnsupportedType`. On i = 0, 1 the operand is `Complex(1.0, 2.0)`, so
            // `Fields` returns 1 and total reaches 2; on i == 2 the break fires
            // before the operand value is read and the guarded read of the temp
            // (`.operand_tmp_<id>[0]`) is skipped, so the loop exits with total = 2.
            // (A bare `let c = if i == 2 { break } else { Complex(1.0, 2.0) };` is
            // instead rejected, because that binding is handled in place by the loop
            // desugar, which needs a classical default of the foreign `Complex`
            // type; the array-backing that avoids the default only applies to a
            // call-argument operand, so the break is exercised in that slot here.)
            let (result, output) = run(&mut interpreter, "CoreUdtOperandBreak()");
            is_only_value(&result, &output, &Value::Int(2));
        }

        #[test]
        fn operand_compound_and_assign_break_skips_consumer() {
            let mut interpreter = get_interpreter();
            let (result, output) = line(
                &mut interpreter,
                indoc! {r#"
                    operation Sink(x : Bool) : Bool { Message("BUG: Sink ran"); x }
                    operation AndAssignBreak() : Int {
                        mutable total = 0;
                        mutable b = true;
                        for i in 0..10 {
                            total += i;
                            if i == 2 {
                                b and= Sink(break);
                            }
                        }
                        total
                    }
                "#},
            );
            is_only_value(&result, &output, &Value::unit());
            // The `break` is buried in the bare operand `Sink(break)` of a compound
            // short-circuit assignment `set b and= ...`. It is reshaped so the
            // assignment, along with `Sink`, is guarded by the divergence: the break
            // fires before `Sink` is called, so `Sink`, which would print "BUG",
            // never runs. Iterations i = 0, 1, 2 accumulate 0 + 1 + 2 = 3 before the
            // break exits the loop. The empty output asserts the eager consumer was
            // skipped.
            let (result, output) = run(&mut interpreter, "AndAssignBreak()");
            is_only_value(&result, &output, &Value::Int(3));
        }

        #[test]
        fn compound_and_assign_if_break_does_not_commit_default() {
            let mut interpreter = get_interpreter();
            let (result, output) = line(
                &mut interpreter,
                indoc! {"
                    operation AndAssignIfBreak() : Bool {
                        mutable keep = true;
                        while true {
                            keep and= if true { break } else { true };
                        }
                        keep
                    }
                "},
            );
            is_only_value(&result, &output, &Value::unit());
            let (result, output) = run(&mut interpreter, "AndAssignIfBreak()");
            is_only_value(&result, &output, &Value::Bool(true));
        }

        #[test]
        fn compound_and_assign_if_continue_does_not_commit_default() {
            let mut interpreter = get_interpreter();
            let (result, output) = line(
                &mut interpreter,
                indoc! {"
                    operation AndAssignIfContinue() : Bool {
                        mutable keep = true;
                        mutable iterations = 0;
                        while iterations < 1 {
                            set iterations += 1;
                            keep and= if true { continue } else { true };
                        }
                        keep
                    }
                "},
            );
            is_only_value(&result, &output, &Value::unit());
            let (result, output) = run(&mut interpreter, "AndAssignIfContinue()");
            is_only_value(&result, &output, &Value::Bool(true));
        }

        #[test]
        fn dead_break_in_scalar_assignop_rhs_ignores_pre_rhs_value() {
            let mut interpreter = get_interpreter();
            let (result, output) = line(
                &mut interpreter,
                indoc! {"
                    operation DeadBreakInScalarAssignOp() : Int {
                        mutable x = 10;
                        let go = false;
                        while true {
                            set x += {
                                set x = 20;
                                if go { break; }
                                5
                            };
                            break;
                        }
                        x
                    }
                "},
            );
            is_only_value(&result, &output, &Value::unit());
            let (result, output) = run(&mut interpreter, "DeadBreakInScalarAssignOp()");
            is_only_value(&result, &output, &Value::Int(25));
        }

        #[test]
        fn dead_continue_in_scalar_assignop_rhs_ignores_pre_rhs_value() {
            let mut interpreter = get_interpreter();
            let (result, output) = line(
                &mut interpreter,
                indoc! {"
                    operation DeadContinueInScalarAssignOp() : Int {
                        mutable x = 10;
                        mutable iterations = 0;
                        let go = false;
                        while iterations < 1 {
                            set iterations += 1;
                            set x += {
                                set x = 20;
                                if go { continue; }
                                5
                            };
                            set x += 100;
                        }
                        x
                    }
                "},
            );
            is_only_value(&result, &output, &Value::unit());
            let (result, output) = run(&mut interpreter, "DeadContinueInScalarAssignOp()");
            is_only_value(&result, &output, &Value::Int(125));
        }

        #[test]
        fn dead_break_in_array_assignop_rhs_uses_post_rhs_binding() {
            let mut interpreter = get_interpreter();
            let (result, output) = line(
                &mut interpreter,
                indoc! {"
                    operation DeadBreakInArrayAssignOp() : Int[] {
                        mutable xs = [1];
                        let go = false;
                        while true {
                            set xs += {
                                set xs = [2];
                                if go { break; }
                                [3]
                            };
                            break;
                        }
                        xs
                    }
                "},
            );
            is_only_value(&result, &output, &Value::unit());
            let (result, output) = run(&mut interpreter, "DeadBreakInArrayAssignOp()");
            is_only_value(
                &result,
                &output,
                &Value::Array(vec![Value::Int(2), Value::Int(3)].into()),
            );
        }

        #[test]
        fn dead_break_in_indexed_compound_rhs_uses_pre_rhs_element() {
            let mut interpreter = get_interpreter();
            let (result, output) = line(
                &mut interpreter,
                indoc! {"
                    operation DeadBreakInIndexedCompound() : Int {
                        mutable xs = [10];
                        let go = false;
                        while true {
                            set xs[0] += {
                                set xs w/= 0 <- 20;
                                if go { break; }
                                5
                            };
                            break;
                        }
                        xs[0]
                    }
                "},
            );
            is_only_value(&result, &output, &Value::unit());
            let (result, output) = run(&mut interpreter, "DeadBreakInIndexedCompound()");
            is_only_value(&result, &output, &Value::Int(15));
        }

        #[test]
        fn operand_compound_or_assign_continue_skips_consumer() {
            let mut interpreter = get_interpreter();
            let (result, output) = line(
                &mut interpreter,
                indoc! {r#"
                    operation Sink(x : Bool) : Bool { Message("BUG: Sink ran"); x }
                    operation OrAssignContinue() : Int {
                        mutable total = 0;
                        mutable b = false;
                        for i in 0..3 {
                            if i == 1 {
                                b or= Sink(continue);
                            }
                            total += i;
                        }
                        total
                    }
                "#},
            );
            is_only_value(&result, &output, &Value::unit());
            // `set b or= Sink(continue)` reaches its right operand because `b` is
            // false; the `continue` buried in the bare operand `Sink(continue)` is
            // reshaped so `Sink` is guarded and never runs, and the `continue` skips
            // the rest of the i = 1 iteration, `set total += 1`. Iterations i = 0, 2,
            // 3 accumulate 0 + 2 + 3 = 5. The empty output asserts `Sink` was skipped.
            let (result, output) = run(&mut interpreter, "OrAssignContinue()");
            is_only_value(&result, &output, &Value::Int(5));
        }

        #[test]
        fn let_rhs_break_core_udt_binding_supported() {
            let mut interpreter = get_interpreter();
            let (result, output) = line(
                &mut interpreter,
                indoc! {"
                    function Fields(c : Complex) : Int {
                        (c.Real == 1.0 and c.Imag == 2.0) ? 1 | 0
                    }
                    operation LetRhsBreakUdt() : Int {
                        mutable total = 0;
                        for i in 0..10 {
                            let c = if i == 2 { break } else { Complex(1.0, 2.0) };
                            total += Fields(c);
                        }
                        total
                    }
                "},
            );
            is_only_value(&result, &output, &Value::unit());
            // `let c : Complex = if i == 2 { break } else { Complex(1.0, 2.0) }`
            // binds a non-defaultable core-library UDT directly from an `if` whose
            // `then` branch is a `break`. The initializer is array-backed, stored as
            // `Complex[]` whose default is `[]`, and the binding is relocated into
            // the fall-through branch, so no `Complex` default is needed. On i = 0, 1
            // the binding is `Complex(1.0, 2.0)` and `Fields` returns 1, so total = 2;
            // on i == 2 the break exits the loop before `c` is bound.
            let (result, output) = run(&mut interpreter, "LetRhsBreakUdt()");
            is_only_value(&result, &output, &Value::Int(2));
        }

        #[test]
        fn let_rhs_break_qubit_binding_supported() {
            let mut interpreter = get_interpreter();
            let (result, output) = line(
                &mut interpreter,
                indoc! {"
                    operation Op(q : Qubit) : Unit { X(q); }
                    operation LetRhsBreakQubit() : Int {
                        use q = Qubit();
                        mutable count = 0;
                        for i in 0..10 {
                            let target = if i == 3 { break } else { q };
                            Op(target);
                            Reset(target);
                            count += 1;
                        }
                        count
                    }
                "},
            );
            is_only_value(&result, &output, &Value::unit());
            // `let target : Qubit = if i == 3 { break } else { q }` binds a
            // non-defaultable `Qubit` directly. The initializer is array-backed as
            // `Qubit[]` and the binding is relocated into the fall-through branch, so
            // on i = 0, 1, 2 `target` aliases `q`, `Op` runs, and count reaches 3; on
            // i == 3 the break exits before `target` is bound.
            let (result, output) = run(&mut interpreter, "LetRhsBreakQubit()");
            is_only_value(&result, &output, &Value::Int(3));
        }

        #[test]
        fn break_before_non_defaultable_let_binding_supported() {
            let mut interpreter = get_interpreter();
            let (result, output) = line(
                &mut interpreter,
                indoc! {"
                    function Fields(c : Complex) : Int { (c.Real == 1.0) ? 1 | 0 }
                    operation BreakBeforeLet() : Int {
                        mutable total = 0;
                        for i in 0..10 {
                            if i == 2 { break; }
                            let c = Complex(1.0, 2.0);
                            total += Fields(c);
                        }
                        total
                    }
                "},
            );
            is_only_value(&result, &output, &Value::unit());
            // A non-defaultable `let c : Complex` that follows a break in the same
            // block is relocated, along with the rest of the block, into the
            // fall-through branch, so it needs no `Complex` default. On i = 0, 1
            // `Fields` returns 1, so total = 2; on i == 2 the break exits before
            // `c` is bound.
            let (result, output) = run(&mut interpreter, "BreakBeforeLet()");
            is_only_value(&result, &output, &Value::Int(2));
        }

        #[test]
        fn discarded_value_block_break_supported() {
            let mut interpreter = get_interpreter();
            let (result, output) = line(
                &mut interpreter,
                indoc! {"
                    operation DiscardedValueBlockBreak() : Int {
                        mutable total = 0;
                        for i in 0..5 {
                            total += i;
                            { if i == 2 { break } else { Complex(1.0, 2.0) } };
                        }
                        total
                    }
                "},
            );
            is_only_value(&result, &output, &Value::unit());
            // A non-Unit block used as a statement with its result discarded, whose
            // `then` branch is a `break`, has no `Complex` default. Because the value
            // is discarded, its type is array-backed to `Complex[]` in place, so the
            // break desugars with the universal `[]` default and the block compiles.
            // On i = 0, 1 the discarded value is `Complex(1.0, 2.0)`; total reaches
            // 0 + 1 + 2 = 3 before the break at i == 2 exits the loop.
            let (result, output) = run(&mut interpreter, "DiscardedValueBlockBreak()");
            is_only_value(&result, &output, &Value::Int(3));
        }
    }

    mod seeds {
        use super::*;
        use crate::interpret::{CircuitEntryPoint, CircuitGenerationMethod, SimType};
        use qsc_circuit::TracerConfig;
        use qsc_eval::{backend::SparseSim, output::GenericReceiver};
        use rustc_hash::FxHashSet;

        /// Each shot measures 16 qubits in |+⟩ and draws a 40-bit integer, so shots that aren't
        /// reproductions of each other agree with negligible probability, whatever the seeds.
        const COINS: &str = "operation Coins() : (Result[], Int) { use qs = Qubit[16]; ApplyToEach(H, qs); (MResetEachZ(qs), Std.Random.DrawRandomInt(0, 1 <<< 40)) }";

        fn interpreter_with_seeds(seed: Option<u64>) -> Interpreter {
            let mut interpreter = get_interpreter();
            let (result, _) = line(&mut interpreter, COINS);
            result.expect("declaration should succeed");
            interpreter.set_quantum_seed(seed);
            interpreter.set_classical_seed(seed);
            interpreter
        }

        fn run_shots(
            interpreter: &mut Interpreter,
            expr: &str,
            seed: Option<u64>,
            shots: u64,
        ) -> Vec<Value> {
            let mut cursor = Cursor::new(Vec::<u8>::new());
            let mut receiver = CursorReceiver::new(&mut cursor);
            (0..shots)
                .map(|shot| {
                    // Later shots rerun the expression compiled by the first.
                    let expr = (shot == 0).then_some(expr);
                    interpreter
                        .run(
                            &mut receiver,
                            expr,
                            None,
                            None,
                            None,
                            seed,
                            shot,
                            SimType::Sparse,
                        )
                        .expect("run should succeed")
                })
                .collect()
        }

        fn invoke_shots(interpreter: &mut Interpreter, shots: u64) -> Vec<Value> {
            let mut cursor = Cursor::new(Vec::<u8>::new());
            let mut receiver = CursorReceiver::new(&mut cursor);
            let callable = interpreter
                .eval_fragments(&mut receiver, "Coins")
                .expect("callable should evaluate");
            (0..shots)
                .map(|shot| {
                    interpreter
                        .invoke_with_noise(
                            &mut receiver,
                            callable.clone(),
                            Value::unit(),
                            None,
                            None,
                            None,
                            None,
                            shot,
                            SimType::Sparse,
                        )
                        .expect("invoke should succeed")
                })
                .collect()
        }

        fn assert_distinct(values: &[Value]) {
            let distinct: FxHashSet<String> = values.iter().map(ToString::to_string).collect();
            assert_eq!(distinct.len(), values.len(), "values repeat: {values:?}");
        }

        #[test]
        fn shots_with_interpreter_seeds_differ_and_reproduce() {
            type Shots = fn(&mut Interpreter) -> Vec<Value>;
            let entries: [Shots; 2] = [
                |interpreter| run_shots(interpreter, "Coins()", None, 8),
                |interpreter| invoke_shots(interpreter, 8),
            ];
            for shots in entries {
                let first = shots(&mut interpreter_with_seeds(Some(42)));
                assert_distinct(&first);
                assert_eq!(first, shots(&mut interpreter_with_seeds(Some(42))));
            }
        }

        #[test]
        fn shots_with_a_run_seed_differ_reproduce_and_differ_from_nearby_seeds() {
            let shots =
                |seed| run_shots(&mut interpreter_with_seeds(None), "Coins()", Some(seed), 8);
            let first = shots(1);
            assert_distinct(&first);
            assert_eq!(first, shots(1));
            let mut both = first;
            both.extend(shots(2));
            assert_distinct(&both);
        }

        #[test]
        fn seeded_measurements_are_independent_of_classical_draws() {
            // Rotating by a uniformly random angle in [0, π/2] measures One with probability
            // 1/2 - 1/π. If the angle and the measurement share random numbers, it never does.
            const SHOTS: u32 = 1000;
            let results = run_shots(
                &mut interpreter_with_seeds(None),
                "{ use q = Qubit(); Ry(Std.Random.DrawRandomDouble(0.0, Std.Math.PI() / 2.0), q); MResetZ(q) }",
                Some(1),
                SHOTS.into(),
            );
            let ones = results
                .iter()
                .filter(|result| result.to_string() == "One")
                .count();
            let expected_probability = 0.5 - std::f64::consts::FRAC_1_PI;
            let expected = expected_probability * f64::from(SHOTS);
            let tolerance = 5.0 * (expected * (1.0 - expected_probability)).sqrt();
            let ones = f64::from(u32::try_from(ones).expect("count should fit in u32"));
            assert!(
                (ones - expected).abs() <= tolerance,
                "measured One in {ones} of {SHOTS} shots, expected about {expected}"
            );
        }

        #[test]
        fn evaluations_continue_the_classical_sequence() {
            let mut interpreter = get_interpreter();
            let mut draws = || {
                interpreter.set_classical_seed(Some(42));
                (0..3)
                    .map(|_| {
                        line(&mut interpreter, "Std.Random.DrawRandomInt(0, 1 <<< 40)")
                            .0
                            .expect("draw should succeed")
                    })
                    .collect::<Vec<_>>()
            };
            let first = draws();
            assert_distinct(&first);
            assert_eq!(first, draws());
        }

        #[test]
        fn evaluations_and_shots_draw_different_values() {
            let mut interpreter = get_interpreter();
            interpreter.set_classical_seed(Some(42));
            let expr = "Std.Random.DrawRandomInt(0, 1 <<< 40)";
            let eval_draw = line(&mut interpreter, expr).0.expect("draw should succeed");
            let shot_draw = run_shots(&mut interpreter, expr, None, 1)
                .pop()
                .expect("shot should produce a value");
            assert_ne!(eval_draw, shot_draw);
        }

        #[test]
        fn eval_entry_with_sim_shots_differ_and_reproduce() {
            let source = r#"
                namespace Test {
                    @EntryPoint()
                    operation Main() : (Result[], Int) {
                        use qs = Qubit[16];
                        ApplyToEach(H, qs);
                        (MResetEachZ(qs), Std.Random.DrawRandomInt(0, 1 <<< 40))
                    }
                }
            "#;
            let run = || {
                let capabilities = TargetCapabilityFlags::all();
                let (std_id, store) = crate::compile::package_store_with_stdlib(capabilities);
                let mut interpreter = Interpreter::new(
                    SourceMap::new([("test.qs".into(), source.into())], None),
                    PackageType::Exe,
                    capabilities,
                    LanguageFeatures::default(),
                    store,
                    &[(std_id, None)],
                    FxHashMap::default(),
                )
                .expect("interpreter should be created");
                interpreter.set_quantum_seed(Some(42));
                interpreter.set_classical_seed(Some(42));
                (0..4)
                    .map(|shot| {
                        let mut sink = std::io::sink();
                        let mut out = GenericReceiver::new(&mut sink);
                        interpreter
                            .eval_entry_with_sim(&mut SparseSim::new(), &mut out, shot)
                            .expect("entry point should succeed")
                    })
                    .collect::<Vec<_>>()
            };
            let first = run();
            assert_distinct(&first);
            assert_eq!(first, run());
        }

        #[test]
        fn simulated_circuits_follow_quantum_seed() {
            let mut interpreter = get_interpreter();
            let (result, _) = line(
                &mut interpreter,
                "operation Branches() : Unit { use t = Qubit(); for _ in 1..32 { use q = Qubit(); H(q); if MResetZ(q) == One { X(t); } else { Z(t); } } Reset(t); }",
            );
            result.expect("declaration should succeed");
            interpreter.set_quantum_seed(Some(42));

            let callable = line(&mut interpreter, "Branches")
                .0
                .expect("callable should evaluate");
            let config = TracerConfig {
                max_operations: TracerConfig::DEFAULT_MAX_OPERATIONS,
                max_loop_iterations: None,
                source_locations: false,
                group_by_scope: false,
                prune_classical_qubits: false,
            };
            let entries: [&dyn Fn() -> CircuitEntryPoint; 2] = [
                &|| CircuitEntryPoint::EntryExpr("Branches()".into()),
                &|| CircuitEntryPoint::Callable(callable.clone(), Value::unit()),
            ];
            for entry in entries {
                let first = interpreter
                    .circuit(entry(), CircuitGenerationMethod::Simulate, config)
                    .expect("circuit should succeed")
                    .to_string();
                assert!(first.contains(" X ") && first.contains(" Z "), "{first}");
                let second = interpreter
                    .circuit(entry(), CircuitGenerationMethod::Simulate, config)
                    .expect("circuit should succeed")
                    .to_string();
                assert_eq!(first, second);
            }
        }
    }
}
