// Copyright (c) Microsoft Corporation.
// Licensed under the MIT License.

//! This module contains the types and functions used to build the
//! data-interop layer between Python and Q#.

use crate::interpreter::{Closure, GlobalCallable, QSharpError, QasmError, check_callable_owner};

use super::{Pauli, Result};
use num_bigint::BigInt;
use pyo3::{
    IntoPyObjectExt,
    conversion::FromPyObject,
    exceptions::PyTypeError,
    prelude::*,
    types::{PyList, PyTuple},
};
use qsc::{
    fir::{self},
    hir::ty::{Prim, Ty},
    interpret::{self, Value},
};
use rustc_hash::FxHashMap;
use std::rc::Rc;

/// Instances of this enum represent a Q# type. This is used
/// to send the definitions of Q# UDTs defined by the user to Python
/// and creating equivalent Python dataclasses in `qdk.code.*`.
#[pyclass(from_py_object)]
#[derive(Clone)]
pub(super) enum TypeIR {
    Primitive(PrimitiveKind),
    Tuple(Vec<TypeIR>),
    Array(Vec<TypeIR>),
    Udt(UdtIR),
}

#[pymethods]
impl TypeIR {
    fn kind(&self) -> TypeKind {
        match self {
            Self::Primitive(_) => TypeKind::Primitive,
            Self::Tuple(_) => TypeKind::Tuple,
            Self::Array(_) => TypeKind::Array,
            Self::Udt(_) => TypeKind::Udt,
        }
    }

    fn unwrap_primitive(&self) -> PyResult<PrimitiveKind> {
        if let Self::Primitive(ty) = self {
            Ok(*ty)
        } else {
            Err(PyTypeError::new_err("type is not a primitive".to_string()))
        }
    }

    fn unwrap_tuple(&self) -> PyResult<Vec<TypeIR>> {
        if let Self::Tuple(ty) = self {
            Ok(ty.clone())
        } else {
            Err(PyTypeError::new_err("type is not a tuple".to_string()))
        }
    }

    fn unwrap_array(&self) -> PyResult<Vec<TypeIR>> {
        if let Self::Tuple(ty) = self {
            Ok(ty.clone())
        } else {
            Err(PyTypeError::new_err("type is not an array".to_string()))
        }
    }

    fn unwrap_udt(&self) -> PyResult<UdtIR> {
        if let Self::Udt(ty) = self {
            Ok(ty.clone())
        } else {
            Err(PyTypeError::new_err("type is not a UDT".to_string()))
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
#[pyclass(eq, eq_int, from_py_object, ord)]
pub(super) enum TypeKind {
    Primitive,
    Tuple,
    Array,
    Udt,
}

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
#[pyclass(eq, eq_int, from_py_object, ord)]
pub(super) enum PrimitiveKind {
    Bool,
    Int,
    Double,
    Complex,
    String,
    Pauli,
    Result,
}

#[pyclass(from_py_object)]
#[derive(Clone)]
pub(super) struct UdtIR {
    #[pyo3(get)]
    name: String,
    #[pyo3(get)]
    fields: Vec<(String, TypeIR)>,
}

/// This type is used to send objects from Python to Q#.
/// It is a `HashMap` to make it simple checking that the
/// objects have all the required fields to match the UDTs
/// they represent, without considering the order of the fields.
pub(super) type UdtFields = FxHashMap<String, Py<PyAny>>;

/// This type is used to send instances of UDTs from Q# to Python.
/// It is a `Vec` and not a `HashMap` to preserve the order of the fields,
/// since that results in a better user experience when printing the
/// objects in Python.
#[pyclass]
pub(super) struct UdtValue {
    #[pyo3(get)]
    name: String,
    #[pyo3(get)]
    fields: Vec<(String, Py<PyAny>)>,
}

#[pyclass(from_py_object)]
#[derive(Clone)]
pub(super) enum PrimitiveValue {
    Bool(bool),
    Int(i64),
    BigInt(BigInt),
    Double(f64),
    Complex(num_complex::Complex64),
    String(String),
    Result(Result),
    Pauli(Pauli),
}

/// UDT fields are stored recursively, this function flattens that structure
/// and returns a vector with all the fields. Errors if any of the fields
/// is anonymous.
pub(super) fn collect_udt_fields<'ctx, 'udt_def>(
    udt: &'udt_def qsc::hir::ty::Udt,
) -> PyResult<Vec<(Rc<str>, &'ctx Ty)>>
where
    'udt_def: 'ctx,
{
    let mut fields = Vec::new();
    collect_udt_fields_rec(&udt.name, &udt.definition, &mut fields)?;
    Ok(fields)
}

fn collect_udt_fields_rec<'ctx, 'udt_def>(
    udt_name: &str,
    udt_def: &'udt_def qsc::hir::ty::UdtDef,
    buffer: &mut Vec<(Rc<str>, &'ctx Ty)>,
) -> PyResult<()>
where
    'udt_def: 'ctx,
{
    match &udt_def.kind {
        qsc::hir::ty::UdtDefKind::Field(udt_field) => {
            if let Some(name) = udt_field.name.as_ref() {
                buffer.push((name.clone(), &udt_field.ty));
                Ok(())
            } else {
                Err(PyTypeError::new_err(format!(
                    "structs with anonymous fields are not supported: {udt_name}"
                )))
            }
        }
        qsc::hir::ty::UdtDefKind::Tuple(udt_defs) => {
            for udt_def in udt_defs {
                collect_udt_fields_rec(udt_name, udt_def, buffer)?;
            }
            Ok(())
        }
    }
}

/// Gets the type name of a Python object.
fn obj_type(py: Python, obj: &Py<PyAny>) -> PyResult<String> {
    Ok(obj.bind(py).get_type().name()?.to_string())
}

/// A wrapper around the `obj.extract::<T>` functionality that allows to return
/// user friendly errors when casting fails, similar to the Q# ones.
fn extract_obj<'py, 'obj, T>(py: Python<'py>, obj: &'obj Py<PyAny>, ty: &Ty) -> PyResult<T>
where
    T: FromPyObject<'obj, 'py>,
    'py: 'obj,
{
    match obj.extract::<T>(py) {
        Ok(val) => Ok(val),
        Err(err) => {
            let err = err.into();
            if err.is_instance_of::<PyTypeError>(py) {
                // If we have a type error, we return a friendly user error.
                Err(PyTypeError::new_err(format!(
                    "expected {}, found {}",
                    ty.display(),
                    obj_type(py, obj)?
                )))
            } else {
                // If we have other kind of errors (e.g.: an overflow error when
                // converting from a python int to a rust i64) we leave it as is.
                Err(err)
            }
        }
    }
}

/// Finds any Q# type recursively that does not support interop with Python, meaning our code cannot convert it back and forth
/// across the interop boundary.
pub(super) fn first_unsupported_interop_ty<'ctx, 'ty>(
    ctx: &'ctx interpret::Interpreter,
    ty: &'ty Ty,
    allow_any_primitive: bool,
) -> Option<String>
where
    'ty: 'ctx,
{
    match ty {
        Ty::Prim(prim_ty) => match prim_ty {
            Prim::Pauli
            | Prim::BigInt
            | Prim::Bool
            | Prim::Double
            | Prim::Int
            | Prim::String
            | Prim::Result => None,
            Prim::Qubit | Prim::Range | Prim::RangeTo | Prim::RangeFrom | Prim::RangeFull => {
                if allow_any_primitive {
                    None
                } else {
                    Some(ty.to_string())
                }
            }
        },
        Ty::Tuple(tup) => tup
            .iter()
            .find_map(|t| first_unsupported_interop_ty(ctx, t, allow_any_primitive)),
        Ty::Array(ty) => first_unsupported_interop_ty(ctx, ty, allow_any_primitive),
        Ty::Udt(_, res) => {
            let qsc::hir::Res::Item(item_id) = res else {
                panic!("Udt should be an item");
            };
            let (udt, _) = ctx.udt_ty_from_item_id(item_id);

            let Ok(fields) = collect_udt_fields(udt) else {
                return Some(ty.to_string());
            };

            for field in fields {
                if let Some(ty) = first_unsupported_interop_ty(ctx, field.1, allow_any_primitive) {
                    return Some(ty);
                }
            }

            None
        }
        Ty::Arrow(arrow) => {
            // Callable inputs/outputs stay inside Q#, so primitive interop restrictions
            // do not apply there. Remaining type parameters are still rejected: a
            // checked generic instance is supported, an uninstantiated declaration is not.
            if let Some(ty) = first_unsupported_interop_ty(ctx, &arrow.input.borrow(), true) {
                return Some(ty);
            }
            if let Some(ty) = first_unsupported_interop_ty(ctx, &arrow.output.borrow(), true) {
                return Some(ty);
            }
            None
        }
        Ty::Infer(..) | Ty::Param { .. } | Ty::Err => Some(ty.to_string()),
    }
}

/// Given a type, convert a Python object into a Q# value of that type. This will recur through tuples and arrays,
/// and will return an error if the type is not supported or the object cannot be converted.
/// Opaque callable ownership is checked before resolving its interpreter-local type IDs.
/// Arrow positions validate the instantiated signature, including callable kind,
/// nominal identities, and required functors. Scalar Python coercions are not
/// applied within those signatures; conversion does not infer generic arguments.
pub(super) fn pyobj_to_value(
    ctx: &interpret::Interpreter,
    py: Python,
    obj: &Py<PyAny>,
    ty: &Ty,
    callable_owner: &Rc<()>,
) -> PyResult<Value> {
    match ty {
        Ty::Prim(prim_ty) => match prim_ty {
            Prim::Bool => Ok(Value::Bool(extract_obj::<bool>(py, obj, ty)?)),
            Prim::Int => Ok(Value::Int(extract_obj::<i64>(py, obj, ty)?)),
            Prim::BigInt => Ok(Value::BigInt(Rc::new(extract_obj::<BigInt>(py, obj, ty)?))),
            Prim::Double => Ok(Value::Double(extract_obj::<f64>(py, obj, ty)?)),
            Prim::String => Ok(Value::String(extract_obj::<String>(py, obj, ty)?.into())),
            Prim::Result => {
                let result_value = extract_obj::<Result>(py, obj, ty)?;
                if matches!(result_value, Result::Loss) {
                    return Err(PyTypeError::new_err("input Result value cannot be `Loss`"));
                }
                Ok(Value::Result(result_value.into()))
            }
            Prim::Pauli => Ok(Value::Pauli(extract_obj::<Pauli>(py, obj, ty)?.into())),
            Prim::Qubit | Prim::Range | Prim::RangeTo | Prim::RangeFrom | Prim::RangeFull => {
                unimplemented!("primitive input type: {prim_ty:?}")
            }
        },
        Ty::Tuple(tup) => {
            let objs = extract_obj::<Vec<Py<PyAny>>>(py, obj, ty)?;

            if tup.len() != objs.len() {
                return Err(PyTypeError::new_err(format!(
                    "mismatched tuple arity: expected {}, found {}",
                    tup.len(),
                    objs.len()
                )));
            }
            let mut tuple = Vec::new();
            for (obj, ty) in objs.iter().zip(tup) {
                tuple.push(pyobj_to_value(ctx, py, obj, ty, callable_owner)?);
            }
            Ok(Value::tuple(tuple.into(), None))
        }
        Ty::Array(ty) => {
            let objs = extract_obj::<Vec<Py<PyAny>>>(py, obj, ty)?;
            let ty = &**ty;
            let mut array = Vec::new();
            for obj in &objs {
                array.push(pyobj_to_value(ctx, py, obj, ty, callable_owner)?);
            }
            Ok(Value::Array(array.into()))
        }
        Ty::Udt(_, res) => pyobj_to_udt(ctx, py, obj, ty, res, callable_owner),
        Ty::Arrow(..) => {
            if let Ok(callable) = extract_obj::<GlobalCallable>(py, obj, ty) {
                check_callable_owner(&callable.1, callable_owner)?;
                let callable_val = callable.0;
                check_callable_types(ctx, &callable_val, ty)?;
                return Ok(callable_val);
            }
            if let Ok(callable) = extract_obj::<Closure>(py, obj, ty) {
                check_callable_owner(&callable.1, callable_owner)?;
                let callable_val = callable.0;
                check_callable_types(ctx, &callable_val, ty)?;
                return Ok(callable_val);
            }
            Err(PyTypeError::new_err(format!(
                "expected a callable, found {}",
                obj_type(py, obj)?
            )))
        }
        _ => unimplemented!("input type: {ty}"),
    }
}

fn check_callable_types(
    ctx: &interpret::Interpreter,
    callable_val: &Value,
    expected: &Ty,
) -> PyResult<()> {
    let arrow = ctx
        .callable_arrow(callable_val)
        .map_err(|error| PyTypeError::new_err(error.to_string()))?
        .ok_or(QSharpError::new_err("callable not found"))?;
    if let Some(ty) = first_unsupported_interop_ty(ctx, &arrow.input.borrow(), true) {
        Err(QSharpError::new_err(format!(
            "unsupported input type: `{ty}`"
        )))
    } else if let Some(ty) = first_unsupported_interop_ty(ctx, &arrow.output.borrow(), true) {
        Err(QSharpError::new_err(format!(
            "unsupported output type: `{ty}`"
        )))
    } else {
        let actual = Ty::Arrow(Rc::new(arrow));
        if callable_type_accepts(expected, &actual) {
            Ok(())
        } else {
            Err(PyTypeError::new_err(format!(
                "incompatible callable type: expected `{}`, found `{}`",
                expected.display(),
                actual.display(),
            )))
        }
    }
}

/// Signature compatibility does not use Python's primitive value coercions.
/// Inputs are contravariant, outputs covariant, and available functors must include
/// those required by the receiving type. Non-arrow leaves retain nominal equality.
fn callable_type_accepts(expected: &Ty, actual: &Ty) -> bool {
    match (expected, actual) {
        (Ty::Arrow(expected), Ty::Arrow(actual)) => {
            // ISSUE #4222: Python callable inputs skip functor validation
            // Uncomment these two lines and the third below once the corresponding qdk-chemistry fix has shipped
            // let required = expected.functors.borrow().expect_value("resolved functors");
            // let available = actual.functors.borrow().expect_value("resolved functors");
            expected.kind == actual.kind
                // && available.intersect(&required) == required
                && callable_type_accepts(&actual.input.borrow(), &expected.input.borrow())
                && callable_type_accepts(&expected.output.borrow(), &actual.output.borrow())
        }
        (Ty::Array(expected), Ty::Array(actual)) => callable_type_accepts(expected, actual),
        (Ty::Tuple(expected), Ty::Tuple(actual)) => {
            expected.len() == actual.len()
                && expected
                    .iter()
                    .zip(actual)
                    .all(|(expected, actual)| callable_type_accepts(expected, actual))
        }
        (Ty::Udt(_, expected), Ty::Udt(_, actual)) => expected == actual,
        _ => expected == actual,
    }
}

fn pyobj_to_udt(
    ctx: &interpret::Interpreter,
    py: Python,
    obj: &Py<PyAny>,
    ty: &Ty,
    res: &qsc::hir::Res,
    callable_owner: &Rc<()>,
) -> PyResult<Value> {
    let qsc::hir::Res::Item(item_id) = res else {
        panic!("Udt should be an item");
    };
    let (udt, kind) = ctx.udt_ty_from_item_id(item_id);

    match kind {
        interpret::UdtKind::Angle => {
            let angle = extract_obj::<f64>(py, obj, ty)?;
            let angle = qsc::openqasm::stdlib::angle::Angle::from_f64_maybe_sized(angle, None);
            let value = i64::try_from(angle.value)
                .expect("angles built with `None` size have at most 53 bits");
            let size = i64::from(angle.size);
            Ok(Value::tuple(
                Rc::new([Value::Int(value), Value::Int(size)]),
                Some(Rc::new(ctx.get_angle_id())),
            ))
        }
        interpret::UdtKind::Complex => {
            let val = extract_obj::<num_complex::Complex64>(py, obj, ty)?;
            Ok(Value::tuple(
                Rc::new([Value::Double(val.re), Value::Double(val.im)]),
                Some(Rc::new(ctx.get_complex_id())),
            ))
        }
        interpret::UdtKind::Udt => {
            let udt_fields = extract_obj::<UdtFields>(py, obj, ty)?;

            let mut tuple = Vec::new();
            for (name, ty) in collect_udt_fields(udt)? {
                let Some(value) = udt_fields.get(&*name) else {
                    return Err(PyTypeError::new_err(format!(
                        "missing field {} in {}",
                        name, udt.name,
                    )));
                };
                tuple.push(pyobj_to_value(ctx, py, value, ty, callable_owner)?);
            }
            Ok(Value::tuple(tuple.into(), None))
        }
    }
}

pub(super) fn type_ir_from_qsharp_ty(ctx: &interpret::Interpreter, ty: &Ty) -> Option<TypeIR> {
    match ty {
        Ty::Prim(prim) => {
            let prim = match prim {
                Prim::Bool => PrimitiveKind::Bool,
                Prim::Int | Prim::BigInt => PrimitiveKind::Int,
                Prim::Double => PrimitiveKind::Double,
                Prim::String => PrimitiveKind::String,
                Prim::Pauli => PrimitiveKind::Pauli,
                Prim::Result => PrimitiveKind::Result,
                Prim::Qubit | Prim::Range | Prim::RangeTo | Prim::RangeFrom | Prim::RangeFull => {
                    return None;
                }
            };
            Some(TypeIR::Primitive(prim))
        }
        Ty::Array(ty) => Some(TypeIR::Array(vec![type_ir_from_qsharp_ty(ctx, ty)?])),
        Ty::Tuple(items) => {
            let mut tuple = Vec::new();
            for item in items {
                tuple.push(type_ir_from_qsharp_ty(ctx, item)?);
            }
            Some(TypeIR::Tuple(tuple))
        }
        Ty::Udt(name, res) => {
            let qsc::hir::Res::Item(item_id) = res else {
                panic!("Udt should be an item");
            };
            let (udt, kind) = ctx.udt_ty_from_item_id(item_id);

            match kind {
                interpret::UdtKind::Angle => Some(TypeIR::Primitive(PrimitiveKind::Double)),
                interpret::UdtKind::Complex => Some(TypeIR::Primitive(PrimitiveKind::Complex)),
                interpret::UdtKind::Udt => {
                    let udt_fields = collect_udt_fields(udt).ok()?;
                    let mut fields = Vec::new();

                    for (name, ty) in udt_fields {
                        fields.push((name.to_string(), type_ir_from_qsharp_ty(ctx, ty)?));
                    }

                    Some(TypeIR::Udt(UdtIR {
                        name: name.to_string(),
                        fields,
                    }))
                }
            }
        }
        Ty::Param { .. } | Ty::Infer(..) | Ty::Arrow(..) | Ty::Err => None,
    }
}

pub(crate) fn value_to_pyobj(
    ctx: &interpret::Interpreter,
    py: Python,
    value: &Value,
    callable_owner: &Rc<()>,
) -> PyResult<Py<PyAny>> {
    match value {
        Value::Int(val) => val.into_py_any(py),
        Value::BigInt(val) => val.as_ref().into_py_any(py),
        Value::Double(val) => val.into_py_any(py),
        Value::Bool(val) => val.into_py_any(py),
        Value::String(val) => val.as_ref().into_py_any(py),
        Value::Result(val) => {
            let val = match val {
                qsc::interpret::Result::Id(_) => {
                    panic!("unexpected Result::Id in typed_value_to_value_ir")
                }
                qsc::interpret::Result::Val(true) => Result::One,
                qsc::interpret::Result::Val(false) => Result::Zero,
                qsc::interpret::Result::Loss => Result::Loss,
            };
            val.into_py_any(py)
        }
        Value::Pauli(val) => {
            let val = match val {
                fir::Pauli::I => Pauli::I,
                fir::Pauli::X => Pauli::X,
                fir::Pauli::Y => Pauli::Y,
                fir::Pauli::Z => Pauli::Z,
            };
            val.into_py_any(py)
        }
        Value::Tuple(value) => {
            let values = &value.values;
            match &value.udt {
                None => {
                    let mut tuple = Vec::new();
                    for val in values.iter() {
                        tuple.push(value_to_pyobj(ctx, py, val, callable_owner)?);
                    }

                    // Special case Value::UNIT maps to None.
                    if tuple.is_empty() {
                        Ok(py.None())
                    } else {
                        PyTuple::new(py, tuple)?.into_py_any(py)
                    }
                }
                Some(store_item_id) => {
                    let (udt, kind) = ctx.udt_ty_from_store_item_id(**store_item_id);

                    match kind {
                        interpret::UdtKind::Angle => {
                            let value = values[0].clone().unwrap_int();
                            let size = values[1].clone().unwrap_int();
                            let value = u64::try_from(value).expect("value should fit in u64");
                            let size = u32::try_from(size).expect("size should fit in u32");
                            let angle = qsc::openqasm::stdlib::angle::Angle::new(value, size);
                            let angle: f64 = angle.try_into().map_err(|_| {
                                QasmError::new_err("failed to cast angle to 64-bit float")
                            })?;
                            angle.into_py_any(py)
                        }
                        interpret::UdtKind::Complex => {
                            let re = values[0].clone().unwrap_double();
                            let im = values[1].clone().unwrap_double();
                            let val = num_complex::Complex { re, im };
                            val.into_py_any(py)
                        }
                        interpret::UdtKind::Udt => {
                            let ty_fields = collect_udt_fields(udt)?;
                            let mut fields = Vec::new();
                            for (value, (name, _)) in values.iter().zip(ty_fields) {
                                fields.push((
                                    name.to_string(),
                                    value_to_pyobj(ctx, py, value, callable_owner)?,
                                ));
                            }
                            UdtValue {
                                name: udt.name.to_string(),
                                fields,
                            }
                            .into_py_any(py)
                        }
                    }
                }
            }
        }
        Value::Array(values) => {
            let mut array = Vec::with_capacity(values.len());
            for val in values.iter() {
                array.push(value_to_pyobj(ctx, py, val, callable_owner)?);
            }
            PyList::new(py, array)?.into_py_any(py)
        }
        Value::Global(..) | Value::GlobalWithArgs(..) => {
            let callable = GlobalCallable::new(value.clone(), callable_owner);
            callable.into_py_any(py)
        }
        Value::Closure(..) => {
            let closure = Closure::new(value.clone(), callable_owner);
            closure.into_py_any(py)
        }
        Value::Qubit(..) | Value::Range(..) | Value::Var(..) => {
            format!("<{}> {}", value.type_name(), value).into_py_any(py)
        }
    }
}
