//! Which fields of an api.json struct a binding exposes as typed accessors,
//! and how each one is read and written (the field-access contract shared by
//! the scripting bindings: Ruby, Lua, PHP, Perl).
//!
//! The contract, per field shape:
//!
//! - [`FieldShape::Prim`] / [`FieldShape::UnitEnum`]: a C scalar, read and
//!   written in place (`bool` is the 1-byte C bool);
//! - [`FieldShape::Str`]: the String class - read by DECODING the bytes (the
//!   field is never consumed), written by releasing the old string through
//!   `delete` and moving a fresh one in;
//! - [`FieldShape::Value`]: a struct or tagged union stored inline. Reading
//!   either gives a view into the parent (writes reach the parent) or an
//!   independent copy through `clone`; writing releases the old value through
//!   `delete` (when the type owns heap memory) and then MOVES the new value
//!   in (the binding consumes its wrapper, or deep-copies one it cannot
//!   consume).
//!
//! Never exposed (`None` from [`field_shape`]): private fields, pointer /
//! reference / boxed fields, generics and arrays, callback typedefs, callback
//! wrappers, `RefAny`, and unions carrying one of those (`OptionRefAny`,
//! `OptionButtonOnClick`): those are wired by the closure plumbing, never by
//! writing bytes into a field.

use super::{
    config::CodegenConfig,
    ir::{
        CodegenIR, EnumVariantKind, FieldDef, FieldRefKind, FunctionDef, FunctionKind, StructDef,
        TypeCategory,
    },
    managed_host_invoker::is_callback_wrapper,
    managed_lang_helpers::is_refany_type,
};

/// How one field of a struct is read and written.
#[derive(Debug, Clone)]
pub enum FieldShape<'a> {
    /// A C primitive (`u32`, `f32`, `bool`, ...), after resolving plain
    /// type aliases (`GLuint = u32`).
    Prim { ty: String, is_bool: bool },
    /// A unit (C-like) enum: an integer at the C ABI.
    UnitEnum { name: String },
    /// The String class (`TypeCategory::String`).
    Str { name: String, delete: &'a FunctionDef },
    /// A struct or tagged union stored inline.
    Value {
        name: String,
        /// `Az<T>_delete`: the type owns heap memory.
        delete: Option<&'a FunctionDef>,
        /// `Az<T>_clone`: the deep copy.
        clone: Option<&'a FunctionDef>,
    },
}

impl<'a> FieldShape<'a> {
    /// The `_delete` export to release the field's old value with, if any.
    pub fn delete(&self) -> Option<&'a FunctionDef> {
        match self {
            FieldShape::Str { delete, .. } => Some(*delete),
            FieldShape::Value { delete, .. } => *delete,
            _ => None,
        }
    }
}

/// The export of `kind` on `class`.
pub fn class_fn<'a>(ir: &'a CodegenIR, class: &str, kind: FunctionKind) -> Option<&'a FunctionDef> {
    ir.functions_for_class(class)
        .find(|f| f.kind == kind)
}

/// Does a struct of this category get field accessors at all? The
/// containers (`Vec`, the String class, `RefAny`, the destructor tags) keep
/// their own API: writing `len` or `ptr` by hand would corrupt them.
pub fn struct_has_field_accessors(s: &StructDef) -> bool {
    s.generic_params.is_empty()
        && !matches!(
            s.category,
            TypeCategory::Vec
                | TypeCategory::VecRef
                | TypeCategory::String
                | TypeCategory::RefAny
                | TypeCategory::DestructorOrClone
                | TypeCategory::Recursive
                | TypeCategory::GenericTemplate
                | TypeCategory::Boxed
                | TypeCategory::CallbackTypedef
        )
        && s.callback_wrapper_info.is_none()
}

/// The fields of `s` a binding exposes, with their shapes, in declaration
/// order. Empty when the struct itself gets no accessors.
pub fn accessible_fields<'a>(
    s: &'a StructDef,
    ir: &'a CodegenIR,
    config: &CodegenConfig,
) -> Vec<(&'a FieldDef, FieldShape<'a>)> {
    if !struct_has_field_accessors(s) {
        return Vec::new();
    }
    s.fields
        .iter()
        .filter_map(|f| field_shape(f, ir, config).map(|shape| (f, shape)))
        .collect()
}

/// The fields of a plain-data struct, with their shapes, when a binding builds one from its field
/// values (`SvgPoint.create(x, y)`); `None` for any other struct.
///
/// A plain-data struct has no heap memory behind it: it has no `_delete` export, and every one of
/// its fields is exposed by [`field_shape`] as a number, a unit enum, or a struct or union without
/// a `_delete` export either (a String, a Vec, a pointer, a callback and a private field are not).
/// The value is then exactly its fields, and `create(field, ...)` takes them in declaration
/// order. A struct whose constructors already include a `create` keeps that one.
pub fn memberwise_fields<'a>(
    s: &'a StructDef,
    ir: &'a CodegenIR,
    config: &CodegenConfig,
) -> Option<Vec<(&'a FieldDef, FieldShape<'a>)>> {
    if s.fields.is_empty()
        || class_fn(ir, &s.name, FunctionKind::Delete).is_some()
        || ir.functions_for_class(&s.name).any(|f| f.method_name == "create")
    {
        return None;
    }
    let fields = accessible_fields(s, ir, config);
    let plain = fields.len() == s.fields.len()
        && fields.iter().all(|(_, shape)| match shape {
            FieldShape::Prim { .. } | FieldShape::UnitEnum { .. } => true,
            FieldShape::Value { delete, .. } => delete.is_none(),
            FieldShape::Str { .. } => false,
        });
    plain.then_some(fields)
}

/// The fields of a struct that owns heap memory and is still just its fields, when a binding
/// builds one from its field values (`ListViewRow.create(cells, height)`); `None` for any other
/// struct.
///
/// Such a struct has a `_delete` export and no `create` of its own, and every one of its fields
/// is exposed by [`field_shape`] (a number, a unit enum, a String, a struct, a union or a Vec).
/// The binding takes the field values over in declaration order: a String is made from the text,
/// a wrapper it was given is consumed so that its finalizer never frees what the new value now
/// owns, and the new value is released through its own `_delete`. A struct with a callback, a
/// pointer or a private field is not just its fields and keeps the constructors api.json gives
/// it; [`memberwise_fields`] answers for the structs without heap memory.
pub fn owning_record_fields<'a>(
    s: &'a StructDef,
    ir: &'a CodegenIR,
    config: &CodegenConfig,
) -> Option<Vec<(&'a FieldDef, FieldShape<'a>)>> {
    if s.fields.is_empty()
        || class_fn(ir, &s.name, FunctionKind::Delete).is_none()
        || ir.functions_for_class(&s.name).any(|f| f.method_name == "create")
    {
        return None;
    }
    let fields = accessible_fields(s, ir, config);
    (fields.len() == s.fields.len()).then_some(fields)
}

/// C primitive type names (the IR spelling).
pub fn is_c_primitive(t: &str) -> bool {
    matches!(
        t.trim(),
        "u8" | "u16"
            | "u32"
            | "u64"
            | "i8"
            | "i16"
            | "i32"
            | "i64"
            | "usize"
            | "isize"
            | "f32"
            | "f64"
            | "bool"
            | "char"
            | "c_char"
            | "c_uchar"
            | "c_short"
            | "c_ushort"
            | "c_int"
            | "c_uint"
            | "c_long"
            | "c_ulong"
            | "c_float"
            | "c_double"
    )
}

/// Is `t` (or, for a union, one of its payloads) something only the
/// closure plumbing may write: a callback typedef, a callback wrapper or
/// `RefAny`?
fn is_closure_plumbing(t: &str, ir: &CodegenIR, depth: usize) -> bool {
    let t = t.trim();
    if is_callback_wrapper(ir, t)
        || is_refany_type(t, ir)
        || ir.callback_typedefs.iter().any(|c| c.name.trim() == t)
    {
        return true;
    }
    if depth == 0 {
        return false;
    }
    if let Some(e) = ir.find_enum(t) {
        return e.variants.iter().any(|v| match &v.kind {
            EnumVariantKind::Unit => false,
            EnumVariantKind::Tuple(items) => items
                .iter()
                .any(|(ty, _)| is_closure_plumbing(ty, ir, depth - 1)),
            EnumVariantKind::Struct(fields) => fields
                .iter()
                .any(|f| is_closure_plumbing(&f.type_name, ir, depth - 1)),
        });
    }
    false
}

/// Is `t` a field the callback API wires up - a callback typedef or
/// wrapper, `RefAny`, a callback data pair, a destructor / clone hook, or a
/// union (an `Option`) carrying one - and so never a field accessor?
/// Decided by category and shape, never by name: the one copy C, C++ and
/// Zig share.
pub fn is_callback_or_refany_field(t: &str, ir: &CodegenIR) -> bool {
    let t = t.trim();
    if is_closure_plumbing(t, ir, 2) {
        return true;
    }
    if let Some(s) = ir.find_struct(t) {
        if s.callback_wrapper_info.is_some()
            || matches!(
                s.category,
                TypeCategory::RefAny
                    | TypeCategory::CallbackDataPair
                    | TypeCategory::CallbackTypedef
                    | TypeCategory::DestructorOrClone
            )
        {
            return true;
        }
    }
    if let Some(e) = ir.find_enum(t) {
        return matches!(
            e.category,
            TypeCategory::CallbackTypedef | TypeCategory::DestructorOrClone
        );
    }
    false
}

/// How `f` is read and written, or `None` when it is not exposed (see the
/// module docs for the list).
pub fn field_shape<'a>(
    f: &FieldDef,
    ir: &'a CodegenIR,
    config: &CodegenConfig,
) -> Option<FieldShape<'a>> {
    if !f.is_public || f.ref_kind != FieldRefKind::Owned {
        return None;
    }
    let mut t = f.type_name.trim().to_string();
    if t.contains('<') || t.contains('[') || t.starts_with('*') || t.starts_with('&') {
        return None;
    }
    // Plain aliases (`GLuint = u32`) resolve to their target; monomorphized
    // ones (`CaretColorValue`) are concrete types of their own.
    for _ in 0..8 {
        match ir.find_type_alias(&t) {
            Some(ta) if ta.monomorphized_def.is_none() && ta.generic_args.is_empty() => {
                t = ta.target.trim().to_string();
            }
            _ => break,
        }
    }
    if matches!(t.as_str(), "c_void" | "void" | "()") {
        return None;
    }
    if is_c_primitive(&t) {
        return Some(FieldShape::Prim {
            is_bool: t == "bool",
            ty: t,
        });
    }
    if t.contains('<') || !config.should_include_type(&t) {
        return None;
    }
    if is_closure_plumbing(&t, ir, 1) {
        return None;
    }
    if let Some(e) = ir.find_enum(&t) {
        if !e.generic_params.is_empty()
            || matches!(
                e.category,
                TypeCategory::Recursive
                    | TypeCategory::GenericTemplate
                    | TypeCategory::DestructorOrClone
            )
        {
            return None;
        }
        if !e.is_union {
            return Some(FieldShape::UnitEnum { name: t });
        }
    } else if let Some(s) = ir.find_struct(&t) {
        if !s.generic_params.is_empty()
            || matches!(
                s.category,
                TypeCategory::Recursive
                    | TypeCategory::GenericTemplate
                    | TypeCategory::DestructorOrClone
                    | TypeCategory::VecRef
            )
        {
            return None;
        }
        if matches!(s.category, TypeCategory::String) {
            let delete = class_fn(ir, &t, FunctionKind::Delete)?;
            return Some(FieldShape::Str { name: t, delete });
        }
    } else if ir
        .find_type_alias(&t)
        .map_or(true, |ta| ta.monomorphized_def.is_none())
    {
        // Not a type the IR defines.
        return None;
    }
    let delete = class_fn(ir, &t, FunctionKind::Delete);
    let clone = class_fn(ir, &t, FunctionKind::DeepCopy);
    Some(FieldShape::Value { name: t, delete, clone })
}
