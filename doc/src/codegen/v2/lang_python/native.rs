//! The C-ABI collections that Python receives as plain values.
//!
//! An `Option*`, a `*Vec` and a `Result*` get no pyclass. Their C-ABI types carry the pyo3
//! conversions themselves, and a `*VecSlice` never crosses as a value at all. This module decides
//! which collections can cross, in which direction, and writes the macro lines that implement the
//! conversions. The rules the macros follow are in `dll/src/python_native.rs`.
//!
//! A collection crosses OUT when every payload can be handed to Python, and IN when every payload can
//! be copied in from Python. A class payload goes in only if its wrapper is `Clone`: pyo3 extracts a
//! class argument by cloning it.

use super::*;
use crate::codegen::v2::ir::FieldRefKind;

/// The four kinds of collection the binding turns into plain values.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum NativeKind {
    /// `None` or the value.
    Option,
    /// A `list`, or `bytes` for a vec of bytes.
    Vec,
    /// A borrowed `{ptr, len}` view: a list on the way out, any iterable lent for one call on the way in.
    Slice,
    /// The `Ok` value, or a raised exception.
    Result,
}

/// The deepest nesting of collections the generator follows (an option of a vec of an option, and so on).
const MAX_DEPTH: usize = 8;

/// The payload of an Option mirror, found by shape: exactly `None` and `Some(T)`, `T` owned.
fn option_payload_name<'a>(type_name: &str, ir: &'a CodegenIR) -> Option<&'a str> {
    let e = ir.find_enum(type_name)?;
    let shaped = e.variants.len() == 2
        && e.variants
            .iter()
            .any(|v| v.name == "None" && matches!(v.kind, EnumVariantKind::Unit))
        && e.variants.iter().any(|v| {
            v.name == "Some"
                && matches!(&v.kind, EnumVariantKind::Tuple(f)
                    if f.len() == 1 && f[0].1 == FieldRefKind::Owned)
        });
    if shaped {
        ir.option_payload(type_name)
    } else {
        None
    }
}

/// The vec a `*VecSlice` views, found by shape: the struct is `{ptr: *const Element, len: usize}` and
/// the name minus its `Slice` suffix is a vec of that element.
pub(super) fn slice_vec<'a>(type_name: &'a str, ir: &CodegenIR) -> Option<&'a str> {
    let vec_name = type_name.strip_suffix("Slice")?;
    let element = ir.vec_element(vec_name)?;
    let s = ir.find_struct(type_name)?;
    let [ptr, len] = s.fields.as_slice() else {
        return None;
    };
    let shaped = ptr.name == "ptr"
        && ptr.type_name == element
        && matches!(
            ptr.ref_kind,
            FieldRefKind::Ptr | FieldRefKind::PtrMut
        )
        && len.name == "len"
        && len.type_name == "usize";
    shaped.then_some(vec_name)
}

/// The kind of collection `type_name` is, or `None` for any other type.
pub(super) fn native_kind(type_name: &str, ir: &CodegenIR) -> Option<NativeKind> {
    match category_of(type_name, ir)? {
        TypeCategory::Vec => Some(NativeKind::Vec),
        TypeCategory::Option => option_payload_name(type_name, ir).map(|_| NativeKind::Option),
        TypeCategory::Result => ir.result_payloads(type_name).map(|_| NativeKind::Result),
        TypeCategory::Regular => slice_vec(type_name, ir).map(|_| NativeKind::Slice),
        _ => None,
    }
}

/// Whether the class is one of the collections: it gets no pyclass, whatever it holds.
pub(super) fn is_native(type_name: &str, ir: &CodegenIR) -> bool {
    native_kind(type_name, ir).is_some()
}

/// The element type of a vec or a slice, as the IR spells it.
pub(super) fn element_name<'a>(type_name: &'a str, ir: &'a CodegenIR) -> Option<&'a str> {
    match native_kind(type_name, ir)? {
        NativeKind::Vec => ir.vec_element(type_name),
        NativeKind::Slice => ir.vec_element(slice_vec(type_name, ir)?),
        _ => None,
    }
}

/// How one payload or element of a collection crosses.
#[derive(Clone, Debug)]
pub(super) struct Codec {
    /// The Python-side Rust type: the pyclass wrapper of a class, else the C-ABI value itself.
    pub wrap: String,
    /// It can be handed to Python.
    pub give: bool,
    /// It can be copied in from Python.
    pub take: bool,
}

/// The C-ABI type of a class, spelled as a path.
pub(super) fn mirror_path(type_name: &str, prefix: &str) -> String {
    format!("__dll_api_inner::dll::{}{}", prefix, type_name)
}

impl PythonGenerator {
    /// The way `ty` crosses as a payload or element of a collection, or `None` if it cannot at all.
    pub(super) fn codec(
        &self,
        ty: &str,
        ir: &CodegenIR,
        prefix: &str,
        config: &PythonConfig,
        depth: usize,
    ) -> Option<Codec> {
        if depth > MAX_DEPTH || ty.contains('*') || ty.contains('[') || ty == "c_void" || ty == "()" {
            return None;
        }
        if is_primitive_type(ty) {
            return Some(Codec {
                wrap: ty.to_string(),
                give: true,
                take: true,
            });
        }
        // A number under another name: Python passes the number.
        if let Some(alias) = ir.find_type_alias(ty) {
            if is_primitive_type(&alias.target) && alias.target != "c_void" && alias.target != "()" {
                return Some(Codec {
                    wrap: alias.target.clone(),
                    give: true,
                    take: true,
                });
            }
        }
        if is_string_class(ty, ir) {
            return Some(Codec {
                wrap: mirror_path(ty, prefix),
                give: true,
                take: true,
            });
        }
        if native_kind(ty, ir).is_some() {
            let (give, take) = self.native_cross_at(ty, ir, prefix, config, depth + 1);
            return (give || take).then(|| Codec {
                wrap: mirror_path(ty, prefix),
                give,
                take,
            });
        }
        let class = self.is_python_compatible_type(ty, ir, config)
            && !self.type_is_excluded(ty, ir, config)
            && !is_direct_ffi_type(ty, ir)
            && !is_callback_wrapper_type(ty, ir)
            && !is_refany(ty, ir);
        class.then(|| Codec {
            wrap: format!("{}{}", prefix, ty),
            give: true,
            take: self.wrapper_is_clone(ty, ir),
        })
    }

    /// Whether the pyclass wrapper of a class is `Clone`, which pyo3 needs to take one as an argument.
    ///
    /// This is the same test that decides whether the wrapper gets its `impl Clone`.
    pub(super) fn wrapper_is_clone(&self, ty: &str, ir: &CodegenIR) -> bool {
        if let Some(s) = ir.find_struct(ty) {
            return self.struct_supports_clone(s);
        }
        if let Some(e) = ir.find_enum(ty) {
            return self.enum_supports_clone(e);
        }
        ir.find_type_alias(ty)
            .is_some_and(|a| alias_mirror_traits(a, ir).is_clone)
    }

    /// Whether a value of `ty` can be copied: a number, a string, a collection or a clonable class.
    fn element_is_clone(&self, ty: &str, ir: &CodegenIR, prefix: &str, config: &PythonConfig) -> bool {
        self.codec(ty, ir, prefix, config, 0).is_some_and(|c| {
            if native_kind(ty, ir).is_some() {
                class_is_clone(ty, ir)
            } else {
                c.take
            }
        })
    }

    /// Which directions the collection `ty` crosses in: `(out, in)`.
    ///
    /// A slice reports `(false, false)` here. It never crosses as a value: see [`Self::can_lend`] and
    /// [`Self::can_copy_out`].
    pub(super) fn native_cross(&self, ty: &str, ir: &CodegenIR, config: &PythonConfig) -> (bool, bool) {
        self.native_cross_at(ty, ir, &config.base.type_prefix, config, 0)
    }

    fn native_cross_at(
        &self,
        ty: &str,
        ir: &CodegenIR,
        prefix: &str,
        config: &PythonConfig,
        depth: usize,
    ) -> (bool, bool) {
        let Some(kind) = native_kind(ty, ir) else {
            return (false, false);
        };
        match kind {
            NativeKind::Option => {
                let Some(payload) = option_payload_name(ty, ir) else {
                    return (false, false);
                };
                self.codec(payload, ir, prefix, config, depth)
                    .map_or((false, false), |c| (c.give, c.take))
            }
            NativeKind::Vec => {
                let Some(element) = ir.vec_element(ty) else {
                    return (false, false);
                };
                // Going out reads the elements by clone when the buffer is not Rust-owned.
                let give = self.element_is_clone(element, ir, prefix, config)
                    && self
                        .codec(element, ir, prefix, config, depth)
                        .is_some_and(|c| c.give);
                let take = self
                    .codec(element, ir, prefix, config, depth)
                    .is_some_and(|c| c.take);
                (give, take)
            }
            NativeKind::Result => {
                let Some((ok, err)) = ir.result_payloads(ty) else {
                    return (false, false);
                };
                let side = |t: Option<&str>| match t {
                    None => true,
                    Some(t) => self
                        .codec(t, ir, prefix, config, depth)
                        .is_some_and(|c| c.give),
                };
                (side(ok) && side(err), false)
            }
            NativeKind::Slice => (false, false),
        }
    }

    /// Whether a slice argument can be lent to the callee: its elements come in from a Python iterable.
    pub(super) fn can_lend(&self, ty: &str, ir: &CodegenIR, config: &PythonConfig) -> bool {
        let prefix = &config.base.type_prefix;
        element_name(ty, ir).is_some_and(|element| {
            native_kind(ty, ir) == Some(NativeKind::Slice)
                && self
                    .codec(element, ir, prefix, config, 0)
                    .is_some_and(|c| c.take)
        })
    }

    /// Whether a slice return value can be copied out: its elements can be cloned and handed to Python.
    pub(super) fn can_copy_out(&self, ty: &str, ir: &CodegenIR, config: &PythonConfig) -> bool {
        let prefix = &config.base.type_prefix;
        element_name(ty, ir).is_some_and(|element| {
            native_kind(ty, ir) == Some(NativeKind::Slice)
                && self.element_is_clone(element, ir, prefix, config)
                && self
                    .codec(element, ir, prefix, config, 0)
                    .is_some_and(|c| c.give)
        })
    }

    /// Whether `ty` can be handed to Python as a return value, a getter or a callback argument.
    pub(super) fn can_give(&self, ty: &str, ir: &CodegenIR, config: &PythonConfig) -> bool {
        match native_kind(ty, ir) {
            Some(NativeKind::Slice) => self.can_copy_out(ty, ir, config),
            Some(_) => self.native_cross(ty, ir, config).0,
            None => self.is_python_compatible_type(ty, ir, config),
        }
    }

    /// Whether `ty` can be taken from Python as an argument, a setter or a callback return.
    pub(super) fn can_take(&self, ty: &str, ir: &CodegenIR, config: &PythonConfig) -> bool {
        match native_kind(ty, ir) {
            Some(NativeKind::Slice) => self.can_lend(ty, ir, config),
            Some(_) => self.native_cross(ty, ir, config).1,
            None => self.is_python_compatible_type(ty, ir, config),
        }
    }

    /// The argument type of a slice parameter: the sequence the call lends to the callee.
    pub(super) fn lent_type(&self, ty: &str, ir: &CodegenIR, prefix: &str, config: &PythonConfig) -> String {
        match element_name(ty, ir) {
            Some("u8") => "crate::python_native::LentBytes".to_string(),
            _ => format!("crate::python_native::Lent<{}>", self.slice_item_type(ty, ir, prefix, config)),
        }
    }

    /// The Rust type of one item of a slice: the Python-side type of its element.
    pub(super) fn slice_item_type(&self, ty: &str, ir: &CodegenIR, prefix: &str, config: &PythonConfig) -> String {
        element_name(ty, ir)
            .and_then(|element| self.codec(element, ir, prefix, config, 0))
            .map_or_else(|| "()".to_string(), |c| c.wrap)
    }

    /// The name of the exception a result raises for its `Err`.
    ///
    /// An error class is raised as `<Error>Exception`. A string error is raised as the base class.
    /// A result with no error value is raised as `<Result>Exception`.
    pub(super) fn exception_name(&self, ty: &str, ir: &CodegenIR) -> Option<String> {
        let (_, err) = ir.result_payloads(ty)?;
        Some(match err {
            None => format!("{}Exception", ty),
            Some(e) if is_string_class(e, ir) => ERROR_BASE_NAME.to_string(),
            Some(e) => format!("{}Exception", e),
        })
    }

    /// The exception classes the binding creates: name and doc string, in a stable order.
    pub(super) fn exception_classes(
        &self,
        ir: &CodegenIR,
        config: &PythonConfig,
    ) -> std::collections::BTreeMap<String, String> {
        let mut out = std::collections::BTreeMap::new();
        for e in &ir.enums {
            if native_kind(&e.name, ir) != Some(NativeKind::Result) || !self.native_cross(&e.name, ir, config).0 {
                continue;
            }
            let Some(name) = self.exception_name(&e.name, ir) else {
                continue;
            };
            if name == ERROR_BASE_NAME {
                continue;
            }
            let doc = match ir.result_payloads(&e.name) {
                Some((_, Some(err))) => format!(
                    "Raised when a call fails with a {}. The {} is the `.error` of the exception.",
                    err, err
                ),
                _ => format!("Raised when a call fails with {}.", e.name),
            };
            out.entry(name).or_insert(doc);
        }
        out
    }

    /// The macro lines that implement the pyo3 conversions of every collection that can cross.
    pub(super) fn generate_native_collections(
        &self,
        builder: &mut CodeBuilder,
        ir: &CodegenIR,
        config: &PythonConfig,
    ) {
        let prefix = &config.base.type_prefix;
        builder.line("// ============================================================================");
        builder.line("// NATIVE COLLECTIONS: Option, Vec and Result cross as plain Python values");
        builder.line("// ============================================================================");
        builder.line("// One line per type; the macros and the rules are in dll/src/python_native.rs.");
        builder.line("use crate::python_native::{");
        builder.line("    py_bytes_vec_in, py_bytes_vec_out, py_option_in, py_option_out, py_result_out, py_vec_in,");
        builder.line("    py_vec_out,");
        builder.line("};");
        builder.blank();

        for s in &ir.structs {
            if native_kind(&s.name, ir) != Some(NativeKind::Vec) {
                continue;
            }
            let (give, take) = self.native_cross(&s.name, ir, config);
            let (Some(element), Some(library)) = (ir.vec_element(&s.name), self.find_external_path(&s.name, ir)) else {
                continue;
            };
            let Some(codec) = self.codec(element, ir, prefix, config, 0) else {
                continue;
            };
            let mirror = mirror_path(&s.name, prefix);
            let bytes = element == "u8";
            if give {
                if bytes {
                    builder.line(&format!("py_bytes_vec_out!({}, {});", mirror, library));
                } else {
                    builder.line(&format!("py_vec_out!({}, {}, {});", mirror, library, codec.wrap));
                }
            }
            if take {
                if bytes {
                    builder.line(&format!("py_bytes_vec_in!({}, {});", mirror, library));
                } else {
                    builder.line(&format!("py_vec_in!({}, {}, {});", mirror, library, codec.wrap));
                }
            }
        }

        for e in &ir.enums {
            match native_kind(&e.name, ir) {
                Some(NativeKind::Option) => {
                    let (give, take) = self.native_cross(&e.name, ir, config);
                    let Some(payload) = option_payload_name(&e.name, ir) else {
                        continue;
                    };
                    let Some(codec) = self.codec(payload, ir, prefix, config, 0) else {
                        continue;
                    };
                    let mirror = mirror_path(&e.name, prefix);
                    if give {
                        builder.line(&format!("py_option_out!({}, {});", mirror, codec.wrap));
                    }
                    if take {
                        builder.line(&format!("py_option_in!({}, {});", mirror, codec.wrap));
                    }
                }
                Some(NativeKind::Result) => {
                    if !self.native_cross(&e.name, ir, config).0 {
                        continue;
                    }
                    let (Some((ok, err)), Some(exception)) =
                        (ir.result_payloads(&e.name), self.exception_name(&e.name, ir))
                    else {
                        continue;
                    };
                    let side = |t: Option<&str>| match t {
                        None => Some(String::new()),
                        Some(t) => self.codec(t, ir, prefix, config, 0).map(|c| c.wrap),
                    };
                    let (Some(ok), Some(err)) = (side(ok), side(err)) else {
                        continue;
                    };
                    builder.line(&format!(
                        "py_result_out!({}, ok({}), err({}), \"{}\");",
                        mirror_path(&e.name, prefix),
                        ok,
                        err,
                        exception
                    ));
                }
                _ => {}
            }
        }
        builder.blank();
    }
}

impl PythonGenerator {
    /// The Python-side types a callback that returns a result is read with: the `Ok` payload (`None`
    /// for a unit), the `Err` payload and the name of the exception that stands for `Err`.
    fn result_return(
        &self,
        ty: &str,
        ir: &CodegenIR,
        prefix: &str,
        config: &PythonConfig,
    ) -> Option<(Option<String>, String, String)> {
        let (ok, err) = ir.result_payloads(ty)?;
        let ok = match ok {
            None => None,
            Some(t) => {
                let codec = self.codec(t, ir, prefix, config, 0)?;
                if !codec.take {
                    return None;
                }
                Some(codec.wrap)
            }
        };
        // A callback returns `Err` by raising the exception, which carries a value.
        let codec = self.codec(err?, ir, prefix, config, 0)?;
        if !codec.take {
            return None;
        }
        Some((ok, codec.wrap, self.exception_name(ty, ir)?))
    }

    /// The `Ok(result)` arm of a trampoline for a callback that returns an Option, a Vec or a Result.
    ///
    /// `None` keeps the callback kind's default, as for every other return type.
    pub(super) fn generate_native_trampoline_return(
        &self,
        builder: &mut CodeBuilder,
        callback: &CallbackTypedefDef,
        return_type: &str,
        kind: NativeKind,
        ir: &CodegenIR,
        prefix: &str,
        config: &PythonConfig,
    ) {
        let mirror = mirror_path(return_type, prefix);
        let unexpected = format!(
            "eprintln!(\"azul: {} callback returned an unexpected type (expected {}), using \
             default return value:\");",
            callback.name, return_type
        );
        if kind == NativeKind::Result {
            let Some((ok, _, _)) = self.result_return(return_type, ir, prefix, config) else {
                self.unreadable_return(builder, callback, return_type);
                return;
            };
            match ok {
                Some(wrap) => {
                    builder.line(&format!("match result.extract::<{}>(py) {{", wrap));
                    builder.line(&format!(
                        "    Ok(value) => unsafe {{ mem::transmute({}::Ok(From::from(value))) }},",
                        mirror
                    ));
                }
                None => {
                    // A unit `Ok`: whatever the callable returned is the success.
                    builder.line(&format!("unsafe {{ mem::transmute({}::Ok) }}", mirror));
                    return;
                }
            }
        } else {
            if !self.can_take(return_type, ir, config) {
                self.unreadable_return(builder, callback, return_type);
                return;
            }
            builder.line(&format!("match result.extract::<{}>(py) {{", mirror));
            builder.line("    Ok(ret) => unsafe { mem::transmute(ret) },");
        }
        builder.line("    Err(e) => {");
        builder.line("        // `return None` (or falling off the end of the callback) keeps the");
        builder.line("        // default; any other wrong return type is a bug to surface on stderr.");
        builder.line("        if !result.is_none(py) {");
        builder.line(&format!("            {}", unexpected));
        builder.line("            pyo3::PyErr::from(e).print(py);");
        builder.line("        }");
        builder.line("        default");
        builder.line("    }");
        builder.line("}");
    }

    /// A callback whose return type Python cannot supply: report it once per call and keep the default.
    fn unreadable_return(&self, builder: &mut CodeBuilder, callback: &CallbackTypedefDef, return_type: &str) {
        builder.line("let _ = &result;");
        builder.line(&format!(
            "eprintln!(\"azul: {} callback returns a {}, which Python cannot supply; using default \
             return value\");",
            callback.name, return_type
        ));
        builder.line("default");
    }

    /// The head of the `Err(e)` arm of a trampoline for a callback that returns a result: the error
    /// exception of that result is the `Err` the callback returns. Any other exception falls through
    /// to the report of a failed callback.
    pub(super) fn generate_native_trampoline_error(
        &self,
        builder: &mut CodeBuilder,
        return_type: &str,
        ir: &CodegenIR,
        prefix: &str,
        config: &PythonConfig,
    ) {
        if native_kind(return_type, ir) != Some(NativeKind::Result) {
            return;
        }
        let Some((_, err, exception)) = self.result_return(return_type, ir, prefix, config) else {
            return;
        };
        builder.line(&format!(
            "if let Some(error) = crate::python_native::error_from_py::<_, {}>(py, &e, \"{}\") {{",
            err, exception
        ));
        builder.line(&format!(
            "    return unsafe {{ mem::transmute({}::Err(error)) }};",
            mirror_path(return_type, prefix)
        ));
        builder.line("}");
    }
}

/// The name of the base class of every exception the binding raises for an `Err`. The runtime in
/// `dll/src/python_native.rs` creates it under the same name.
pub(super) const ERROR_BASE_NAME: &str = "AzulError";

#[cfg(test)]
#[path = "native_test.rs"]
mod native_tests;
