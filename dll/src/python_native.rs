//! Native Python values for the C-ABI collections of the Python binding.
//!
//! The generated binding gives no class to an `Option*`, `*Vec`, `*VecSlice` or `Result*` type. The
//! types cross as plain Python values instead:
//!
//! * an option is `None` or the value,
//! * a vec is a `list` (`bytes` for `U8Vec`),
//! * a slice is a `list` on the way out and any iterable on the way in,
//! * a result is its `Ok` value, or a raised `<E>Exception` that carries the `Err` value.
//!
//! The generator writes one macro line per option, vec and result (`py_option_out!`, `py_vec_in!` and so
//! on). The macros implement `FromPyObject` and `IntoPyObject` on the C-ABI type itself and call the
//! functions of this module. A slice never crosses as a value, because it only borrows. It comes in as
//! `Lent` and goes out through `copy_slice`. All rules live here, once.
//!
//! The element of a collection crosses as its Python-side type `W`:
//!
//! * a class is its pyclass wrapper, which is `repr(transparent)` over the C-ABI value,
//! * a number, a string and a collection is the C-ABI value itself.
//!
//! `docs/python_native_types.md` has the full mapping and the changes for callers.

use std::ffi::CString;

use pyo3::conversion::{FromPyObjectOwned, IntoPyObjectExt};
use pyo3::exceptions::{
    PyException, PyOverflowError, PyTypeError, PyUnicodeError, PyValueError,
};
use pyo3::prelude::*;
use pyo3::types::{PyByteArray, PyBytes, PyList, PyString, PyType};

/// The module name of the extension. The exception classes are looked up there when one is raised.
const MODULE: &str = "azul";

/// The base class of every exception raised for an `Err`.
pub(crate) const ERROR_BASE: &str = "AzulError";

/// The most items reserved up front for a sequence. A sequence may report any length, so a larger
/// one grows as its items arrive.
const RESERVE_LIMIT: usize = 1 << 16;

// ---------------------------------------------------------------------------------------------------
// Vec and Slice
// ---------------------------------------------------------------------------------------------------

/// Reads a `Vec<A>` as a `Vec<B>`. The two must have the same size and alignment: a mirror and its
/// wrapper, or the C-ABI value and the library type behind it.
pub(crate) fn cast_vec<A, B>(items: Vec<A>) -> Vec<B> {
    const {
        assert!(
            core::mem::size_of::<A>() == core::mem::size_of::<B>()
                && core::mem::align_of::<A>() == core::mem::align_of::<B>(),
            "cast_vec needs two types with the same layout"
        );
    }
    let mut items = core::mem::ManuallyDrop::new(items);
    // SAFETY: the layouts match (asserted above). The buffer moves to the new Vec, so it is freed once.
    unsafe { Vec::from_raw_parts(items.as_mut_ptr().cast::<B>(), items.len(), items.capacity()) }
}

/// Reads any iterable into a `Vec` of its items. A `str` is refused, because it is an iterable of
/// strings and never what a caller means.
///
/// A bad item raises with its index in the message.
pub(crate) fn seq_from_py<'py, W>(ob: &Bound<'py, PyAny>) -> PyResult<Vec<W>>
where
    W: FromPyObjectOwned<'py>,
{
    if ob.is_instance_of::<PyString>() {
        return Err(PyTypeError::new_err("expected a sequence of items, not a str"));
    }
    let items = ob.try_iter().map_err(|_| {
        PyTypeError::new_err(format!(
            "expected a sequence of items, not '{}'",
            type_name(ob)
        ))
    })?;
    let mut out = Vec::with_capacity(ob.len().unwrap_or(0).min(RESERVE_LIMIT));
    for (index, item) in items.enumerate() {
        let item = item?;
        match item.extract::<W>() {
            Ok(value) => out.push(value),
            Err(err) => return Err(at_item(ob.py(), err.into(), index)),
        }
    }
    Ok(out)
}

/// The bytes of a `bytes`, a `bytearray`, a one-dimensional `memoryview` of bytes, or an iterable
/// of ints in `0..=255`.
pub(crate) fn bytes_from_py(ob: &Bound<'_, PyAny>) -> PyResult<Vec<u8>> {
    if let Ok(bytes) = ob.cast::<PyBytes>() {
        return Ok(bytes.as_bytes().to_vec());
    }
    if let Ok(bytes) = ob.cast::<PyByteArray>() {
        return Ok(bytes.to_vec());
    }
    if type_name(ob) == "memoryview" {
        let flat = ob.getattr("ndim")?.extract::<usize>()? == 1
            && ob.getattr("format")?.extract::<String>()? == "B";
        if flat {
            return ob.call_method0("tobytes")?.extract::<Vec<u8>>();
        }
        return seq_from_py::<u8>(&ob.call_method0("tolist")?);
    }
    seq_from_py::<u8>(ob)
}

/// A list of the items. `A` is the library type and `W` the Python-side type with the same layout.
pub(crate) fn vec_to_py<'py, A, W>(items: Vec<A>, py: Python<'py>) -> PyResult<Bound<'py, PyAny>>
where
    W: IntoPyObject<'py>,
{
    Ok(PyList::new(py, cast_vec::<A, W>(items))?.into_any())
}

/// The bytes as a Python `bytes` object.
pub(crate) fn bytes_to_py<'py>(bytes: &[u8], py: Python<'py>) -> Bound<'py, PyAny> {
    PyBytes::new(py, bytes).into_any()
}

/// A copy of the items a slice points at, as the Python-side type.
///
/// The generated method calls this inside its own body, before the owner of the memory can go away.
///
/// # Safety
///
/// `ptr` must be null or point at `len` live elements.
pub(crate) unsafe fn copy_slice<M, W>(ptr: *const M, len: usize) -> Vec<W>
where
    M: Clone,
{
    if ptr.is_null() || len == 0 {
        return Vec::new();
    }
    // SAFETY: the caller promises `len` live elements.
    let items = unsafe { core::slice::from_raw_parts(ptr, len) };
    cast_vec::<M, W>(items.to_vec())
}

/// The items of a slice for the length of one call, as the caller passed them.
///
/// The C ABI takes `{ptr, len}` over memory the caller owns. The generated method keeps this value
/// alive for the call and hands the callee a view of it. Nothing of the view may outlive the call.
#[derive(Debug)]
pub(crate) struct Lent<W>(pub(crate) Vec<W>);

impl<'a, 'py, W> FromPyObject<'a, 'py> for Lent<W>
where
    W: FromPyObjectOwned<'py>,
{
    type Error = PyErr;

    fn extract(ob: Borrowed<'a, 'py, PyAny>) -> PyResult<Self> {
        seq_from_py::<W>(&ob).map(Self)
    }
}

/// The bytes of a `U8VecSlice` argument for the length of one call.
#[derive(Debug)]
pub(crate) struct LentBytes(pub(crate) Vec<u8>);

impl<'a, 'py> FromPyObject<'a, 'py> for LentBytes {
    type Error = PyErr;

    fn extract(ob: Borrowed<'a, 'py, PyAny>) -> PyResult<Self> {
        bytes_from_py(&ob).map(Self)
    }
}

// ---------------------------------------------------------------------------------------------------
// Option and the value of an Ok
// ---------------------------------------------------------------------------------------------------

/// `None`, or the Python value of the payload.
pub(crate) fn option_to_py<'py, M, W>(value: Option<M>, py: Python<'py>) -> PyResult<Bound<'py, PyAny>>
where
    W: From<M> + IntoPyObject<'py>,
{
    match value {
        None => Ok(py.None().into_bound(py)),
        Some(payload) => value_to_py::<M, W>(payload, py),
    }
}

/// `None` if the object is `None`, else the payload read from it.
pub(crate) fn option_from_py<'py, M, W>(ob: &Bound<'py, PyAny>) -> PyResult<Option<M>>
where
    W: FromPyObjectOwned<'py>,
    M: From<W>,
{
    if ob.is_none() {
        return Ok(None);
    }
    match ob.extract::<W>() {
        Ok(wrapper) => Ok(Some(M::from(wrapper))),
        Err(err) => Err(err.into()),
    }
}

/// The Python value of one payload.
pub(crate) fn value_to_py<'py, M, W>(payload: M, py: Python<'py>) -> PyResult<Bound<'py, PyAny>>
where
    W: From<M> + IntoPyObject<'py>,
{
    W::from(payload).into_bound_py_any(py)
}

// ---------------------------------------------------------------------------------------------------
// Result
// ---------------------------------------------------------------------------------------------------

/// The Python value of an `Ok(())`.
pub(crate) fn unit_to_py(py: Python<'_>) -> PyResult<Bound<'_, PyAny>> {
    Ok(py.None().into_bound(py))
}

/// The exception for an `Err` that carries a value. Its message is `str(value)` and `.error` is the value.
pub(crate) fn raise_value<'py, M, W>(py: Python<'py>, exception: &str, error: M) -> PyErr
where
    W: From<M> + IntoPyObject<'py>,
{
    let payload = match value_to_py::<M, W>(error, py) {
        Ok(payload) => payload,
        Err(err) => return err,
    };
    let message = payload
        .str()
        .and_then(|text| text.to_cow().map(std::borrow::Cow::into_owned))
        .unwrap_or_else(|_| String::from(exception));
    raise(py, exception, &message, payload)
}

/// The exception for an `Err` that carries nothing. Its message is the name of the exception, and
/// `.error` is `None`.
pub(crate) fn raise_unit(py: Python<'_>, exception: &str) -> PyErr {
    raise(py, exception, exception, py.None().into_bound(py))
}

fn raise(py: Python<'_>, exception: &str, message: &str, error: Bound<'_, PyAny>) -> PyErr {
    let build = || -> PyResult<PyErr> {
        let class = py
            .import(MODULE)?
            .getattr(exception)?
            .cast_into::<PyType>()
            .map_err(PyErr::from)?;
        let instance = class.call1((message,))?;
        instance.setattr("error", error)?;
        Ok(PyErr::from_value(instance))
    };
    // A class that cannot be found or built is its own error and says why.
    build().unwrap_or_else(|failure| failure)
}

/// Creates the base exception and one class per error type, and stores them in the module.
///
/// Each entry is the name of the class and its doc string. The classes live in the module, not in a
/// static, so a raise finds them by name. `AzulError` is the base of all of them.
pub(crate) fn register_exceptions(
    py: Python<'_>,
    module: &Bound<'_, PyModule>,
    classes: &[(&str, &str)],
) -> PyResult<()> {
    let base = new_exception(
        py,
        ERROR_BASE,
        "Raised when a call that returns a Result fails. The error value is `.error`.",
        &py.get_type::<PyException>(),
    )?;
    module.add(ERROR_BASE, &base)?;
    for (name, doc) in classes {
        module.add(*name, new_exception(py, name, doc, &base)?)?;
    }
    Ok(())
}

fn new_exception<'py>(
    py: Python<'py>,
    name: &str,
    doc: &str,
    base: &Bound<'py, PyType>,
) -> PyResult<Bound<'py, PyType>> {
    let qualified = CString::new(format!("{MODULE}.{name}")).map_err(|e| PyValueError::new_err(e.to_string()))?;
    let doc = CString::new(doc).map_err(|e| PyValueError::new_err(e.to_string()))?;
    Ok(PyErr::new_type(py, &qualified, Some(&doc), Some(base), None)?.into_bound(py))
}

/// The error value of a raised exception, if it is the exception a result raises for its `Err`.
///
/// A callback that returns a result returns its `Ok` value, and raises this exception to return `Err`.
/// Any other exception is not an `Err`: the caller reports it as a failure of the callback.
pub(crate) fn error_from_py<'py, M, W>(py: Python<'py>, err: &PyErr, exception: &str) -> Option<M>
where
    W: FromPyObjectOwned<'py>,
    M: From<W>,
{
    let class = py.import(MODULE).ok()?.getattr(exception).ok()?;
    if !err.matches(py, class).unwrap_or(false) {
        return None;
    }
    let payload = err.value(py).getattr("error").ok()?;
    payload.extract::<W>().ok().map(M::from)
}

// ---------------------------------------------------------------------------------------------------
// Messages
// ---------------------------------------------------------------------------------------------------

/// The name of the type of an object, for a message.
fn type_name(ob: &Bound<'_, PyAny>) -> String {
    ob.get_type()
        .name()
        .map_or_else(|_| String::from("object"), |name| name.to_string())
}

/// The error of an item with its index. Only the exceptions a conversion raises are reworded.
/// A `UnicodeError` is a `ValueError` too, and its constructor takes more than a message, so it stays as it is.
fn at_item(py: Python<'_>, err: PyErr, index: usize) -> PyErr {
    let reword = (err.is_instance_of::<PyTypeError>(py)
        || err.is_instance_of::<PyOverflowError>(py)
        || err.is_instance_of::<PyValueError>(py))
        && !err.is_instance_of::<PyUnicodeError>(py);
    if !reword {
        return err;
    }
    PyErr::from_type(err.get_type(py), format!("item {index}: {}", err.value(py)))
}

// ---------------------------------------------------------------------------------------------------
// The macros the generated binding calls, one line per type
// ---------------------------------------------------------------------------------------------------
//
// Each collection has an `_out` macro for the way to Python (`IntoPyObject`) and an `_in` macro for the
// way back (`FromPyObject`). A payload that cannot be copied in, such as a class with no `Clone`, gets
// the `_out` macro only.
//
// The first type of every macro is the C-ABI type. The last one is the Python-side type of the payload
// or element (see the module doc).

/// `py_option_out!(AzOptionFoo, AzFoo)`: `None` or the value, on the way out.
macro_rules! py_option_out {
    ($option:ty, $wrap:ty) => {
        impl<'py> ::pyo3::IntoPyObject<'py> for $option {
            type Target = ::pyo3::PyAny;
            type Output = ::pyo3::Bound<'py, ::pyo3::PyAny>;
            type Error = ::pyo3::PyErr;

            fn into_pyobject(
                self,
                py: ::pyo3::Python<'py>,
            ) -> ::core::result::Result<Self::Output, Self::Error> {
                let value = match self {
                    <$option>::None => ::core::option::Option::None,
                    <$option>::Some(payload) => ::core::option::Option::Some(payload),
                };
                $crate::python_native::option_to_py::<_, $wrap>(value, py)
            }
        }
    };
}

/// `py_option_in!(AzOptionFoo, AzFoo)`: `None` or the value, on the way in.
macro_rules! py_option_in {
    ($option:ty, $wrap:ty) => {
        impl<'a, 'py> ::pyo3::FromPyObject<'a, 'py> for $option {
            type Error = ::pyo3::PyErr;

            fn extract(
                ob: ::pyo3::Borrowed<'a, 'py, ::pyo3::PyAny>,
            ) -> ::core::result::Result<Self, Self::Error> {
                ::core::result::Result::Ok(
                    match $crate::python_native::option_from_py::<_, $wrap>(&ob)? {
                        ::core::option::Option::None => <$option>::None,
                        ::core::option::Option::Some(payload) => <$option>::Some(payload),
                    },
                )
            }
        }
    };
}

/// `py_vec_out!(AzFooVec, library::FooVec, AzFoo)`: a `list`, on the way out. The middle type is the
/// library type behind the C-ABI type. It owns the allocation rules.
macro_rules! py_vec_out {
    ($vec:ty, $library:ty, $wrap:ty) => {
        impl<'py> ::pyo3::IntoPyObject<'py> for $vec {
            type Target = ::pyo3::PyAny;
            type Output = ::pyo3::Bound<'py, ::pyo3::PyAny>;
            type Error = ::pyo3::PyErr;

            fn into_pyobject(
                self,
                py: ::pyo3::Python<'py>,
            ) -> ::core::result::Result<Self::Output, Self::Error> {
                // SAFETY: the C-ABI type and the library type have the same layout.
                let library: $library = unsafe { ::core::mem::transmute(self) };
                $crate::python_native::vec_to_py::<_, $wrap>(library.into_library_owned_vec(), py)
            }
        }
    };
}

/// `py_vec_in!(AzFooVec, library::FooVec, AzFoo)`: a `list`, or any iterable, on the way in.
macro_rules! py_vec_in {
    ($vec:ty, $library:ty, $wrap:ty) => {
        impl<'a, 'py> ::pyo3::FromPyObject<'a, 'py> for $vec {
            type Error = ::pyo3::PyErr;

            fn extract(
                ob: ::pyo3::Borrowed<'a, 'py, ::pyo3::PyAny>,
            ) -> ::core::result::Result<Self, Self::Error> {
                let items = $crate::python_native::seq_from_py::<$wrap>(&ob)?;
                let library = <$library>::from_vec($crate::python_native::cast_vec(items));
                // SAFETY: the C-ABI type and the library type have the same layout.
                ::core::result::Result::Ok(unsafe {
                    ::core::mem::transmute::<$library, $vec>(library)
                })
            }
        }
    };
}

/// `py_bytes_vec_out!(AzU8Vec, library::U8Vec)`: a `bytes` object, on the way out.
macro_rules! py_bytes_vec_out {
    ($vec:ty, $library:ty) => {
        impl<'py> ::pyo3::IntoPyObject<'py> for $vec {
            type Target = ::pyo3::PyAny;
            type Output = ::pyo3::Bound<'py, ::pyo3::PyAny>;
            type Error = ::pyo3::PyErr;

            fn into_pyobject(
                self,
                py: ::pyo3::Python<'py>,
            ) -> ::core::result::Result<Self::Output, Self::Error> {
                // SAFETY: the C-ABI type and the library type have the same layout.
                let library: $library = unsafe { ::core::mem::transmute(self) };
                ::core::result::Result::Ok($crate::python_native::bytes_to_py(library.as_slice(), py))
            }
        }
    };
}

/// `py_bytes_vec_in!(AzU8Vec, library::U8Vec)`: a bytes-like object or an iterable of ints, on the way in.
macro_rules! py_bytes_vec_in {
    ($vec:ty, $library:ty) => {
        impl<'a, 'py> ::pyo3::FromPyObject<'a, 'py> for $vec {
            type Error = ::pyo3::PyErr;

            fn extract(
                ob: ::pyo3::Borrowed<'a, 'py, ::pyo3::PyAny>,
            ) -> ::core::result::Result<Self, Self::Error> {
                let library = <$library>::from_vec($crate::python_native::bytes_from_py(&ob)?);
                // SAFETY: the C-ABI type and the library type have the same layout.
                ::core::result::Result::Ok(unsafe {
                    ::core::mem::transmute::<$library, $vec>(library)
                })
            }
        }
    };
}

/// `py_result_out!(AzResultFooBar, ok(AzFoo), err(AzBar), "BarException")`: the `Ok` value, or a raised
/// exception. `ok()` is a unit `Ok`, and `err()` is a unit `Err`. A result never comes back in.
#[allow(unused_macro_rules)]
macro_rules! py_result_out {
    ($result:ty, ok($ok:ty), err($err:ty), $exception:literal) => {
        $crate::python_native::py_result_impl!($result, py, {
            <$result>::Ok(payload) => $crate::python_native::value_to_py::<_, $ok>(payload, py),
            <$result>::Err(error) => ::core::result::Result::Err(
                $crate::python_native::raise_value::<_, $err>(py, $exception, error)
            ),
        });
    };
    ($result:ty, ok(), err($err:ty), $exception:literal) => {
        $crate::python_native::py_result_impl!($result, py, {
            <$result>::Ok => $crate::python_native::unit_to_py(py),
            <$result>::Err(error) => ::core::result::Result::Err(
                $crate::python_native::raise_value::<_, $err>(py, $exception, error)
            ),
        });
    };
    ($result:ty, ok($ok:ty), err(), $exception:literal) => {
        $crate::python_native::py_result_impl!($result, py, {
            <$result>::Ok(payload) => $crate::python_native::value_to_py::<_, $ok>(payload, py),
            <$result>::Err => ::core::result::Result::Err(
                $crate::python_native::raise_unit(py, $exception)
            ),
        });
    };
    ($result:ty, ok(), err(), $exception:literal) => {
        $crate::python_native::py_result_impl!($result, py, {
            <$result>::Ok => $crate::python_native::unit_to_py(py),
            <$result>::Err => ::core::result::Result::Err(
                $crate::python_native::raise_unit(py, $exception)
            ),
        });
    };
}

/// The `IntoPyObject` impl shared by the arms of `py_result_out!`. The caller names the `py` binding,
/// so the arms and the signature agree on it.
macro_rules! py_result_impl {
    ($result:ty, $py:ident, { $($arm:tt)* }) => {
        impl<'py> ::pyo3::IntoPyObject<'py> for $result {
            type Target = ::pyo3::PyAny;
            type Output = ::pyo3::Bound<'py, ::pyo3::PyAny>;
            type Error = ::pyo3::PyErr;

            fn into_pyobject(
                self,
                $py: ::pyo3::Python<'py>,
            ) -> ::core::result::Result<Self::Output, Self::Error> {
                match self {
                    $($arm)*
                }
            }
        }
    };
}

pub(crate) use {
    py_bytes_vec_in, py_bytes_vec_out, py_option_in, py_option_out, py_result_impl, py_result_out,
    py_vec_in, py_vec_out,
};
